//! Music videos as moving pictures: YouTube's H.264 in fragmented MP4, decoded on the CPU
//! with OpenH264 and handed to the UI in time with the audio.
//!
//! The audio engine stays the clock: a thread here fetches one fragment at a time from
//! where the song is, decodes it, and keeps a few frames ready. The UI takes whichever frame
//! is due. Nothing runs unless the listener turned video on.

use std::cell::{Cell, RefCell};
use std::collections::{BinaryHeap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use openh264::OpenH264API;
use openh264::decoder::{Decoder, DecoderConfig, Flush};
use openh264::formats::YUVSource;

use crate::audio::AudioStatus;
use crate::innertube::VideoStream;

/// Frames kept ready: under half a second, about 30 MB at 720p.
const READY: usize = 12;
/// …and never more than this much decoded picture waiting: 12 frames at 1080p is a
/// hundred megabytes, so bigger streams keep fewer.
const READY_BYTES: usize = 48 * 1024 * 1024;
/// Decoded this far behind the clock, a frame isn't worth converting: it would never show.
const LATE: f64 = 0.05;
/// The clock this far before what's waiting to show is a seek back.
const SEEK_BACK: f64 = 0.5;

// ---------------------------------------------------------------------------- MP4

pub(crate) fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

pub(crate) fn be64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// The complete boxes in `b`: type, contents.
pub(crate) fn boxes(b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let size = be32(b, at)? as usize;
        let body = b.get(at + 8..at + size).filter(|_| size >= 8)?;
        let kind = &b[at + 4..at + 8];
        at += size;
        Some((kind, body))
    })
}

/// The first box along `path`.
pub(crate) fn find<'a>(b: &'a [u8], path: &[&str]) -> Option<&'a [u8]> {
    let (head, rest) = path.split_first()?;
    let body = boxes(b).find(|(kind, _)| *kind == head.as_bytes())?.1;
    if rest.is_empty() { Some(body) } else { find(body, rest) }
}

/// What the start of the file says about all of it.
#[derive(Debug, PartialEq)]
pub struct Track {
    /// The decoder's setup, as length-prefixed-free NAL units with start codes.
    params: Vec<u8>,
    /// Bytes in each NAL unit's length prefix.
    nal_len: usize,
    timescale: u32,
    default_duration: u32,
    /// The presentation time of the first sample, in timescale units.
    start: i64,
    colors: Colors,
}

/// How a picture's numbers turn into colours, as its stream's header says: the range black
/// and white are at, and the matrix. A stream that doesn't say gets YouTube's own: TV range
/// (black at 16, white at 235) and BT.709, which its H.264 is at every size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Colors {
    full_range: bool,
    /// BT.601's matrix, as SD broadcasts have, rather than BT.709's.
    bt601: bool,
}

/// [`Colors`] as sums, in 65536ths: light from `y` less `black`, red from v, green from both,
/// blue from u.
#[derive(Clone, Copy)]
pub(crate) struct ToRgb {
    black: i32,
    y: i32,
    rv: i32,
    gu: i32,
    gv: i32,
    bu: i32,
}

impl Colors {
    pub(crate) fn to_rgb(self) -> ToRgb {
        let (kr, kb) = if self.bt601 { (0.299, 0.114) } else { (0.2126, 0.0722) };
        let kg = 1.0 - kr - kb;
        // TV range spreads 16..=235 (and colour's ±112) out over all of 0..=255.
        let (black, y, c) = if self.full_range { (0, 1.0, 1.0) } else { (16, 255.0 / 219.0, 255.0 / 224.0) };
        let f = |x: f64| (x * 65536.0).round() as i32;
        ToRgb { black, y: f(y), rv: f(2.0 * (1.0 - kr) * c), gu: f(2.0 * (1.0 - kb) * kb / kg * c), gv: f(2.0 * (1.0 - kr) * kr / kg * c), bu: f(2.0 * (1.0 - kb) * c) }
    }
}

impl ToRgb {
    #[inline]
    pub(crate) fn rgb(&self, y: i32, u: u8, v: u8) -> egui::Color32 {
        let l = (y - self.black) * self.y + 32768;
        let (u, v) = (u as i32 - 128, v as i32 - 128);
        let c = |x: i32| (x >> 16).clamp(0, 255) as u8;
        egui::Color32::from_rgb(c(l + self.rv * v), c(l - self.gu * u - self.gv * v), c(l + self.bu * u))
    }
}

/// What a sequence parameter set (an SPS NAL unit, header byte and all) says of colours, from
/// its video usability information; `None` if it's cut short.
pub(crate) fn sps_colors(nal: &[u8]) -> Option<Colors> {
    if nal.first()? & 0x1f != 7 {
        return None;
    }
    // Without the bytes that keep start codes out of it: a 3 after two zeros.
    let mut rbsp = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &b in nal.get(1..)? {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        rbsp.push(b);
    }
    let mut r = Bits { b: &rbsp, at: 0 };
    let profile = r.bits(8)?;
    r.bits(16)?; // constraint flags, level
    r.ue()?; // id
    if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        let chroma = r.ue()?;
        if chroma == 3 {
            r.bit()?;
        }
        r.ue()?; // bit depths
        r.ue()?;
        r.bit()?;
        if r.bit()? == 1 {
            // Scaling lists: read through for their length.
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if r.bit()? == 1 {
                    let (mut last, mut next) = (8, 8);
                    for _ in 0..if i < 6 { 16 } else { 64 } {
                        if next != 0 {
                            next = (last + r.se()? + 256) % 256;
                        }
                        if next != 0 {
                            last = next;
                        }
                    }
                }
            }
        }
    }
    r.ue()?; // frame number size
    match r.ue()? {
        0 => {
            r.ue()?;
        }
        1 => {
            r.bit()?;
            r.se()?;
            r.se()?;
            for _ in 0..r.ue()? {
                r.se()?;
            }
        }
        _ => {}
    }
    r.ue()?; // reference frames
    r.bit()?;
    r.ue()?; // size in macroblocks
    r.ue()?;
    if r.bit()? == 0 {
        r.bit()?;
    }
    r.bit()?;
    if r.bit()? == 1 {
        // Cropping.
        for _ in 0..4 {
            r.ue()?;
        }
    }
    // No VUI, or no video signal type in it: nothing said.
    if r.bit()? == 0 {
        return Some(Colors::default());
    }
    if r.bit()? == 1 && r.bits(8)? == 255 {
        r.bits(32)?; // the pixels' own aspect ratio
    }
    if r.bit()? == 1 {
        r.bit()?; // overscan
    }
    if r.bit()? == 0 {
        return Some(Colors::default());
    }
    r.bits(3)?; // video format
    let full_range = r.bit()? == 1;
    // Primaries and transfer, then the matrix: 5 and 6 are BT.601's, 1 (and unsaid) BT.709's.
    let matrix = if r.bit()? == 1 { r.bits(24)? & 0xff } else { 2 };
    Some(Colors { full_range, bt601: matches!(matrix, 5 | 6) })
}

/// Reads an SPS bit by bit.
struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        let byte = *self.b.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit as u32)
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0, |v, _| Some(v << 1 | self.bit()?))
    }

    /// Exp-Golomb: as many zeros as bits to follow, a one, then those bits.
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some(((1u64 << zeros) - 1 + self.bits(zeros)? as u64).min(u32::MAX as u64) as u32)
    }

    fn se(&mut self) -> Option<i32> {
        let k = self.ue()? as i64;
        Some(if k & 1 == 1 { (k + 1) / 2 } else { -(k / 2) } as i32)
    }
}

fn parse_track(moov: &[u8]) -> Option<Track> {
    let mdia = ["trak", "mdia"];
    let mdhd = find(moov, &[mdia[0], mdia[1], "mdhd"])?;
    let timescale = if mdhd[0] == 1 { be32(mdhd, 20)? } else { be32(mdhd, 12)? };
    let stsd = find(moov, &["trak", "mdia", "minf", "stbl", "stsd"])?;
    let at = stsd.windows(4).position(|w| w == b"avcC")? + 4;
    let c = stsd.get(at..)?;
    let nal_len = (*c.get(4)? & 3) as usize + 1;
    // The first SPS's: the one a stream starts with.
    let colors = c.get(6..8).and_then(|n| c.get(8..8 + u16::from_be_bytes([n[0], n[1]]) as usize)).and_then(sps_colors).unwrap_or_default();
    let mut params = Vec::new();
    let mut o = 6;
    let mut copy = |count: usize, o: &mut usize| -> Option<()> {
        for _ in 0..count {
            let n = u16::from_be_bytes([*c.get(*o)?, *c.get(*o + 1)?]) as usize;
            params.extend_from_slice(&[0, 0, 0, 1]);
            params.extend_from_slice(c.get(*o + 2..*o + 2 + n)?);
            *o += 2 + n;
        }
        Some(())
    };
    copy((*c.get(5)? & 31) as usize, &mut o)?;
    let pps = *c.get(o)? as usize;
    o += 1;
    copy(pps, &mut o)?;
    let default_duration = find(moov, &["mvex", "trex"]).and_then(|t| be32(t, 12)).unwrap_or(0);
    // With B-frames the first frame shows late; the edit list takes that back out.
    let start = find(moov, &["trak", "edts", "elst"]).and_then(|e| if e[0] == 1 { be64(e, 16).map(|v| v as i64) } else { be32(e, 12).map(|v| v as i32 as i64) }).filter(|v| *v > 0).unwrap_or(0);
    Some(Track { params, nal_len, timescale, default_duration, start, colors })
}

