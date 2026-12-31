//! The player island's own glass: the page blurred under the pill, frost already mixed
//! in — kept out of the material system (glass.rs) because the island's backdrop is
//! the page itself, which only a read of the framebuffer can give. Sonora's bar surface
//! blurs what is behind it, pulls the blur's colours apart around their luma so they
//! come through the fill as a glow, and mixes most of the way toward the popover
//! colour. egui paints flat shapes and cannot re-filter what it has already drawn, so
//! on the OpenGL renderer (the one the app starts with) the pill's rect is read back
//! from the framebuffer whenever the page under it can have moved, blurred on the CPU
//! the way art.rs spreads covers, frosted here, and painted back the next frame — one
//! frame behind, which a blur hides. A page that hasn't moved keeps its last frost:
//! the read, the blur and the upload were most of what the browse view cost, and a
//! still page asked for them every frame (see [`REFRESH`]). wgpu draws through
//! eframe's own render pass and offers no read of its target, and Settings ›
//! Appearance's heavy-blur switch turns the read off, so both leave the pill opaque
//! on the popover colour the way sonora's non-translucent bar stands. GPUI's own
//! `backdrop_blur` is the priciest thing sonora's renderer does per frame, and it
//! keeps the same kind of escape hatch.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::glow::HasContext as _;
use egui::{Color32, ColorImage, Rect, TextureOptions};

/// How far the read reaches beyond the pill's edge, points: the kernel samples this
/// far around it, so its rim never has to smear whatever lies beside the pill — and
/// a patch past the frost's radius, so the full blur has room to run at any zoom.
const REACH: f32 = 24.0;
/// The blur's radius in points — sonora's bar frost (`BAR_BLUR`).
const RADIUS: f32 = 18.0;
/// How hard the frost pulls the blur's colours apart around their luma — sonora's
/// `BAR_SATURATION`: the saturation lets the colours under the fill come through as a
/// glow, so the bar still reads as glass.
const SATURATE: f32 = 1.8;
/// How far the frost mixes what passes under it toward the popover surface — sonora's
/// `BAR_FILL`, pulled in from seven tenths since this pill sits over the page raw (the
/// fork's window is never see-through at the OS, so no second wash runs under it).
const TINT: f32 = 0.5;
/// How long the last read stands while nothing else can have moved the page under
/// the pill. The frost's one slow mover of its own is the background's drift, a few
/// pixels a second — an 18-point blur shows no step between samples that far apart.
/// Everything faster (input, the pill's own glide, the page's own motions — a
/// shelf gliding it, a thumbnail fading in — the music's swell of the background,
/// the crossfade to new art, the frames the bar wasn't even drawn for) reads at
/// full rate instead of waiting this out; this only bounds the drift's frames.
const REFRESH: Duration = Duration::from_millis(100);

/// One framebuffer read from under the pill.
struct Grab {
    /// RGBA, rows bottom-up the way GL reads them, the pill's rect expanded by
    /// [`REACH`].
    rgba: Vec<u8>,
    w: usize,
    h: usize,
    /// The scale the read ran at, so the crop and the radius ride the same zoom the
    /// window draws with.
    ppp: f32,
    /// The pill's rect where the read was queued: the grab lands a frame later and
    /// the pill may have glided on, so the read is judged and recorded against
    /// where it was taken, not where the pill now stands.
    pill: Rect,
    /// The pill's top-left pixel within the read, so the crop follows it even where
    /// the screen's edges ate into the [`REACH`].
    at: (usize, usize),
}

/// The pill's blurred backdrop: read back on the GL thread, blurred here, painted back.
#[derive(Default)]
pub struct Glass {
    /// The last read, waiting for the frame that paints it.
    slot: Arc<Mutex<Option<Grab>>>,
    /// The blur as a texture, re-filled in place; `None` until the first read lands,
    /// so the very first frames stand on the fill alone.
    tex: Option<egui::TextureHandle>,
    /// Whether reads happen at all: OpenGL only, since wgpu gives no read of the
    /// surface it renders into.
    gl: bool,
    /// What the last grab read and when, to tell a frame that the page under the
    /// pill can't have changed since.
    last: Option<Read>,
    /// The frame the pill was last drawn in: a gap since then (now playing over
    /// the bar, the window hidden) means whatever stands under it went unchecked.
    drawn: Option<u64>,
    /// The box blur's scratch, kept between the reads that come back changed.
    scratch: Scratch,
}