/// One piece of the file, from its index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fragment {
    offset: u64,
    size: u32,
    /// Seconds.
    start: f64,
}

/// The `sidx` box's fragments. `after`: the byte right after the box, where offsets count from.
fn parse_index(sidx: &[u8], after: u64) -> Option<Vec<Fragment>> {
    let v1 = *sidx.first()? == 1;
    let timescale = be32(sidx, 8)? as f64;
    let (mut time, first, mut at) = if v1 { (be64(sidx, 12)?, be64(sidx, 20)?, 28) } else { (be32(sidx, 12)? as u64, be32(sidx, 16)? as u64, 20) };
    let count = u16::from_be_bytes(sidx.get(at + 2..at + 4)?.try_into().ok()?) as usize;
    at += 4;
    let mut offset = after + first;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let size = be32(sidx, at)? & 0x7fff_ffff;
        out.push(Fragment { offset, size, start: time as f64 / timescale });
        offset += size as u64;
        time += be32(sidx, at + 4)? as u64;
        at += 12;
    }
    Some(out)
}

/// The most an index may take: the 65535 fragments its count goes to fit in it.
const INDEX_MAX: u64 = 1 << 20;

/// The last byte of a fragmented file's header, and the first and last of its index (what
/// [`VideoStream`] says of them), from how the file starts. The index itself may be cut off.
fn file_ranges(start: &[u8]) -> Option<(u64, (u64, u64))> {
    let (mut at, mut init_end) = (0, None);
    loop {
        let rest = start.get(usize::try_from(at).ok()?..)?;
        let size = u64::from(be32(rest, 0)?);
        let kind = rest.get(4..8)?;
        // (0 and 1 stand for "to the end" and a 64-bit size, which neither box has.)
        if size < 8 {
            return None;
        }
        let end = at + size - 1;
        match kind {
            b"moov" => init_end = Some(end),
            b"sidx" => return init_end.filter(|_| size <= INDEX_MAX).map(|init_end| (init_end, (at, end))),
            _ => {}
        }
        at += size;
    }
}

/// [`file_ranges`] of the file at `url`, for a player that doesn't say. `url` moves to its
/// second host when the first doesn't answer, as [`Download`]'s does.
pub async fn fetch_ranges(http: &reqwest::Client, url: &mut String, user_agent: &str) -> anyhow::Result<(u64, (u64, u64))> {
    // The header is under 1 KB, and only the first bytes of the index after it are needed.
    const START: usize = 4096;
    let get = async |url: &str| {
        let mut resp = http.get(format!("{url}&range=0-{}", START - 1)).header("User-Agent", user_agent).timeout(Duration::from_secs(30)).send().await?.error_for_status()?;
        let mut start = Vec::with_capacity(START);
        while start.len() < START
            && let Some(chunk) = resp.chunk().await?
        {
            start.extend_from_slice(&chunk[..chunk.len().min(START - start.len())]);
        }
        Ok(start)
    };
    // Errors leave the URL out: it carries the client's IP address and signatures (logs).
    let got = get(url).await.map_err(|e: reqwest::Error| anyhow::Error::from(e.without_url()));
    let next = got.as_ref().err().filter(|e| unresponsive(e)).and_then(|_| crate::stream::second_host(url));
    let start = match next {
        Some(next) => {
            log::warn!("video host unreachable or not answering, trying the other one YouTube named");
            *url = next;
            get(url).await.map_err(reqwest::Error::without_url)?
        }
        None => got?,
    };
    file_ranges(&start).ok_or_else(|| anyhow::anyhow!("no header and index at the start of the video"))
}

/// The fragment holding `secs`.
fn fragment_at(fragments: &[Fragment], secs: f64) -> usize {
    fragments.partition_point(|f| f.start <= secs).saturating_sub(1)
}

/// A frame's bytes in the fragment, and when it shows.
#[derive(Debug, PartialEq)]
struct Sample {
    at: usize,
    size: usize,
    /// Seconds.
    pts: f64,
}

/// The samples of a whole fragment (`moof` and `mdat` pairs), in decode order.
fn parse_fragment(b: &[u8], track: &Track) -> Vec<Sample> {
    let mut out = Vec::new();
    let mut start = 0;
    while let Some(size) = be32(b, start).map(|s| s as usize) {
        if size < 8 || start + size > b.len() {
            break;
        }
        if &b[start + 4..start + 8] == b"moof" {
            parse_moof(&b[start + 8..start + size], start, track, &mut out);
        }
        start += size;
    }
    out
}

fn parse_moof(moof: &[u8], moof_at: usize, track: &Track, out: &mut Vec<Sample>) -> Option<()> {
    let traf = find(moof, &["traf"])?;
    let tfhd = find(traf, &["tfhd"])?;
    let flags = be32(tfhd, 0)? & 0xff_ffff;
    let mut o = 8;
    if flags & 0x1 != 0 {
        o += 8;
    }
    if flags & 0x2 != 0 {
        o += 4;
    }
    let default_duration = if flags & 0x8 != 0 {
        o += 4;
        be32(tfhd, o - 4)?
    } else {
        track.default_duration
    };
    let default_size = if flags & 0x10 != 0 { be32(tfhd, o)? } else { 0 };
    let tfdt = find(traf, &["tfdt"])?;
    let mut time = if tfdt[0] == 1 { be64(tfdt, 4)? as i64 } else { be32(tfdt, 4)? as i64 };
    let trun = find(traf, &["trun"])?;
    let flags = be32(trun, 0)? & 0xff_ffff;
    let count = be32(trun, 4)? as usize;
    let mut o = 8;
    // Counted from the start of the `moof`, as YouTube's files say to.
    let mut at = moof_at;
    if flags & 0x1 != 0 {
        at = (moof_at as i64 + be32(trun, o)? as i32 as i64) as usize;
        o += 4;
    }
    if flags & 0x4 != 0 {
        o += 4;
    }
    let scale = track.timescale.max(1) as f64;
    for _ in 0..count {
        let duration = if flags & 0x100 != 0 {
            o += 4;
            be32(trun, o - 4)?
        } else {
            default_duration
        };
        let size = if flags & 0x200 != 0 {
            o += 4;
            be32(trun, o - 4)?
        } else {
            default_size
        } as usize;
        if flags & 0x400 != 0 {
            o += 4;
        }
        let offset = if flags & 0x800 != 0 {
            o += 4;
            be32(trun, o - 4)? as i32 as i64
        } else {
            0
        };
        out.push(Sample { at, size, pts: (time + offset - track.start) as f64 / scale });
        at += size;
        time += duration as i64;
    }
    Some(())
}

/// A sample's length-prefixed NAL units with start codes, as the decoder takes them.
fn annex_b(sample: &[u8], nal_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(sample.len() + 16);
    let mut i = 0;
    while i + nal_len <= sample.len() {
        let len = sample[i..i + nal_len].iter().fold(0usize, |n, b| n << 8 | *b as usize);
        i += nal_len;
        let Some(nal) = sample.get(i..i + len) else { break };
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(nal);
        i += len;
    }
    out
}

/// The NAL units of Annex B bytes, as HLS segments have them: each after a start code
/// (3 bytes, or 4 with the zero before it), without it.
fn split_annex_b(b: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= b.len() {
        if b[i..i + 3] == [0, 0, 1] {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    starts
        .iter()
        .enumerate()
        .map(|(k, &s)| {
            let mut nal = &b[s..starts.get(k + 1).map_or(b.len(), |&n| n - 3)];
            // A unit never ends in a zero byte: those are the next start code's.
            while let [rest @ .., 0] = nal {
                nal = rest;
            }
            nal
        })
        .filter(|nal| !nal.is_empty())
        .collect()
}

/// An HLS segment's pictures as a fragment's samples: each NAL unit after its length in 4
/// bytes, as [`annex_b`] and [`disposable`] take them. `offset` (s) comes off their times.
fn hls_samples(units: &[crate::hls::AccessUnit], offset: f64) -> (Vec<u8>, Vec<Sample>) {
    let mut bytes = Vec::with_capacity(units.iter().map(|u| u.data.len() + 16).sum());
    let samples = units
        .iter()
        .map(|unit| {
            let at = bytes.len();
            for nal in split_annex_b(&unit.data) {
                bytes.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                bytes.extend_from_slice(nal);
            }
            Sample { at, size: bytes.len() - at, pts: unit.pts - offset }
        })
        .collect();
    (bytes, samples)
}

/// The decoder's setup and the fragments, from the start of the file: its header, and the
/// index after it.
fn file_track(start: &[u8], stream: &VideoStream) -> anyhow::Result<(Track, Vec<Fragment>)> {
    let head = start.get(..=stream.init_end as usize).ok_or_else(|| anyhow::anyhow!("short header"))?;
    let index = start.get(stream.index.0 as usize..).ok_or_else(|| anyhow::anyhow!("short index"))?;
    let track = parse_track(find(head, &["moov"]).ok_or_else(|| anyhow::anyhow!("no moov"))?).ok_or_else(|| anyhow::anyhow!("not H.264 in MP4"))?;
    let fragments = find(index, &["sidx"]).and_then(|s| parse_index(s, stream.index.1 + 1)).filter(|f| !f.is_empty()).ok_or_else(|| anyhow::anyhow!("no index"))?;
    Ok((track, fragments))
}

// ---------------------------------------------------------------------------- player

pub struct Frame {
    pub pts: f64,
    pub image: egui::ColorImage,
}

/// The glow's size: stretched across the window it's soft on its own.
pub const GLOW_SIZE: [usize; 2] = [32, 18];

/// The frame's colours at [`GLOW_SIZE`], as averages of a few pixels from each block.
pub fn glow_colors(frame: &egui::ColorImage) -> Vec<[f32; 3]> {
    let ([w, h], [gw, gh]) = (frame.size, GLOW_SIZE);
    let mut out = Vec::with_capacity(gw * gh);
    if w == 0 || h == 0 {
        return vec![[0.0; 3]; gw * gh];
    }
    for gy in 0..gh {
        for gx in 0..gw {
            let mut sum = [0.0f32; 3];
            for (ox, oy) in [(1, 1), (3, 1), (1, 3), (3, 3)] {
                let (x, y) = ((gx * 4 + ox) * w / (gw * 4), (gy * 4 + oy) * h / (gh * 4));
                let c = frame.pixels[y * w + x];
                sum[0] += c.r() as f32 / 4.0;
                sum[1] += c.g() as f32 / 4.0;
                sum[2] += c.b() as f32 / 4.0;
            }
            out.push(sum);
        }
    }
    out
}

/// The part of a frame inside black bars that came with the video (a 4:3 video sent as 16:9,
/// a film letterboxed in it), as a fraction of the frame. `None` when the frame is too dark
/// at its edges to tell. Bars count only as wide on both sides, so a dark scene at one edge
/// doesn't crop the picture.
pub fn content_uv(frame: &egui::ColorImage) -> Option<egui::Rect> {
    let [w, h] = frame.size;
    if w < 32 || h < 32 || frame.pixels.len() < w * h {
        return None;
    }
    let dark = |c: egui::Color32| c.r().max(c.g()).max(c.b()) < 28;
    let col = |x: usize| (0..h).step_by((h / 48).max(1)).all(|y| dark(frame.pixels[y * w + x]));
    let row = |y: usize| (0..w).step_by((w / 64).max(1)).all(|x| dark(frame.pixels[y * w + x]));
    let (cap_x, cap_y) = (w / 4, h / 4);
    let left = (0..cap_x).take_while(|&x| col(x)).count();
    let right = (0..cap_x).take_while(|&x| col(w - 1 - x)).count();
    let top = (0..cap_y).take_while(|&y| row(y)).count();
    let bottom = (0..cap_y).take_while(|&y| row(h - 1 - y)).count();
    // Dark right across: a dark scene, not bars.
    if (left == cap_x && right == cap_x) || (top == cap_y && bottom == cap_y) {
        return None;
    }
    // A bar under 1% is the encoder's edge, not a bar. Past one, 2 px more for its soft edge.
    let bar = |a: usize, b: usize, size: usize| match a.min(b) {
        n if n * 100 < size => 0,
        n => (n + 2).min(size / 4),
    };
    let (x, y) = (bar(left, right, w), bar(top, bottom, h));
    Some(egui::Rect::from_min_max(
        egui::pos2(x as f32 / w as f32, y as f32 / h as f32),
        egui::pos2(1.0 - x as f32 / w as f32, 1.0 - y as f32 / h as f32),
    ))
}

#[derive(Default)]
struct Shared {
    frames: Mutex<VecDeque<Frame>>,
    /// Told when the UI takes frames (it looks every frame it draws), and when it stops:
    /// the decoding thread waits on it instead of looking every few milliseconds.
    taken: Condvar,
    stop: AtomicBool,
    failed: AtomicBool,
    /// The height it plays at (the HLS variant's, when that's used).
    height: AtomicU32,
}

/// Without a word from the UI, a paused video's thread looks this often whether the clock
/// jumped (a seek the UI didn't draw a frame for).
const LOOK_EVERY: Duration = Duration::from_millis(250);

impl Shared {
    /// Waits while `wait` holds for the frames, until the UI takes one, it stops, or
    /// `most` passes. Once only: the caller looks again (the clock may have jumped).
    fn nap(&self, wait: impl FnOnce(&VecDeque<Frame>) -> bool, most: Duration) {
        let frames = self.frames.lock().unwrap();
        // Under the lock, as `stop` and `took` tell under it too: no word goes missing.
        if self.stop.load(Ordering::Relaxed) || !wait(&frames) {
            return;
        }
        drop(self.taken.wait_timeout(frames, most).unwrap());
    }

    /// The UI looked for a frame: the thread sees to the room, or to a jumped clock.
    fn took(&self) {
        self.taken.notify_all();
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        // Taken and let go, so a thread between looking at `stop` and waiting has waited.
        drop(self.frames.lock().unwrap());
        self.taken.notify_all();
    }
}

/// Asks for the video's stream afresh, with a new URL, on the app's runtime. The URL is tied
/// to the address that resolved it, so the client that did comes along (a proxy may have
/// switched exits since the video started). It's told the URL that was refused.
pub type Refresh = Box<dyn Fn(&str) -> tokio::task::JoinHandle<anyhow::Result<(reqwest::Client, VideoStream)>> + Send>;

/// A video being decoded along with the audio. Stops when dropped.
pub struct Player {
    shared: Arc<Shared>,
    status: Arc<AudioStatus>,
}

impl Player {
    /// `hls_first`: whether visionOS's file URLs are refused partway here, so the video
    /// plays from its HLS segments; set when this finds that out itself.
    pub fn start(stream: VideoStream, status: Arc<AudioStatus>, refresh: Refresh, hls_first: Arc<AtomicBool>) -> Self {
        Self::start_with(stream, status, refresh, hls_first, crate::proxy::http_alone())
    }

    fn start_with(stream: VideoStream, status: Arc<AudioStatus>, refresh: Refresh, hls_first: Arc<AtomicBool>, http: reqwest::Client) -> Self {
        let shared = Arc::new(Shared::default());
        shared.height.store(stream.height, Ordering::Relaxed);
        let (s, clock) = (shared.clone(), status.clone());
        std::thread::Builder::new()
            .name("video".into())
            .spawn(move || {
                // Stopped while asking for a fresh URL isn't a failure.
                if let Err(e) = run(&stream, http, &clock, &s, &refresh, &hls_first)
                    && !s.stop.load(Ordering::Relaxed)
                {
                    log::warn!("video: {e:#}");
                    s.failed.store(true, Ordering::Relaxed);
                }
            })
            .expect("a thread for the video");
        Self { shared, status }
    }

    /// How tall the stream it plays is: the quality it plays at.
    pub fn height(&self) -> u32 {
        self.shared.height.load(Ordering::Relaxed)
    }

    /// The frame to show now, if a newer one than the last is due.
    pub fn take_due(&self) -> Option<Frame> {
        let now = self.status.position_smooth().as_secs_f64();
        let mut frames = self.shared.frames.lock().unwrap();
        let mut due = None;
        while frames.front().is_some_and(|f| f.pts <= now) {
            due = frames.pop_front();
        }
        drop(frames);
        // Taken or not: a frame drawn is also when a seek or a resume shows.
        self.shared.took();
        due
    }

    /// It can't play: the picture stays.
    pub fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Relaxed)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.stop();
    }
}

fn new_decoder(track: &Track) -> anyhow::Result<Decoder> {
    // YouTube's H.264 has B-frames: flushing after every sample runs the decoder out of
    // picture buffers within a few frames.
    let config = DecoderConfig::new().flush_after_decode(Flush::NoFlush);
    let mut decoder = Decoder::with_api_config(OpenH264API::from_source(), config)?;
    for nal in openh264::nal_units(&track.params) {
        decoder.decode(nal)?;
    }
    Ok(decoder)
}

/// Times as sorted on the way out of the decoder, which returns frames in display order.
#[derive(PartialEq)]
struct Pts(f64);
impl Eq for Pts {}
impl PartialOrd for Pts {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Pts {
    // Smallest first out of the heap.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.0.total_cmp(&self.0)
    }
}

/// The picture in `colors`. Not openh264's own `write_rgba8`, which takes every stream for
/// full range and BT.601: on YouTube's that lifts black to grey.
fn to_image(yuv: &openh264::decoder::DecodedYUV, colors: Colors) -> egui::ColorImage {
    let (w, h) = yuv.dimensions();
    let (ys, us, vs) = yuv.strides();
    let (y, u, v) = (yuv.y(), yuv.u(), yuv.v());
    let m = colors.to_rgb();
    let mut pixels = vec![egui::Color32::BLACK; w * h];
    for (row, out) in pixels.chunks_exact_mut(w.max(1)).enumerate() {
        rgb_row(m, &y[row * ys..], &u[row / 2 * us..], &v[row / 2 * vs..], out);
    }
    egui::ColorImage { size: [w, h], source_size: egui::vec2(w as f32, h as f32), pixels }
}

/// One row of pixels, two at a time: each two share their colour (`u`, `v`). Written so
/// the compiler works out several pixels at once, which one at a time by index it doesn't:
/// at 1080p that took about as long as decoding the picture.
fn rgb_row(m: ToRgb, y: &[u8], u: &[u8], v: &[u8], out: &mut [egui::Color32]) {
    let w = out.len();
    for (((out, y), &u), &v) in out.as_chunks_mut::<2>().0.iter_mut().zip(y.as_chunks::<2>().0).zip(u).zip(v) {
        *out = [m.rgb(y[0] as i32, u, v), m.rgb(y[1] as i32, u, v)];
    }
    if w % 2 == 1 {
        out[w - 1] = m.rgb(y[w - 1] as i32, u[w / 2], v[w / 2]);
    }
}