/// What the last grab read, kept to judge whether the next one can be spared.
struct Read {
    /// Where the pill stood when the read was taken, and at what zoom: a move or
    /// a zoom since reads anew.
    pill: Rect,
    ppp: f32,
    /// The frost's own colour that frame mixed in: a new one re-frosts the same pixels.
    tint: Color32,
    /// A checksum of the read's bytes, to spare the blur when they match.
    sum: u64,
    at: Instant,
}

/// The box blur's scratch, kept between frames: the blur runs only when a read comes
/// back changed, but each run allocated its three buffers afresh before.
#[derive(Default)]
struct Scratch {
    tmp: Vec<u8>,
    line: Vec<u8>,
    out: Vec<u8>,
}

impl Glass {
    /// `gl` says this run draws through OpenGL, the only renderer that can hand the
    /// framebuffer's own pixels back.
    pub fn new(gl: bool) -> Self {
        Self { gl, ..Default::default() }
    }

    /// Whether the page under the pill must be read again this frame. It can have
    /// moved when: input arrived (a scroll, a hover); the pill itself moved, the zoom
    /// changed or the frost's tint did; the bar wasn't drawn every frame since the
    /// last read (now playing was over it, the window hidden); the page moves at the
    /// frame's own pace (`full_rate`: the background swelling with the music, the
    /// crossfade to new art, the page's own input-less motions — a shelf's glide,
    /// a thumbnail's fade); or simply [`REFRESH`]
    /// elapsed since the last one, the drift's own pace — the frost's one slow mover
    /// none of the rest covers.
    fn reads_again(&self, ui: &egui::Ui, pill: Rect, ppp: f32, tint: Color32, full_rate: bool) -> bool {
        // A gap since the pill was last drawn means whatever now stands under it was
        // never checked: now playing was over it, the window hidden, the pill away.
        let gap = self.drawn.is_none_or(|d| ui.ctx().cumulative_frame_nr() > d + 1);
        gap
            // A frame egui drew for input alone may still have changed the page under
            // the pill (a scroll, a hover's highlight); the frost never lags behind
            // what the user is doing.
            || ui.input(|i| !i.raw.events.is_empty())
            || full_rate
            || self.last.as_ref().is_none_or(|l| l.pill != pill || l.ppp != ppp || l.tint != tint)
            || self.last.as_ref().is_none_or(|l| l.at.elapsed() >= REFRESH)
    }

    /// Queue this frame's read, if the page under the pill can have moved, and return
    /// the frosted texture from the last read. Without GL or with heavy blur off, the
    /// caller paints the opaque popover surface.
    pub fn prepare(&mut self, ui: &egui::Ui, pill: Rect, on: bool, tint: Color32, full_rate: bool) -> Option<egui::TextureId> {
        if !on {
            // Drop the last read and the texture it frosted into: turning blur back
            // on must not paint pixels from before it went off. The fill stands
            // there until a fresh capture lands; between two ordinary samples the
            // texture is still kept and re-filled in place.
            self.slot.lock().unwrap().take();
            self.last = None;
            self.drawn = None;
            self.tex = None;
            return None;
        }
        if !self.gl || pill.any_nan() || pill.width() < 40.0 || pill.height() < 20.0 {
            return None;
        }
        let ppp = ui.ctx().pixels_per_point();
        // A grab that arrives is consumed first: this frame judges staleness against
        // it, not against the one before.
        if let Some(g) = self.slot.lock().unwrap().take() {
            let sum = fnv1a(&g.rgba);
            // The grab was taken where the pill stood when the read was queued, so
            // it is judged and recorded there: a glide since still reads anew.
            let (gpill, gppp) = (g.pill, g.ppp);
            let same = self.last.as_ref().is_some_and(|l| l.pill == gpill && l.ppp == gppp && l.tint == tint && l.sum == sum);
            if !same
                && let Some(img) = blurred(g, pill, tint, &mut self.scratch)
            {
                match &mut self.tex {
                    Some(tex) => tex.set(img, TextureOptions::LINEAR),
                    None => self.tex = Some(ui.ctx().load_texture("player-glass", img, TextureOptions::LINEAR)),
                }
            }
            self.last = Some(Read { pill: gpill, ppp: gppp, tint, sum, at: Instant::now() });
        }
        let read = self.reads_again(ui, pill, ppp, tint, full_rate);
        self.drawn = Some(ui.ctx().cumulative_frame_nr());
        if read {
            // Capture only the page, before any of the capsule's own shapes are painted.
            let rect = pill.expand(REACH);
            let slot = self.slot.clone();
            let cb = eframe::egui_glow::CallbackFn::new(move |info, painter| {
                let vp = info.viewport_in_pixels();
                if vp.width_px <= 0 || vp.height_px <= 0 {
                    return;
                }
                let mut rgba = vec![0u8; vp.width_px as usize * vp.height_px as usize * 4];
                unsafe {
                    painter.gl().read_pixels(
                        vp.left_px,
                        vp.from_bottom_px,
                        vp.width_px,
                        vp.height_px,
                        eframe::glow::RGBA,
                        eframe::glow::UNSIGNED_BYTE,
                        eframe::glow::PixelPackData::Slice(Some(&mut rgba)),
                    );
                }
                // A driver that hands nothing back leaves the slice all zero; keep the
                // frame's fill alone rather than paint a black pill out of it.
                let grab = (rgba.iter().any(|&b| b != 0)).then_some(Grab {
                    // The pill's corner in the read, in the same whole-pixel rounding the
                    // viewport was clamped with, so the crop rides the screen's edges.
                    at: (
                        ((pill.left() * ppp).round() as i32 - vp.left_px).max(0) as usize,
                        ((pill.top() * ppp).round() as i32 - vp.top_px).max(0) as usize,
                    ),
                    rgba,
                    w: vp.width_px as usize,
                    h: vp.height_px as usize,
                    ppp,
                    pill,
                });
                *slot.lock().unwrap() = grab;
            });
            ui.painter().add(egui::PaintCallback { rect, callback: Arc::new(cb) });
        }
        self.tex.as_ref().map(egui::TextureHandle::id)
    }
}

/// A sampled FNV-1a over the read's bytes: every second pixel whole, all four of
/// its bytes — still a fraction of the blur it spares. A change the frost could
/// show spans whole rows of the read (a row's highlight, a page's art) and lands
/// in any of its channels; one narrower than the stride is narrower than the
/// blur's own radius and invisible in it anyway.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes
        .chunks_exact(4)
        .step_by(2)
        .fold(0xcbf29ce484222325, |sum, px| {
            px.iter().fold(sum, |sum, &b| (sum ^ u64::from(b)).wrapping_mul(0x100000001b3))
        })
}

/// The grab frosted down to the pill's rect: two box passes, the saturation and the
/// popover tint, then the pill's own rounded rim as the alpha, premultiplied the way
/// egui's textures blend. `None` when nothing lies under the pill to frost, so the
/// caller stands the pill on its fill that frame.
fn blurred(g: Grab, pill: Rect, tint: Color32, s: &mut Scratch) -> Option<ColorImage> {
    let w = ((pill.width() * g.ppp).round() as usize).max(1);
    let h = ((pill.height() * g.ppp).round() as usize).max(1);
    // The room the read still has past the pill on every side: the screen's clamps can
    // eat into `REACH`, and whole-pixel rounding moves the edges by one either way, so
    // the blur may only sample this far past the rim — a kernel wider than the room
    // clamps at the read's edge and smears what lies beside the pill into it.
    let (ox, oy) = g.at;
    let room = ox.min(oy).min(g.w.saturating_sub(ox + w)).min(g.h.saturating_sub(oy + h));
    if room == 0 {
        // Nothing to sample past the pill: stand on the fill this frame.
        return None;
    }
    let rad = ((RADIUS * g.ppp).round() as usize).max(1).min(room);
    // The grab is spent with its blur: it runs in place on the read itself.
    let mut rgba = g.rgba;
    box_blur(&mut rgba, g.w, g.h, rad, s);
    box_blur(&mut rgba, g.w, g.h, rad, s);
    // The rim's radius rides the pill's height, kept inside it like the fill's own.
    let r = ((pill.height() / 2.0 * g.ppp).round()).min(w as f32 / 2.0).max(1.0);
    let (tr, tg, tb) = (tint.r() as f32, tint.g() as f32, tint.b() as f32);
    let mut img = ColorImage::new([w, h], vec![Color32::TRANSPARENT; w * h]);
    // The crop's corner came with the read, so a clamp at the screen's foot shifts it
    // instead of drifting off the pill.
    for y in 0..h {
        // The grab's rows run bottom-up; the image runs top-down.
        let sy = g.h - 1 - (oy + y);
        for x in 0..w {
            let i = (sy * g.w + ox + x) * 4;
            // Sonora's bar frost: the blurred page's colours are pulled apart around
            // their luma, so they glow through the fill, and the popover surface is
            // mixed in over them, so the pill keeps its contrast over bright art.
            let (c0, c1, c2) = (rgba[i] as f32, rgba[i + 1] as f32, rgba[i + 2] as f32);
            let luma = 0.299 * c0 + 0.587 * c1 + 0.114 * c2;
            let glow = |c: f32| (luma + (c - luma) * SATURATE).clamp(0.0, 255.0);
            let frost = |c: f32, t: f32| glow(c) * (1.0 - TINT) + t * TINT;
            let qx = (x as f32 + 0.5 - w as f32 / 2.0).abs() - (w as f32 / 2.0 - r);
            let qy = (y as f32 + 0.5 - h as f32 / 2.0).abs() - (h as f32 / 2.0 - r);
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
            let k = ((0.5 - d).clamp(0.0, 1.0) * 255.0).round() as u32;
            let prem = |c: u8| ((c as u32 * k) / 255) as u8;
            img.pixels[y * w + x] = Color32::from_rgba_premultiplied(
                prem(frost(c0, tr).round() as u8),
                prem(frost(c1, tg).round() as u8),
                prem(frost(c2, tb).round() as u8),
                k as u8,
            );
        }
    }
    Some(img)
}