fn run(stream: &VideoStream, http: reqwest::Client, status: &AudioStatus, shared: &Shared, refresh: &Refresh, hls_first: &AtomicBool) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    // One for all of the video's requests: once on the second host, each goes there.
    let url = RefCell::new(stream.url.clone());
    let http = RefCell::new(http);
    let user_agent = RefCell::new(stream.user_agent.clone());
    let renewal = Renewal { stream, refresh, shared, count: Cell::new(0) };
    // The HLS master playlist of the latest URL the file came at: a refresh brings its own.
    let master = RefCell::new(stream.hls.clone());
    let download = |from: u64, to: u64| Download { rt: &rt, http: &http, url: &url, user_agent: &user_agent, master: &master, renewal: &renewal, from, to, resp: None, tries: 0 };
    // The video's HLS segments, as fragments (their starts) and URLs.
    let load_hls = |master: &str| -> anyhow::Result<(Vec<Fragment>, Vec<String>, u32)> {
        let (segments, tall) = block_until_stopped(&rt, &renewal.shared.stop, crate::innertube::hls_video(&http.borrow(), master, &user_agent.borrow(), stream.height))
            .ok_or_else(|| anyhow::anyhow!("video stopped"))??;
        let (frags, urls): (Vec<Fragment>, Vec<String>) = segments.into_iter().map(|(start, url)| (Fragment { offset: 0, size: 0, start }, url)).unzip();
        Ok((frags, urls, tall))
    };
    // The header and the index after it, in one request: the file's first bytes, which
    // even a network that refuses the rest of it gets.
    let (mut track, mut fragments) = match download(0, stream.index.1).all().and_then(|start| file_track(&start, stream)) {
        Ok(found) => found,
        Err(e) if master.borrow().is_some() && !shared.stop.load(Ordering::Relaxed) => {
            // The segments carry their own setup, before each picture everything after starts from.
            log::warn!("video: no header from the file ({e:#}); playing HLS");
            (Track { params: Vec::new(), nal_len: 4, timescale: 90_000, default_duration: 0, start: 0, colors: Colors::default() }, Vec::new())
        }
        Err(e) => return Err(e),
    };
    let header = !fragments.is_empty();
    if header {
        log::info!("video: {}x{}, {} fragments", stream.width, stream.height, fragments.len());
    }
    // Each segment's URL, while playing those.
    let mut hls: Option<Vec<String>> = None;
    // What comes off the segments' times to make them the file's: their pictures show a frame
    // later, where the file's edit list takes the delay B-frames make back out.
    let mut delay = header.then(|| track.start as f64 / track.timescale.max(1) as f64);
    // And should their clock not start at 0 as the playlist's does, how far off it is.
    let mut shift = None;
    let mut colors_known = header;
    if let Some(master) = master.borrow().as_deref()
        && (!header || hls_first.load(Ordering::Relaxed))
    {
        // (A playlist that reads has segments: `hls::media_playlist`.)
        match load_hls(master) {
            Ok((f, urls, tall)) => {
                shared.height.store(tall, Ordering::Relaxed);
                if header {
                    log::info!("video: visionOS file streams are refused here; playing HLS");
                }
                (fragments, hls) = (f, Some(urls));
            }
            Err(e) if !header => return Err(e),
            Err(e) => log::warn!("video: HLS: {e:#}; playing the file"),
        }
    }

    let mut decoder = new_decoder(&track)?;
    let frame_bytes = stream.width as usize * stream.height as usize * 4;
    let ready = (READY_BYTES / frame_bytes.max(1)).clamp(4, READY);
    let mut next = fragment_at(&fragments, status.position_smooth().as_secs_f64());
    let mut pending: BinaryHeap<Pts> = BinaryHeap::new();
    // The last frame out of the decoder: with none waiting to show, where the picture is.
    let mut last_out = fragments[next].start;
    // The last frame put up to show, and the frames up to which are shown already: going
    // over to HLS partway through a fragment, its start is decoded again.
    let (mut pushed, mut skip_to) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    // Where to start over, from deeper in.
    let mut restart = None;
    // Since starting or starting over, until there's a picture: for the log.
    let mut waiting_since = Some((std::time::Instant::now(), fragments[next].start));
    // The earliest frame still to show.
    let showing_from = |last_out: f64| shared.frames.lock().unwrap().front().map_or(last_out, |f| f.pts);
    'play: while !shared.stop.load(Ordering::Relaxed) {
        let clock = status.position_smooth().as_secs_f64();
        if let Some(at) = restart.take().or_else(|| seek_target(&fragments, next, clock, showing_from(last_out))) {
            next = at;
            last_out = fragments[at].start;
            waiting_since = Some((std::time::Instant::now(), clock));
            decoder = new_decoder(&track)?;
            pending.clear();
            shared.frames.lock().unwrap().clear();
            (pushed, skip_to) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            continue;
        }
        let f = fragments[next];
        next += 1;
        // Decoded as it arrives: each picture once its bytes are in, not after all of them.
        let mut dl = hls.is_none().then(|| download(f.offset, f.offset + f.size as u64 - 1));
        let (mut bytes, mut done) = (Vec::with_capacity(f.size as usize), 0);
        // An HLS segment's samples come whole, after their length in 4 bytes.
        let nal_len = if hls.is_some() { 4 } else { track.nal_len };
        loop {
            let (more, samples) = match (&mut dl, &mut hls) {
                (Some(dl), _) => match dl.more(&mut bytes) {
                    Ok(more) => (more, parse_fragment(&bytes, &track)),
                    // Refused even at fresh URLs: on from the same place in its segments.
                    Err(e) if crate::stream::is_forbidden(&e) && !shared.stop.load(Ordering::Relaxed) && let Some(latest) = master.borrow().clone() => {
                        let (segments, urls, tall) = match load_hls(&latest) {
                            Ok(found) => found,
                            Err(hls_e) => return Err(e.context(format!("and HLS: {hls_e:#}"))),
                        };
                        shared.height.store(tall, Ordering::Relaxed);
                        if !hls_first.swap(true, Ordering::Relaxed) {
                            log::warn!("visionOS file streams are refused here partway; playing HLS from now on");
                        }
                        log::warn!("video: file refused at {:.1} s; playing HLS from there", f.start);
                        // Segment i is fragment i; should the two not line up, the one that has its start.
                        next = if segments.len() == fragments.len() { next - 1 } else { fragment_at(&segments, f.start + 0.05) };
                        (fragments, hls) = (segments, Some(urls));
                        // From that segment's first picture, which needs nothing before it.
                        decoder = new_decoder(&track)?;
                        pending.clear();
                        skip_to = pushed;
                        waiting_since = Some((std::time::Instant::now(), f.start));
                        continue 'play;
                    }
                    Err(e) => return Err(e),
                },
                (None, Some(urls)) => {
                    let segment = hls_segment(&rt, &http, &user_agent, &renewal, urls, next - 1)?;
                    let units = crate::hls::unpack_video(&segment)?;
                    let delay = *delay.get_or_insert(units[0].pts - units[0].dts);
                    let shift = *shift.get_or_insert_with(|| {
                        let off = units[0].dts - f.start;
                        if off.abs() <= 1.0 {
                            return 0.0;
                        }
                        log::info!("video: HLS times run {off:.3} s from the playlist's; taken off");
                        off
                    });
                    if !colors_known && let Some(colors) = units.iter().flat_map(|u| split_annex_b(&u.data)).find_map(sps_colors) {
                        (track.colors, colors_known) = (colors, true);
                    }
                    let (segment, samples) = hls_samples(&units, delay + shift);
                    bytes = segment;
                    (false, samples)
                }
                (None, None) => unreachable!("a fragment of the file is downloaded"),
            };
            while let Some(sample) = samples.get(done).filter(|s| s.at + s.size <= bytes.len()) {
                done += 1;
                let data = &bytes[sample.at..sample.at + sample.size];
                let clock = status.position_smooth().as_secs_f64();
                // Skipped through: on from the fragment the clock is in.
                if let Some(at) = seek_target(&fragments, next - 1, clock, showing_from(last_out)) {
                    restart = Some(at);
                    continue 'play;
                }
                // Catching up (starting, or after a seek): a picture nothing else is made
                // from needn't be decoded to get to the ones that show. About half the work.
                if (sample.pts < clock - LATE || sample.pts <= skip_to) && disposable(data, nal_len) {
                    continue;
                }
                pending.push(Pts(sample.pts));
                let Ok(Some(yuv)) = decoder.decode(&annex_b(data, nal_len)) else { continue };
                let Some(Pts(pts)) = pending.pop() else { continue };
                last_out = pts;
                if pts < clock - LATE || pts <= skip_to {
                    continue;
                }
                let frame = Frame { pts, image: to_image(&yuv, track.colors) };
                // Paused, or decoding ahead: wait with this frame for room.
                loop {
                    if shared.stop.load(Ordering::Relaxed) {
                        break 'play;
                    }
                    let now = status.position_smooth().as_secs_f64();
                    if let Some(at) = seek_target(&fragments, next - 1, now, showing_from(pts).min(pts)) {
                        restart = Some(at);
                        continue 'play;
                    }
                    if shared.frames.lock().unwrap().len() < ready {
                        break;
                    }
                    // The UI taking a frame wakes it at once; otherwise this is the look
                    // for a clock that jumped (a seek with no frame drawn).
                    shared.nap(|f| f.len() >= ready, LOOK_EVERY);
                }
                shared.frames.lock().unwrap().push_back(frame);
                pushed = pts;
                if let Some((since, from)) = waiting_since.take() {
                    log::info!("video: picture {:.0} ms after starting at {from:.1} s", since.elapsed().as_secs_f64() * 1000.0);
                }
            }
            if !more {
                break;
            }
        }
    }
    Ok(())
}