/// One box-blur pass, horizontal then vertical over RGBA with edge-clamped windows,
/// a running sum per line so a frame's cost doesn't scale with the radius — art.rs
/// blurs a cover once per track, this runs whenever a read comes back changed. Two
/// passes read as the wide Gaussian the glass asks for.
fn box_blur(px: &mut [u8], w: usize, h: usize, r: usize, s: &mut Scratch) {
    if w < 2 || h < 2 {
        return;
    }
    let n = (2 * r + 1) as u32;
    s.tmp.resize(px.len(), 0);
    s.line.resize((w.max(h) + 2 * r) * 4, 0);
    s.out.resize(h * 4, 0);
    let (tmp, line, out) = (&mut s.tmp, &mut s.line, &mut s.out);
    for y in 0..h {
        // A row padded with its own edge pixels, summed as the window slides.
        pad(line, &px[y * w * 4..(y + 1) * w * 4], r);
        slide(&mut tmp[y * w * 4..(y + 1) * w * 4], line, w, r, n);
    }
    for x in 0..w {
        // The same pass down the columns the horizontal one wrote.
        pad_col(line, tmp, w, h, x, r);
        slide(out, line, h, r, n);
        for i in 0..h {
            let d = (i * w + x) * 4;
            px[d..d + 4].copy_from_slice(&out[i * 4..i * 4 + 4]);
        }
    }
}

/// A line of `count` pixels into the middle of the padded buffer, its first and last
/// pixel repeated to either side, so windows clamp at the edges.
fn pad(line: &mut [u8], src: &[u8], r: usize) {
    line[r * 4..r * 4 + src.len()].copy_from_slice(src);
    let count = src.len() / 4;
    for i in 0..r {
        line[i * 4..i * 4 + 4].copy_from_slice(&src[..4]);
        line[(r + count + i) * 4..(r + count + i) * 4 + 4].copy_from_slice(&src[src.len() - 4..]);
    }
}

/// The same padding for a column of `tmp`, read out strided.
fn pad_col(line: &mut [u8], tmp: &[u8], w: usize, h: usize, x: usize, r: usize) {
    for i in 0..h {
        let s = (i * w + x) * 4;
        line[(r + i) * 4..(r + i) * 4 + 4].copy_from_slice(&tmp[s..s + 4]);
    }
    for i in 0..r {
        let first = x * 4;
        line[i * 4..i * 4 + 4].copy_from_slice(&tmp[first..first + 4]);
        let last = ((h - 1) * w + x) * 4;
        line[(r + h + i) * 4..(r + h + i) * 4 + 4].copy_from_slice(&tmp[last..last + 4]);
    }
}