/// Segment `i` of the video's HLS, whole. As [`Download`] does: the second host for one
/// that doesn't answer, three tries, and fresh URLs (the segments of a fresh playlist) for
/// refused ones.
/// Waits for `fut`, dropping it as soon as the player stops.
fn block_until_stopped<F: std::future::Future>(rt: &tokio::runtime::Runtime, stop: &AtomicBool, fut: F) -> Option<F::Output> {
    rt.block_on(async move {
        tokio::pin!(fut);
        loop {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            tokio::select! {
                out = &mut fut => return Some(out),
                _ = tokio::time::sleep(LOOK_EVERY) => {}
            }
        }
    })
}

fn hls_segment(rt: &tokio::runtime::Runtime, http: &RefCell<reqwest::Client>, user_agent: &RefCell<String>, renewal: &Renewal<'_>, urls: &mut Vec<String>, i: usize) -> anyhow::Result<Vec<u8>> {
    let mut tries = 0;
    loop {
        if renewal.shared.stop.load(Ordering::Relaxed) {
            anyhow::bail!("video stopped");
        }
        let request = http.borrow().get(&urls[i]).header("User-Agent", user_agent.borrow().as_str()).timeout(Duration::from_secs(30));
        let got = block_until_stopped(rt, &renewal.shared.stop, async move {
            request.send().await?.error_for_status()?.bytes().await
        });
        // Errors leave the URL out: it carries the client's IP address and signatures (logs).
        let e = match got {
            None => anyhow::bail!("video stopped"),
            Some(Ok(segment)) => {
                renewal.count.set(0);
                return Ok(segment.into());
            }
            Some(Err(e)) => anyhow::Error::from(e.without_url()),
        };
        // Not a try lost: the first host was never going to answer. Each segment goes there.
        if unresponsive(&e) && crate::stream::second_host(&urls[i]).is_some() {
            log::warn!("video host unreachable or not answering, trying the other one YouTube named");
            for url in urls.iter_mut() {
                if let Some(next) = crate::stream::second_host(url) {
                    *url = next;
                }
            }
            continue;
        }
        if crate::stream::is_forbidden(&e) {
            let Some((fresh_http, fresh)) = renewal.renew(rt, &urls[i]) else { return Err(e) };
            let Some(master) = fresh.hls.as_deref() else { return Err(e) };
            let mut refreshed_height = None;
            let segments = match block_until_stopped(rt, &renewal.shared.stop, crate::innertube::hls_video(&fresh_http, master, &fresh.user_agent, fresh.height)) {
                Some(Ok((segments, tall))) => {
                    refreshed_height = Some(tall);
                    segments
                }
                Some(Err(hls_e)) => return Err(e.context(format!("and HLS: {hls_e:#}"))),
                None => return Err(e.context("and the video stopped")),
            };
            // What's decoded so far, and where each segment starts, are the first one's.
            if segments.len() != urls.len() {
                return Err(e.context("and the HLS video changed segments"));
            }
            // Only an accepted refresh (matching segment count) updates the published height.
            if let Some(tall) = refreshed_height {
                renewal.shared.height.store(tall, Ordering::Relaxed);
            }
            *urls = segments.into_iter().map(|(_, url)| url).collect();
            *http.borrow_mut() = fresh_http;
            *user_agent.borrow_mut() = fresh.user_agent;
            continue;
        }
        tries += 1;
        if tries >= 3 {
            return Err(e);
        }
    }
}

/// Where to start decoding over when the clock has jumped: back before what's waiting to
/// show, or on past the fragment being decoded, `current` (decoding the rest of it would
/// only make pictures too late to show, and each fragment starts with one of its own).
fn seek_target(fragments: &[Fragment], current: usize, clock: f64, showing_from: f64) -> Option<usize> {
    let at = fragment_at(fragments, clock);
    (clock < showing_from - SEEK_BACK || (at > current && current < fragments.len())).then_some(at)
}

/// Whether nothing is decoded from this sample's picture (`nal_ref_idc` 0 on all of its
/// slices): it can be left out when it wouldn't show anyway.
fn disposable(sample: &[u8], nal_len: usize) -> bool {
    let (mut i, mut slices) = (0, 0);
    while i + nal_len <= sample.len() {
        let len = sample[i..i + nal_len].iter().fold(0usize, |n, b| n << 8 | *b as usize);
        i += nal_len;
        let Some(&header) = sample.get(i) else { break };
        // Coded slices: 1, and 5 for the pictures everything after starts from.
        if matches!(header & 0x1f, 1 | 5) {
            if header >> 5 & 3 != 0 {
                return false;
            }
            slices += 1;
        }
        i += len;
    }
    slices > 0
}

/// Fresh URLs for a video whose URL is refused partway, as the audio gets them.
struct Renewal<'a> {
    stream: &'a VideoStream,
    refresh: &'a Refresh,
    shared: &'a Shared,
    /// Fresh URLs since any bytes came: past `MAX_REFRESHES` another won't help either.
    count: Cell<u32>,
}

impl Renewal<'_> {
    /// The very same file at a fresh URL, for the `refused` one, and the client to fetch it with; `None` when there's none to be had, or once stopped.
    fn renew(&self, rt: &tokio::runtime::Runtime, refused: &str) -> Option<(reqwest::Client, VideoStream)> {
        // `same_file` would turn any down.
        if self.stream.size.is_none() {
            log::warn!("video URL refused, and not refreshed: the file's size isn't known");
            return None;
        }
        if self.count.get() >= crate::stream::MAX_REFRESHES {
            log::warn!("video URL still refused after {} refreshes", self.count.get());
            return None;
        }
        let stopped = || self.shared.stop.load(Ordering::Relaxed);
        if stopped() {
            return None;
        }
        self.count.set(self.count.get() + 1);
        let mut task = (self.refresh)(refused);
        let fresh = rt.block_on(async {
            loop {
                if let Ok(done) = tokio::time::timeout(LOOK_EVERY, &mut task).await {
                    return Some(done.unwrap_or_else(|e| Err(e.into())));
                }
                if stopped() {
                    task.abort();
                    return None;
                }
            }
        })?;
        match fresh {
            // What's fetched so far, and the index, are the first one's.
            Ok((_, fresh)) if !same_file(self.stream, &fresh) => {
                log::warn!("video URL refresh: it's another file now");
                None
            }
            Ok((http, fresh)) => {
                log::info!("video URL refreshed after 403");
                Some((http, fresh))
            }
            Err(e) => {
                log::warn!("video URL refresh failed: {e:#}");
                None
            }
        }
    }
}

/// Whether two streams are the same bytes. One of unknown size can't be told.
fn same_file(a: &VideoStream, b: &VideoStream) -> bool {
    let file = |s: &VideoStream| (s.itag, s.size, s.init_end, s.index);
    a.size.is_some() && file(a) == file(b)
}

/// A range of the video, read as it arrives. One that breaks off goes on from where it got
/// to, three times. A host that can't be reached or answers nothing passes it to the
/// second host the URL names, as the audio does (#372). A URL that's refused is replaced
/// with a fresh one (#935).
struct Download<'a> {
    rt: &'a tokio::runtime::Runtime,
    http: &'a RefCell<reqwest::Client>,
    url: &'a RefCell<String>,
    /// The one `url` was made for.
    user_agent: &'a RefCell<String>,
    /// The HLS master playlist that came with `url`.
    master: &'a RefCell<Option<String>>,
    renewal: &'a Renewal<'a>,
    from: u64,
    to: u64,
    resp: Option<reqwest::Response>,
    tries: u32,
}

impl Download<'_> {
    /// Add what has arrived since to `buf`: false once all of it has.
    fn more(&mut self, buf: &mut Vec<u8>) -> anyhow::Result<bool> {
        loop {
            let at = self.from + buf.len() as u64;
            if at > self.to {
                return Ok(false);
            }
            let got = self.rt.block_on(async {
                if self.resp.is_none() {
                    let url = format!("{}&range={at}-{}", self.url.borrow(), self.to);
                    let request = self.http.borrow().get(&url).header("User-Agent", self.user_agent.borrow().as_str());
                    self.resp = Some(request.timeout(Duration::from_secs(30)).send().await?.error_for_status()?);
                }
                self.resp.as_mut().expect("just set").chunk().await
            });
            // Errors leave the URL out: it carries the client's IP address and signatures (logs).
            let got = got.map_err(|e: reqwest::Error| anyhow::Error::from(e.without_url()));
            match got {
                Ok(Some(chunk)) => {
                    self.renewal.count.set(0);
                    buf.extend_from_slice(&chunk);
                    return Ok(true);
                }
                // Ended short: ask for the rest.
                Ok(None) => self.resp = None,
                Err(e) => {
                    self.resp = None;
                    // Not a try lost: the first host was never going to answer.
                    let next = unresponsive(&e).then(|| crate::stream::second_host(&self.url.borrow())).flatten();
                    if let Some(next) = next {
                        log::warn!("video host unreachable or not answering, trying the other one YouTube named");
                        *self.url.borrow_mut() = next;
                        continue;
                    }
                    if crate::stream::is_forbidden(&e) {
                        let Some((http, fresh)) = self.renewal.renew(self.rt, &self.url.borrow()) else { return Err(e) };
                        *self.http.borrow_mut() = http;
                        *self.url.borrow_mut() = fresh.url;
                        *self.user_agent.borrow_mut() = fresh.user_agent;
                        if fresh.hls.is_some() {
                            *self.master.borrow_mut() = fresh.hls;
                        }
                        continue;
                    }
                    self.tries += 1;
                    if self.tries >= 3 {
                        return Err(e);
                    }
                }
            }
        }
    }

    fn all(mut self) -> anyhow::Result<Vec<u8>> {
        let mut buf = Vec::new();
        while self.more(&mut buf)? {}
        Ok(buf)
    }
}