/// The running-sum walk over one padded line: output `x` averages the window at it,
/// then the window slides one over by adding the pixel past its end and dropping its
/// first.
fn slide(out: &mut [u8], line: &[u8], count: usize, r: usize, n: u32) {
    let mut sum = [0u32; 4];
    for x in 0..2 * r + 1 {
        for c in 0..4 {
            sum[c] += line[x * 4 + c] as u32;
        }
    }
    for x in 0..count {
        for c in 0..4 {
            out[x * 4 + c] = (sum[c] / n) as u8;
        }
        if x + 1 < count {
            for c in 0..4 {
                sum[c] += line[(x + 2 * r + 1) * 4 + c] as u32;
                sum[c] -= line[x * 4 + c] as u32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One egui pass over a shared context, with `events` as the frame's input.
    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, mut f: impl FnMut(&egui::Ui)) {
        let mut out = ctx.run_pass(egui::RawInput { events, ..Default::default() }, |ctx| {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("island"), egui::UiBuilder::new().max_rect(rect));
            f(&ui);
        });
        // No renderer sits under the test's pass to apply its texture deltas; an
        // unhandled one panics in its own drop.
        out.textures_delta.clear();
    }

    fn pill() -> Rect {
        Rect::from_min_size(egui::pos2(100.0, 700.0), egui::vec2(668.0, 64.0))
    }

    /// A grab as the pill's own read would queue it: a flat page under a pill-sized
    /// patch of screen with room for the blur on every side.
    fn grab() -> Grab {
        Grab { rgba: vec![77u8; 716 * 112 * 4], w: 716, h: 112, ppp: 1.0, pill: pill(), at: (24, 24) }
    }

    fn glass(last: Option<Read>, drawn: Option<u64>) -> Glass {
        Glass { last, drawn, ..Default::default() }
    }

    /// The first frame has nothing to stand on: it reads.
    #[test]
    fn the_first_frame_reads() {
        let ctx = egui::Context::default();
        frame(&ctx, vec![], |ui| {
            assert!(glass(None, None).reads_again(ui, pill(), 1.0, Color32::WHITE, false));
        });
    }

    /// A page that can't have moved — no input, the pill where it was, the last read
    /// fresher than the refresh — keeps its frost.
    #[test]
    fn a_still_page_between_refreshes_keeps_its_frost() {
        let ctx = egui::Context::default();
        let mut drawn = 0;
        frame(&ctx, vec![], |ui| drawn = ui.ctx().cumulative_frame_nr());
        frame(&ctx, vec![], |ui| {
            let g = glass(Some(Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: 0, at: Instant::now() }), Some(drawn));
            assert!(!g.reads_again(ui, pill(), 1.0, Color32::WHITE, false));
        });
    }

    /// Input may have moved the page under the pill (a scroll, a hover), so it reads.
    #[test]
    fn input_in_the_frame_reads_the_page_again() {
        let ctx = egui::Context::default();
        let mut drawn = 0;
        frame(&ctx, vec![], |ui| drawn = ui.ctx().cumulative_frame_nr());
        frame(&ctx, vec![egui::Event::PointerMoved(egui::pos2(1.0, 1.0))], |ui| {
            let g = glass(Some(Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: 0, at: Instant::now() }), Some(drawn));
            assert!(g.reads_again(ui, pill(), 1.0, Color32::WHITE, false));
        });
    }

    /// The pill's own glide, a zoom and a new tint all change what the frost would show.
    #[test]
    fn a_moved_pill_a_new_zoom_or_a_new_tint_reads_again() {
        let ctx = egui::Context::default();
        let mut drawn = 0;
        frame(&ctx, vec![], |ui| drawn = ui.ctx().cumulative_frame_nr());
        frame(&ctx, vec![], |ui| {
            let g = glass(Some(Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: 0, at: Instant::now() }), Some(drawn));
            let moved = Rect::from_min_size(egui::pos2(110.0, 700.0), pill().size());
            assert!(g.reads_again(ui, moved, 1.0, Color32::WHITE, false), "the pill's glide");
            assert!(g.reads_again(ui, pill(), 2.0, Color32::WHITE, false), "a zoom");
            assert!(g.reads_again(ui, pill(), 1.0, Color32::BLACK, false), "a new tint");
        });
    }

    /// Frames the bar wasn't drawn in (now playing over it, the window hidden) left
    /// whatever now stands under it unchecked, so the pill reads again when it returns.
    #[test]
    fn a_frame_the_bar_was_not_drawn_in_reads_again() {
        let ctx = egui::Context::default();
        let mut away = 0;
        frame(&ctx, vec![], |ui| away = ui.ctx().cumulative_frame_nr());
        frame(&ctx, vec![], |_| {});
        frame(&ctx, vec![], |ui| {
            let g = glass(Some(Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: 0, at: Instant::now() }), Some(away));
            assert!(g.reads_again(ui, pill(), 1.0, Color32::WHITE, false));
        });
    }

    /// The background's drift is slow enough that the frost only samples it at the
    /// refresh; the swell of the music is not, and keeps the full rate.
    #[test]
    fn the_drifts_pace_and_the_swell_judge_the_refresh() {
        let ctx = egui::Context::default();
        let mut drawn = 0;
        frame(&ctx, vec![], |ui| drawn = ui.ctx().cumulative_frame_nr());
        frame(&ctx, vec![], |ui| {
            let read = |at: Instant| Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: 0, at };
            let stale = glass(Some(read(Instant::now() - REFRESH)), Some(drawn));
            assert!(stale.reads_again(ui, pill(), 1.0, Color32::WHITE, false), "a read older than the refresh");
            let fresh = glass(Some(read(Instant::now() - REFRESH + Duration::from_millis(5))), Some(drawn));
            assert!(!fresh.reads_again(ui, pill(), 1.0, Color32::WHITE, false), "one just inside it stands");
            let swelling = glass(Some(read(Instant::now())), Some(drawn));
            assert!(swelling.reads_again(ui, pill(), 1.0, Color32::WHITE, true), "the music's swell reads at full rate");
        });
    }

    /// The checksum catches a change the frost could show — one spanning a row's
    /// worth of pixels, in any channel — while the same read comes to the same sum.
    #[test]
    fn the_read_checksum_catches_a_frost_visible_change() {
        let page = || vec![77u8; 64 * 400 * 4];
        let a = page();
        assert_eq!(fnv1a(&a), fnv1a(&a));
        let mut b = a.clone();
        b[640..704].fill(200);
        assert_ne!(fnv1a(&a), fnv1a(&b));
        // Green alone, no red byte moving: a red-only stride never saw this.
        let mut g = a.clone();
        for px in g.chunks_exact_mut(4) {
            px[1] = 200;
        }
        assert_ne!(fnv1a(&a), fnv1a(&g));
    }

    /// A read that comes back the same spares its blur and its upload; one that
    /// changed frosts the page under the pill.
    #[test]
    fn a_read_frosts_only_when_it_changed() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("island"), egui::UiBuilder::new().max_rect(rect));

            let mut same = Glass::new(true);
            let g = grab();
            same.last = Some(Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: fnv1a(&g.rgba), at: Instant::now() });
            same.drawn = Some(0);
            *same.slot.lock().unwrap() = Some(g);
            let _ = same.prepare(&ui, pill(), true, Color32::WHITE, false);
            assert!(same.tex.is_none(), "the same read kept the blur and the upload spared");

            let mut changed = Glass::new(true);
            let g = grab();
            changed.last = Some(Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: 0, at: Instant::now() });
            changed.drawn = Some(0);
            *changed.slot.lock().unwrap() = Some(g);
            let _ = changed.prepare(&ui, pill(), true, Color32::WHITE, false);
            assert!(changed.tex.is_some(), "a changed read frosted into the texture");
        });
        out.textures_delta.clear();
    }

    /// A grab is recorded where it was taken, not where the pill has glided to by
    /// the time it lands: the move since the capture still reads anew, so the
    /// glide keeps the per-frame capture it always had.
    #[test]
    fn a_grab_records_where_it_was_taken() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("island"), egui::UiBuilder::new().max_rect(rect));

            let mut g = Glass::new(true);
            *g.slot.lock().unwrap() = Some(grab());
            let moved = Rect::from_min_size(egui::pos2(110.0, 700.0), pill().size());
            let _ = g.prepare(&ui, moved, true, Color32::WHITE, false);
            let taken = g.last.as_ref().expect("the grab was recorded");
            assert_eq!(taken.pill, pill(), "the read is recorded where it was taken");
            // No input and the last read just landed, but the pill has moved on
            // since the capture: the new position still reads.
            assert!(g.reads_again(&ui, moved, 1.0, Color32::WHITE, false));
        });
        out.textures_delta.clear();
    }

    /// Turning the frost off drops the texture it frosted into, so turning it back
    /// on stands on the fill until a fresh capture lands, never on the art from
    /// before it went off.
    #[test]
    fn turning_the_frost_off_drops_its_texture() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("island"), egui::UiBuilder::new().max_rect(rect));

            let mut g = Glass::new(true);
            *g.slot.lock().unwrap() = Some(grab());
            let _ = g.prepare(&ui, pill(), true, Color32::WHITE, false);
            assert!(g.tex.is_some(), "a first read frosted into the texture");
            let _ = g.prepare(&ui, pill(), false, Color32::WHITE, false);
            assert!(g.tex.is_none(), "the off frame dropped the texture");
        });
        out.textures_delta.clear();
    }
}