/// Refused, or nothing in the request's 30 s: worth the second host. A status (a 403 for
/// an expired URL) isn't the host's doing.
fn unresponsive(e: &anyhow::Error) -> bool {
    e.downcast_ref::<reqwest::Error>().is_some_and(|e| e.is_connect() || e.is_timeout())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(body);
        v
    }

    fn u32s(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    fn track() -> Track {
        Track { params: vec![], nal_len: 4, timescale: 1000, default_duration: 40, start: 80, colors: Colors::default() }
    }

    /// A video host that refuses the connection: the range comes from the URL's second
    /// host (#372), and so do the requests after it. Retried on the first, it never would.
    #[test]
    fn an_unreachable_host_falls_back_to_the_second_one() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for socket in listener.incoming() {
                let Ok(mut socket) = socket else { return };
                let _ = socket.read(&mut [0; 4096]);
                let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc");
            }
        });
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        // The first host's address listens on nothing; the second's is the server.
        let http = reqwest::Client::builder()
            .no_proxy()
            .resolve("rr4---sn-first.googlevideo.com", "[::1]:0".parse().unwrap())
            .resolve("rr2---sn-second.googlevideo.com", "127.0.0.1:0".parse().unwrap())
            .build()
            .unwrap();
        let http = RefCell::new(http);
        let url = RefCell::new(format!("http://rr4---sn-first.googlevideo.com:{port}/videoplayback?mn=sn-first,sn-second&fvip=2"));
        let refresh: Refresh = Box::new(|_| unreachable!("nothing was refused"));
        let renewal = Renewal { stream: &file_at(String::new(), 3), refresh: &refresh, shared: &Shared::default(), count: Cell::new(0) };
        let user_agent = RefCell::default();
        let master = RefCell::new(None);
        let download = || Download { rt: &rt, http: &http, url: &url, user_agent: &user_agent, master: &master, renewal: &renewal, from: 0, to: 2, resp: None, tries: 0 };
        assert_eq!(download().all().unwrap(), b"abc");
        assert!(url.borrow().contains("//rr2---sn-second.googlevideo.com:"));
        assert_eq!(download().all().unwrap(), b"abc");
    }

    fn file_at(url: String, size: u64) -> VideoStream {
        VideoStream { url, itag: 136, size: Some(size), width: 1280, height: 720, init_end: 99, index: (100, 199), user_agent: "agent 0".into(), hls: None }
    }

    /// Downloads a file of 1000 bytes whose `n`th URL (0: the first) is refused from byte
    /// `serves(n)` on, with `change` made to each fresh stream. Fresh ones are refused
    /// altogether to any client but the one that came with them, and each is to any user
    /// agent but its own. What came of it, and how many fresh URLs were asked for.
    fn download_refused(serves: fn(usize) -> usize, change: fn(&mut VideoStream)) -> (anyhow::Result<Vec<u8>>, usize) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for socket in listener.incoming() {
                let Ok(mut socket) = socket else { return };
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut chunk = [0; 1024];
                    match socket.read(&mut chunk) {
                        Ok(n) if n > 0 => request.extend_from_slice(&chunk[..n]),
                        _ => break,
                    }
                }
                let request = String::from_utf8_lossy(&request);
                let line = request.lines().next().unwrap_or_default().to_owned();
                let number = |after: &str| line.split_once(after).unwrap().1.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse::<usize>().unwrap();
                let (from, until) = (number("range="), serves(number("/file")).min(number("-") + 1));
                let has = |header: &str| request.to_ascii_lowercase().contains(&format!("\r\n{header} {}\r\n", number("/file")));
                let own = has("user-agent: agent") && (number("/file") == 0 || has("x-resolved:"));
                let (status, body) = if own && from < until { ("200 OK", test_file()[from..until].to_vec()) } else { ("403 Forbidden", Vec::new()) };
                let _ = socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
                let _ = socket.write_all(&body);
            }
        });
        // As the app's: another runtime than the one the download waits on.
        let app = tokio::runtime::Builder::new_multi_thread().worker_threads(1).build().unwrap();
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let refresh: Refresh = Box::new({
            let (base, asked, app) = (base.clone(), asked.clone(), app.handle().clone());
            move |refused| {
                let n = asked.fetch_add(1, Ordering::Relaxed) + 1;
                assert_eq!(refused, format!("{base}/file{}?ip=192.0.2.1", n - 1));
                let mut fresh = file_at(format!("{base}/file{n}?ip=192.0.2.1"), 1000);
                fresh.user_agent = format!("agent {n}");
                change(&mut fresh);
                let headers = reqwest::header::HeaderMap::from_iter([(reqwest::header::HeaderName::from_static("x-resolved"), n.into())]);
                let http = reqwest::Client::builder().no_proxy().default_headers(headers).build().unwrap();
                app.spawn(async move { Ok((http, fresh)) })
            }
        });
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let http = RefCell::new(reqwest::Client::builder().no_proxy().build().unwrap());
        let stream = file_at(format!("{base}/file0?ip=192.0.2.1"), 1000);
        let (url, user_agent) = (RefCell::new(stream.url.clone()), RefCell::new(stream.user_agent.clone()));
        let master = RefCell::new(None);
        let renewal = Renewal { stream: &stream, refresh: &refresh, shared: &Shared::default(), count: Cell::new(0) };
        // In two requests, as a video's fragments are: the second goes on with what the first got.
        let part = |from, to| Download { rt: &rt, http: &http, url: &url, user_agent: &user_agent, master: &master, renewal: &renewal, from, to, resp: None, tries: 0 }.all();
        let got = part(0, 499).and_then(|start| Ok([start, part(500, 999)?].concat()));
        (got, asked.load(Ordering::Relaxed))
    }

    fn test_file() -> Vec<u8> {
        (0..1000).map(|i| (i % 251) as u8).collect()
    }

    /// Neither the URL nor the address in it.
    fn assert_no_url(e: &anyhow::Error) {
        for text in [format!("{e:#}"), format!("{e:?}")] {
            assert!(!text.contains("http://") && !text.contains("192.0.2.1") && !text.contains("/file"), "{text}");
        }
    }

    #[test]
    fn a_url_refused_partway_goes_on_from_a_fresh_one() {
        let (got, asked) = download_refused(|n| [400, 1000][n], |_| {});
        assert!(got.unwrap() == test_file(), "it has other bytes than the file's");
        assert_eq!(asked, 1);
        // Refused from the first byte, as the header would be.
        let (got, asked) = download_refused(|n| [0, 1000][n], |_| {});
        assert!(got.unwrap() == test_file(), "it has other bytes than the file's");
        assert_eq!(asked, 1);
    }

    #[test]
    fn a_video_refused_on_every_fresh_url_stops() {
        let (got, asked) = download_refused(|_| 400, |_| {});
        let e = got.unwrap_err();
        assert!(crate::stream::is_forbidden(&e), "{e:#}");
        assert_no_url(&e);
        assert_eq!(asked, crate::stream::MAX_REFRESHES as usize);
    }

    #[test]
    fn bytes_from_a_fresh_url_make_room_for_more_of_them() {
        // Every other URL gets 200 bytes further, so each time it takes as many as are allowed.
        let (got, asked) = download_refused(|n| (n / 2 + 1) * 200, |_| {});
        assert!(got.unwrap() == test_file(), "it has other bytes than the file's");
        assert_eq!(asked, 8);
    }

    #[test]
    fn a_fresh_url_of_another_file_is_turned_down() {
        let changes: [fn(&mut VideoStream); 5] = [|s| s.itag = 298, |s| s.size = Some(1001), |s| s.size = None, |s| s.init_end = 98, |s| s.index = (100, 200)];
        for change in changes {
            let (got, asked) = download_refused(|n| [400, 1000][n], change);
            assert!(crate::stream::is_forbidden(&got.unwrap_err()));
            assert_eq!(asked, 1);
        }
    }

    #[test]
    fn an_unreachable_video_hosts_error_has_no_url() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let http = RefCell::new(reqwest::Client::builder().no_proxy().build().unwrap());
        // Nothing listens there once it's let go.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let url = RefCell::new(format!("http://{closed}/file0?ip=192.0.2.1"));
        let refresh: Refresh = Box::new(|_| unreachable!("nothing was refused"));
        let renewal = Renewal { stream: &file_at(String::new(), 3), refresh: &refresh, shared: &Shared::default(), count: Cell::new(0) };
        let user_agent = RefCell::default();
        let e = Download { rt: &rt, http: &http, url: &url, user_agent: &user_agent, master: &RefCell::new(None), renewal: &renewal, from: 0, to: 2, resp: None, tries: 0 }.all().unwrap_err();
        assert_no_url(&e);
    }

    #[test]
    fn stopping_ends_the_wait_for_a_fresh_url() {
        let app = tokio::runtime::Builder::new_multi_thread().worker_threads(1).build().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let shared = Arc::new(Shared::default());
        // A player that never answers. What it holds goes when it's called off.
        let held = Arc::new(());
        let waiting = std::thread::spawn({
            let (shared, held, app) = (shared.clone(), held.clone(), app.handle().clone());
            move || {
                let refresh: Refresh = Box::new(move |_: &str| {
                    let held = held.clone();
                    tx.send(()).unwrap();
                    app.spawn(async move {
                        let _held = held;
                        std::future::pending().await
                    })
                });
                let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
                Renewal { stream: &file_at(String::new(), 3), refresh: &refresh, shared: &shared, count: Cell::new(0) }.renew(&rt, "")
            }
        });
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let since = std::time::Instant::now();
        shared.stop();
        assert!(waiting.join().unwrap().is_none());
        assert!(since.elapsed() < Duration::from_secs(5), "{:?}", since.elapsed());
        while Arc::strong_count(&held) > 1 {
            assert!(since.elapsed() < Duration::from_secs(5), "the request goes on");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_file_of_unknown_size_isnt_asked_for_again() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let refresh: Refresh = Box::new(|_| unreachable!("no answer would do"));
        let stream = VideoStream { size: None, ..file_at(String::new(), 0) };
        assert!(Renewal { stream: &stream, refresh: &refresh, shared: &Shared::default(), count: Cell::new(0) }.renew(&rt, "").is_none());
    }

    /// A frame's bytes, from x264: one 160×90 IDR picture, with the SPS/PPS it needs.
    const SPS: [u8; 23] = [0x67, 0x42, 0xc0, 0x1e, 0xdc, 0x28, 0xdf, 0x93, 0x01, 0x10, 0x00, 0x00, 0x03, 0x00, 0x10, 0x00, 0x00, 0x03, 0x03, 0x20, 0xf1, 0x62, 0xf8];
    const PPS: [u8; 5] = [0x68, 0xce, 0x0f, 0x2c, 0x80];
    const IDR: [u8; 57] = [
        0x65, 0x88, 0x84, 0x04, 0xbc, 0x98, 0xa0, 0x00, 0x20, 0x2f, 0x27, 0x27, 0x27, 0x27, 0x27, 0x27, 0x27, 0x27, 0x27, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7,
        0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75,
        0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x78,
    ];

    /// The player's thread leaves its connections alone while it naps. A song's request to
    /// the same host mustn't go out on one of them: it would wait for the nap to end.
    #[test]
    fn a_resting_player_doesnt_hold_up_the_audio() {
        use std::io::{Read, Write};
        const PARTS: usize = 20;
        let mut sample = (IDR.len() as u32).to_be_bytes().to_vec();
        sample.extend_from_slice(&IDR);
        let avcc = {
            let mut c = vec![1, 0x42, 0xc0, 0x1e, 0xff, 0xe1];
            c.extend((SPS.len() as u16).to_be_bytes());
            c.extend(SPS);
            c.push(1);
            c.extend((PPS.len() as u16).to_be_bytes());
            c.extend(PPS);
            let mut stsd = b"avcC".to_vec();
            stsd.extend(c);
            boxed(b"stsd", &stsd)
        };
        let track = [boxed(b"mdhd", &u32s(&[0, 0, 0, 1000, 0, 0])), boxed(b"minf", &boxed(b"stbl", &avcc))].concat();
        let head = boxed(b"moov", &boxed(b"trak", &boxed(b"mdia", &track)));
        let fragment = |time: u32, offset: u32| {
            let tfhd = boxed(b"tfhd", &u32s(&[0, 1]));
            let tfdt = boxed(b"tfdt", &u32s(&[0, time]));
            let trun = boxed(b"trun", &u32s(&[0x301, 1, offset, 1000, sample.len() as u32]));
            let traf = boxed(b"traf", &[tfhd, tfdt, trun].concat());
            let moof = boxed(b"moof", &traf);
            [moof, boxed(b"mdat", &sample)].concat()
        };
        let probe = fragment(0, 0);
        let moof_len = probe.len() - sample.len() - 8;
        let frag_len = probe.len();
        let parts: Vec<Vec<u8>> = (0..PARTS as u32).map(|i| fragment(i * 1000, moof_len as u32 + 8)).collect();
        let entries: Vec<u32> = (0..PARTS).flat_map(|_| [frag_len as u32, 1000, 0]).collect();
        let index = boxed(b"sidx", &[u32s(&[0, 1, 1000, 0, 0, PARTS as u32]), u32s(&entries)].concat());
        let (init_end, index_end) = (head.len() as u64 - 1, (head.len() + index.len()) as u64 - 1);
        let file = [head, index, parts.concat()].concat();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file?a=1", listener.local_addr().unwrap());
        let size = file.len() as u64;
        let (tx, served) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for socket in listener.incoming() {
                let (Ok(mut socket), file, tx) = (socket, file.clone(), tx.clone()) else { return };
                // Kept open for further requests, as a video host does.
                std::thread::spawn(move || {
                    let mut request = [0; 4096];
                    while let Ok(n @ 1..) = socket.read(&mut request) {
                        let request = String::from_utf8_lossy(&request[..n]);
                        let (from, to) = request.split_once("range=").unwrap().1.split_once(' ').unwrap().0.split_once('-').unwrap();
                        let body = &file[from.parse().unwrap()..=to.parse().unwrap()];
                        std::thread::sleep(Duration::from_millis(5));
                        let _ = socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes());
                        let _ = socket.write_all(body);
                        let _ = tx.send(());
                    }
                });
            }
        });

        let stream = VideoStream { init_end, index: (init_end + 1, index_end), width: 160, height: 90, ..file_at(url.clone(), size) };
        // The same client for the player and the song's request, so a held connection would show.
        // No idle pooling: the client is driven by the player's runtime, which rests while the
        // worker waits, so a reused connection's driver would not run.
        let http = reqwest::Client::builder().no_proxy().pool_max_idle_per_host(0).build().unwrap();
        let player = Player::start_with(stream, Arc::default(), Box::new(|_| unreachable!("nothing was refused")), Arc::default(), http.clone());
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while player.shared.frames.lock().unwrap().len() < READY {
            assert!(std::time::Instant::now() < deadline, "the player never filled its frame queue");
            assert!(!player.failed(), "the player failed instead of resting");
            std::thread::sleep(Duration::from_millis(10));
        }
        // Taking a frame wakes it: the worker is alive, not a panicked thread that left frames.
        let taken = player.shared.frames.lock().unwrap().pop_front();
        assert!(taken.is_some());
        player.shared.took();
        while player.shared.frames.lock().unwrap().len() < READY {
            assert!(std::time::Instant::now() < deadline, "the resting player never woke up");
            assert!(!player.failed(), "the player failed after waking");
            std::thread::sleep(Duration::from_millis(10));
        }
        // No further requests go out while it waits for room: let the one in flight settle, then it is resting.
        std::thread::sleep(Duration::from_millis(150));
        while served.try_recv().is_ok() {}
        std::thread::sleep(Duration::from_millis(150));
        assert!(served.try_recv().is_err(), "the resting player kept requesting fragments");
        assert!(!player.failed(), "the player is still alive and waiting");
        let app = tokio::runtime::Runtime::new().unwrap();
        let audio = async {
            let sent = tokio::time::timeout(Duration::from_secs(5), http.get(format!("{url}&range=0-9")).send()).await;
            let resp = sent.expect("the song's request got no answer").expect("the song's request failed");
            resp.bytes().await.expect("reading the song's response failed")
        };
        assert_eq!(app.block_on(audio).len(), 10);
        assert!(!player.failed());
    }

    #[test]
    fn the_glow_follows_the_colours_where_they_are() {
        let (w, h) = (64, 36);
        let pixels = (0..w * h).map(|i| if i % w < w / 2 { egui::Color32::from_rgb(200, 0, 0) } else { egui::Color32::from_rgb(0, 0, 200) }).collect();
        let glow = glow_colors(&egui::ColorImage { size: [w, h], source_size: egui::vec2(w as f32, h as f32), pixels });
        assert_eq!(glow.len(), GLOW_SIZE[0] * GLOW_SIZE[1]);
        assert_eq!(glow[0], [200.0, 0.0, 0.0]);
        assert_eq!(glow[GLOW_SIZE[0] - 1], [0.0, 0.0, 200.0]);
    }

    #[test]
    fn a_row_of_pixels_has_each_ones_own_light_and_the_colour_it_shares() {
        // Every light with colours all over, in rows of even and odd width, with the
        // decoder's padding after them.
        let y: Vec<u8> = (0..=255).chain([9; 16]).collect();
        let (u, v): (Vec<u8>, Vec<u8>) = (0..136).map(|i: u32| ((i * 37 % 256) as u8, (i * 91 % 256) as u8)).unzip();
        for colors in [Colors::default(), Colors { full_range: true, bt601: true }] {
            let m = colors.to_rgb();
            for w in [0, 1, 2, 7, 255, 256] {
                let mut row = vec![egui::Color32::BLACK; w];
                rgb_row(m, &y, &u, &v, &mut row);
                let one_by_one: Vec<_> = (0..w).map(|x| m.rgb(y[x] as i32, u[x / 2], v[x / 2])).collect();
                assert_eq!(row, one_by_one, "{w} wide");
            }
        }
    }

    // SPS NAL units from YouTube's H.264 (a 360p Main and a 1080p High stream), which say
    // TV range and BT.709.
    const SPS_360: [u8; 29] = [0x67, 0x4d, 0x40, 0x1e, 0xe8, 0x80, 0x50, 0x17, 0xfc, 0xb8, 0x0b, 0x50, 0x10, 0x10, 0x14, 0x00, 0x00, 0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xc8, 0x3c, 0x58, 0xb4, 0x48];
    const SPS_1080: [u8; 30] = [0x67, 0x64, 0x00, 0x28, 0xac, 0xd1, 0x00, 0x78, 0x02, 0x27, 0xe5, 0xc0, 0x5a, 0x80, 0x80, 0x80, 0xa0, 0x00, 0x00, 0x03, 0x00, 0x20, 0x00, 0x00, 0x06, 0x41, 0xe3, 0x06, 0x22, 0x40];

    #[test]
    fn a_streams_header_says_what_range_and_matrix_its_colours_are_in() {
        let tv_709 = Colors { full_range: false, bt601: false };
        assert_eq!(sps_colors(&SPS_360), Some(tv_709));
        assert_eq!(sps_colors(&SPS_1080), Some(tv_709));
        // The same header with its full-range bit set.
        let mut full = SPS_360;
        full[11] |= 0x20;
        assert_eq!(sps_colors(&full), Some(Colors { full_range: true, bt601: false }));
        // Cut off before it gets there; not an SPS at all.
        assert_eq!(sps_colors(&SPS_360[..8]), None);
        assert_eq!(sps_colors(&[0x68, 0xee, 0x3c, 0x80]), None);
    }

    #[test]
    fn tv_range_black_and_white_are_black_and_white() {
        let tv = Colors::default().to_rgb();
        assert_eq!(tv.rgb(16, 128, 128), egui::Color32::BLACK);
        assert_eq!(tv.rgb(235, 128, 128), egui::Color32::WHITE);
        assert_eq!(tv.rgb(126, 128, 128), egui::Color32::from_gray(128));
        // BT.709's pure red: Y 63, U 102, V 240.
        let [r, g, b, _] = tv.rgb(63, 102, 240).to_array();
        assert!(r >= 253 && g <= 2 && b <= 2, "{r} {g} {b}");
        // Full range is as it was.
        let full = Colors { full_range: true, bt601: true }.to_rgb();
        assert_eq!(full.rgb(0, 128, 128), egui::Color32::BLACK);
        assert_eq!(full.rgb(255, 128, 128), egui::Color32::WHITE);
    }

    #[test]
    fn nal_units_get_start_codes() {
        let sample = [0, 0, 0, 2, 9, 9, 0, 0, 0, 1, 7];
        assert_eq!(annex_b(&sample, 4), [0, 0, 0, 1, 9, 9, 0, 0, 0, 1, 7]);
        // Cut off: what's whole stays.
        assert_eq!(annex_b(&sample[..9], 4), [0, 0, 0, 1, 9, 9]);
    }

    #[test]
    fn hls_pictures_become_samples_as_the_file_has_them() {
        // An access unit delimiter, an SPS after a 4-byte start code, a slice after a 3-byte one.
        let idr = [0, 0, 0, 1, 9, 0xf0, 0, 0, 0, 1, 0x67, 0x4d, 0, 0, 1, 0x65, 0x88, 0];
        let p = [0, 0, 1, 0x01, 0x9a];
        assert_eq!(split_annex_b(&idr), [&[9, 0xf0][..], &[0x67, 0x4d], &[0x65, 0x88]]);
        let units = [crate::hls::AccessUnit { pts: 0.5, dts: 0.45, data: idr.to_vec() }, crate::hls::AccessUnit { pts: 0.55, dts: 0.5, data: p.to_vec() }];
        let (bytes, samples) = hls_samples(&units, 0.05);
        assert_eq!(bytes, [0, 0, 0, 2, 9, 0xf0, 0, 0, 0, 2, 0x67, 0x4d, 0, 0, 0, 2, 0x65, 0x88, 0, 0, 0, 2, 0x01, 0x9a]);
        assert_eq!(samples, [Sample { at: 0, size: 18, pts: 0.45 }, Sample { at: 18, size: 6, pts: 0.55 - 0.05 }]);
        // Back to start codes for the decoder; a slice nothing refers to can be left out.
        assert_eq!(annex_b(&bytes[18..], 4), [0, 0, 0, 1, 0x01, 0x9a]);
        assert!(disposable(&bytes[18..], 4) && !disposable(&bytes[..18], 4));
    }

    #[test]
    fn any_jump_outside_whats_decoded_starts_over_where_the_clock_is() {
        let fragments: Vec<Fragment> = (0..5).map(|i| Fragment { offset: i * 100, size: 100, start: i as f64 * 6.0 }).collect();
        // Playing along in fragment 1, frames ready from 7 s.
        assert_eq!(seek_target(&fragments, 1, 7.0, 7.0), None);
        // A skip of a few seconds on, into the next fragment: from there, not decoding
        // the rest of this one first.
        assert_eq!(seek_target(&fragments, 1, 12.5, 7.0), Some(2));
        // A few seconds back, inside what was decoded: over from that fragment.
        assert_eq!(seek_target(&fragments, 1, 4.0, 7.0), Some(0));
        // Just behind what's ready is no seek.
        assert_eq!(seek_target(&fragments, 1, 6.8, 7.0), None);
        // Past the last fragment, there's nothing further to go to.
        assert_eq!(seek_target(&fragments, 5, 29.0, 28.0), None);
    }

    #[test]
    fn only_pictures_nothing_is_made_from_can_be_left_out() {
        // Length-prefixed NAL units: a header byte each (ref_idc in bits 5-6, type below).
        let sample = |headers: &[u8]| headers.iter().flat_map(|&h| [0, 0, 0, 2, h, 0xAA]).collect::<Vec<u8>>();
        assert!(disposable(&sample(&[0x01]), 4)); // a B slice nothing refers to
        assert!(!disposable(&sample(&[0x21]), 4)); // a slice that's referred to
        assert!(!disposable(&sample(&[0x65]), 4)); // the picture a fragment starts from
        assert!(!disposable(&sample(&[0x06, 0x09]), 4)); // no picture at all
        assert!(!disposable(&sample(&[0x01, 0x41]), 4)); // one slice referred to
    }

    #[test]
    fn the_index_lists_fragments_from_after_itself() {
        // Version 0: id, timescale 1000, first pts 0, first offset 10, reserved, 2 references.
        let mut sidx = u32s(&[0, 1, 1000, 0, 10]);
        sidx.extend_from_slice(&[0, 0, 0, 2]);
        sidx.extend(u32s(&[500, 5000, 0, 700, 4000, 0]));
        let f = parse_index(&sidx, 100).unwrap();
        assert_eq!(f, [Fragment { offset: 110, size: 500, start: 0.0 }, Fragment { offset: 610, size: 700, start: 5.0 }]);
        assert_eq!(fragment_at(&f, 0.0), 0);
        assert_eq!(fragment_at(&f, 4.9), 0);
        assert_eq!(fragment_at(&f, 5.0), 1);
        assert_eq!(fragment_at(&f, 99.0), 1);
    }

    #[test]
    fn samples_show_in_display_order_with_the_first_at_zero() {
        // tfhd: no defaults. tfdt v0: base 0. trun: data offset, size and composition offset per sample.
        let tfhd = boxed(b"tfhd", &u32s(&[0, 1]));
        let tfdt = boxed(b"tfdt", &u32s(&[0, 0]));
        let flags = 0x1 | 0x200 | 0x800;
        let trun = boxed(b"trun", &u32s(&[flags, 2, 500, 10, 80, 20, 120]));
        let traf = boxed(b"traf", &[tfhd, tfdt, trun].concat());
        let moof = boxed(b"moof", &traf);
        let samples = parse_fragment(&moof, &track());
        // First: decode time 0 + 80 - start 80. Second: decode time 40 + 120 - 80.
        assert_eq!(samples, [Sample { at: 500, size: 10, pts: 0.0 }, Sample { at: 510, size: 20, pts: 0.08 }]);
    }

    #[test]
    fn a_fragment_cut_short_has_no_made_up_samples() {
        let moof = boxed(b"moof", &[0; 40]);
        assert!(parse_fragment(&moof[..20], &track()).is_empty());
        assert!(parse_fragment(&moof, &track()).is_empty());
    }

    #[test]
    fn frames_leave_the_decoder_soonest_first() {
        let mut heap = BinaryHeap::new();
        for p in [0.2, 0.0, 0.1] {
            heap.push(Pts(p));
        }
        assert_eq!([heap.pop().unwrap().0, heap.pop().unwrap().0, heap.pop().unwrap().0], [0.0, 0.1, 0.2]);
    }

    /// A 160×90 frame, grey inside `inner` (in pixels) and black around it.
    fn framed(inner: egui::Rect) -> egui::ColorImage {
        let (w, h) = (160, 90);
        let pixels = (0..w * h).map(|i| if inner.contains(egui::pos2((i % w) as f32 + 0.5, (i / w) as f32 + 0.5)) { egui::Color32::from_gray(120) } else { egui::Color32::BLACK }).collect();
        egui::ColorImage { size: [w, h], source_size: egui::vec2(w as f32, h as f32), pixels }
    }

    #[test]
    fn a_4_3_video_sent_as_16_9_has_its_side_bars_found() {
        // 120 of 160 wide: 20 px bars each side, plus 2 for their edge.
        let uv = content_uv(&framed(egui::Rect::from_min_max(egui::pos2(20.0, 0.0), egui::pos2(140.0, 90.0)))).unwrap();
        assert!((uv.left() - 22.0 / 160.0).abs() < 1e-4 && (uv.right() - 138.0 / 160.0).abs() < 1e-4, "{uv:?}");
        assert_eq!((uv.top(), uv.bottom()), (0.0, 1.0));
    }

    #[test]
    fn darkness_at_one_edge_or_all_over_isnt_bars() {
        // Dark down the left only: a dark scene, so nothing is cut.
        let uv = content_uv(&framed(egui::Rect::from_min_max(egui::pos2(30.0, 0.0), egui::pos2(160.0, 90.0)))).unwrap();
        assert_eq!(uv, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)));
        // All black: can't tell.
        assert_eq!(content_uv(&framed(egui::Rect::NOTHING)), None);
    }
}
