//! Direct InnerTube `/player` call using the visionOS client.
//!
//! As of Oct 2026 this client returns plain (unciphered) stream URLs that need neither
//! signature deobfuscation nor a PO token, and googlevideo serves every byte range for
//! them; the web clients' streams need a PO token or get cut off after 1 MiB, so this
//! is the path for everyone except signed-in Premium accounts (see `webmusic.rs`).
//! Mirrors yt-dlp's `visionos` client definition; update together if YouTube changes it.

use serde_json::{Value, json};

pub const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";

pub struct Stream {
    pub url: String,
    pub size: u64,
    pub duration_ms: u64,
    /// dB above YouTube's -14 LUFS loudness target (positive = louder).
    pub loudness_db: Option<f32>,
    /// Opus in WebM; otherwise AAC in MP4.
    pub opus: bool,
}

/// A format's loudness relative to YouTube's target, falling back to the track-level
/// figure in `playerConfig.audioConfig`.
pub fn loudness(resp: &Value, format: &Value) -> Option<f32> {
    format["loudnessDb"].as_f64().map(|v| v as f32).or_else(|| {
        let a = &resp["playerConfig"]["audioConfig"];
        let track = a["trackAbsoluteLoudnessLkfs"].as_f64().or_else(|| a["perceptualLoudnessDb"].as_f64())?;
        Some((track - a["loudnessTargetLkfs"].as_f64().unwrap_or(-14.0)) as f32)
    })
}

/// The Android VR client's queue for an album's playlist (`OLAK5uy_…`). Unlike the web
/// clients, which list a track's music video when it has one, it lists the album's songs.
/// Needs no sign-in or PO token. Mirrors Morphe's "Play albums songs" patch
/// (github.com/MorpheApp/morphe-patches, `PlaylistRequest.java`); update together.
pub async fn album_queue(http: &reqwest::Client, playlist_id: &str) -> anyhow::Result<Value> {
    const VERSION: &str = "1.73.21";
    let body = json!({
        "context": {"client": {
            "clientName": "ANDROID_VR",
            "clientVersion": VERSION,
            "deviceMake": "Pico",
            "deviceModel": "A8110",
            "osName": "Android",
            "osVersion": "10",
            "androidSdkVersion": 29,
            // English, so the playlist's title says "Album - …".
            "hl": "en",
            "gl": "US",
        }},
        "playlistId": playlist_id,
        "contentCheckOk": true,
        "racyCheckOk": true,
    });
    Ok(http
        .post("https://youtubei.googleapis.com/youtubei/v1/next?prettyPrint=false")
        .header("User-Agent", format!("com.google.android.apps.youtube.vr.pico/{VERSION} (Linux; U; Android 10; A8110 Build/QKQ1) gzip"))
        .header("X-YouTube-Client-Name", "28")
        .header("X-YouTube-Client-Version", VERSION)
        .timeout(std::time::Duration::from_secs(8))
        .json(&body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

/// A song's Lyrics tab (`MPADb…`) as the Android app gets it: each line with its time, which
/// the web player's page leaves out. A music video's lines mostly come without theirs.
/// Needs no sign-in. `Null`: YouTube no longer answers this version of the app (400, as
/// 5.28 gets). That's an answer too, so the song's other lyrics are still kept on disk.
pub async fn timed_lyrics(http: &reqwest::Client, browse_id: &str) -> anyhow::Result<Value> {
    const VERSION: &str = "9.50.51";
    // Only the lines: the whole answer is over 600 KB, nearly all of it the tab's layout.
    const LINES: &str = "contents/elementRenderer/newElement/type/componentType/model/timedLyricsModel/lyricsData/timedLyricsData(lyricLine,cueRange)";
    let body = json!({
        // English, as the web player's own Lyrics tab is.
        "context": {"client": {"clientName": "ANDROID_MUSIC", "clientVersion": VERSION, "hl": "en", "gl": "US"}},
        "browseId": browse_id,
    });
    let answer = http
        .post("https://music.youtube.com/youtubei/v1/browse")
        .query(&[("prettyPrint", "false"), ("fields", LINES)])
        .header("User-Agent", format!("com.google.android.apps.youtube.music/{VERSION} (Linux; U; Android 14) gzip"))
        .header("X-YouTube-Client-Name", "21")
        .header("X-YouTube-Client-Version", VERSION)
        .timeout(std::time::Duration::from_secs(8))
        .json(&body)
        .send()
        .await?;
    if answer.status() == reqwest::StatusCode::BAD_REQUEST {
        return Ok(Value::Null);
    }
    Ok(answer.error_for_status()?.json().await?)
}

/// `opus`: Opus (itag 251, about 130-160 kbps) when the song has it, else AAC.
pub async fn audio_stream(http: &reqwest::Client, video_id: &str, visitor_data: &str, opus: bool) -> anyhow::Result<Stream> {
    let resp = player(http, video_id, visitor_data).await?;
    // Opus in WebM (251) when asked for; AAC-LC in MP4 (140), HE-AAC (139) as fallbacks.
    let formats = resp["streamingData"]["adaptiveFormats"].as_array().map(Vec::as_slice).unwrap_or_default();
    let itags: &[u64] = if opus { &[251, 140, 139] } else { &[140, 139] };
    itags
        .iter()
        .find_map(|itag| {
            let f = formats.iter().find(|f| f["itag"] == *itag)?;
            log::info!("visionOS: {video_id} itag {itag} ({} kbps)", f["averageBitrate"].as_u64().or(f["bitrate"].as_u64()).unwrap_or(0) / 1000);
            Some(Stream {
                url: f["url"].as_str()?.to_owned(),
                size: f["contentLength"].as_str()?.parse().ok()?,
                duration_ms: f["approxDurationMs"].as_str().and_then(|d| d.parse().ok()).unwrap_or(0),
                loudness_db: loudness(&resp, f),
                opus: *itag == 251,
            })
        })
        .ok_or_else(|| anyhow::anyhow!("no audio stream in visionOS player response"))
}

/// The AAC stream as HLS segments: what plays where YouTube cuts the visionOS player's
/// progressive URLs off at 1 MiB without a PO token (see `hls.rs`).
pub struct HlsStream {
    /// Each segment's start (s) and URL.
    pub segments: Vec<(f64, String)>,
    pub duration_ms: u64,
    pub loudness_db: Option<f32>,
}

/// HLS audio: itag 234, the AAC-LC of itag 140. (233, HE-AAC, needs SBR, which
/// Symphonia's decoder doesn't do.)
pub async fn hls_audio(http: &reqwest::Client, video_id: &str, visitor_data: &str) -> anyhow::Result<HlsStream> {
    let resp = player(http, video_id, visitor_data).await?;
    let master_url = resp["streamingData"]["hlsManifestUrl"].as_str().ok_or_else(|| anyhow::anyhow!("no HLS manifest in visionOS player response"))?;
    let get = |url: String| async move {
        let r = http.get(url).header("User-Agent", UA).timeout(std::time::Duration::from_secs(8)).send().await?.error_for_status()?;
        anyhow::Ok(r.text().await?)
    };
    let master = get(master_url.to_owned()).await?;
    let media_url = hls_audio_playlist(&master, "234").ok_or_else(|| anyhow::anyhow!("no AAC audio (234) in the HLS manifest"))?;
    let (segments, listed) = hls_segments(&get(media_url).await?);
    anyhow::ensure!(!segments.is_empty(), "empty HLS audio playlist");
    let formats = resp["streamingData"]["adaptiveFormats"].as_array().map(Vec::as_slice).unwrap_or_default();
    let aac = formats.iter().find(|f| f["itag"] == 140);
    let duration_ms = aac.and_then(|f| f["approxDurationMs"].as_str()?.parse().ok()).unwrap_or((listed * 1000.0) as u64);
    log::info!("visionOS: {video_id} HLS itag 234 ({} segments)", segments.len());
    Ok(HlsStream { segments, duration_ms, loudness_db: loudness(&resp, aac.unwrap_or(&Value::Null)) })
}

/// The URI of an HLS master playlist's audio rendition in `group`.
fn hls_audio_playlist(master: &str, group: &str) -> Option<String> {
    let group = format!("GROUP-ID=\"{group}\"");
    master.lines().filter(|l| l.starts_with("#EXT-X-MEDIA:") && l.contains("TYPE=AUDIO") && l.contains(&group)).find_map(|l| {
        let uri = &l[l.find("URI=\"")? + 5..];
        Some(uri[..uri.find('"')?].to_owned())
    })
}

/// A media playlist's segments, each one's start (s, the `#EXTINF` durations before it)
/// and URL, and their length in all.
fn hls_segments(media: &str) -> (Vec<(f64, String)>, f64) {
    let (mut out, mut at, mut dur) = (Vec::new(), 0.0, 0.0);
    for line in media.lines().map(str::trim) {
        if let Some(d) = line.strip_prefix("#EXTINF:") {
            dur = d.split(',').next().and_then(|d| d.trim().parse().ok()).unwrap_or(0.0);
        } else if !line.is_empty() && !line.starts_with('#') {
            out.push((at, line.to_owned()));
            at += dur;
            dur = 0.0;
        }
    }
    (out, at)
}

/// A video's H.264 in fragmented MP4, the only video this app decodes.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoStream {
    pub url: String,
    pub itag: u32,
    /// Bytes in the whole file, when the player says.
    pub size: Option<u64>,
    pub width: u32,
    pub height: u32,
    /// Last byte of the header.
    pub init_end: u64,
    /// First and last byte of the fragment index.
    pub index: (u64, u64),
    /// The one its URL was made for.
    pub user_agent: String,
    /// The player's HLS master playlist, where the file's URL is refused partway (see
    /// [`hls_video`]); `None` for a stream from elsewhere.
    pub hls: Option<String>,
}

/// The player plays the video, but has no H.264 of it.
#[derive(Debug)]
pub struct NoH264;

impl std::fmt::Display for NoH264 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no H.264 video in visionOS player response")
    }
}

impl std::error::Error for NoH264 {}

/// The best of `formats` at most `max_height` tall. Of two as tall, the lower frame rate:
/// a 60 fps video takes twice the decoding, which 720p already can't keep up with.
fn pick_video(formats: &[Value], max_height: u64) -> Option<VideoStream> {
    let range = |v: &Value| Some((v["start"].as_str()?.parse().ok()?, v["end"].as_str()?.parse().ok()?));
    formats
        .iter()
        .filter(|f| f["mimeType"].as_str().is_some_and(|m| m.starts_with("video/mp4") && m.contains("avc1")))
        .filter(|f| f["height"].as_u64().is_some_and(|h| h <= max_height))
        .max_by_key(|f| (f["height"].as_u64(), std::cmp::Reverse(f["fps"].as_u64())))
        .and_then(|f| {
            let (_, init_end) = range(&f["initRange"])?;
            Some(VideoStream { url: f["url"].as_str()?.to_owned(), itag: f["itag"].as_u64()? as u32, size: f["contentLength"].as_str().and_then(|n| n.parse().ok()), width: f["width"].as_u64()? as u32, height: f["height"].as_u64()? as u32, init_end, index: range(&f["indexRange"])?, user_agent: UA.to_owned(), hls: None })
        })
}

pub async fn video_stream(http: &reqwest::Client, video_id: &str, visitor_data: &str, max_height: u64) -> anyhow::Result<VideoStream> {
    // Its errors go to the log, which no URL of a video's does.
    let resp = player(http, video_id, visitor_data).await.map_err(|e| match e.downcast::<reqwest::Error>() {
        Ok(e) => e.without_url().into(),
        Err(e) => e,
    })?;
    let formats = resp["streamingData"]["adaptiveFormats"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut stream = pick_video(formats, max_height).ok_or(NoH264)?;
    stream.hls = resp["streamingData"]["hlsManifestUrl"].as_str().map(str::to_owned);
    Ok(stream)
}

/// The video's H.264 as HLS segments, each one's start (s) and URL: what plays where
/// YouTube refuses the file's URL past its first minute or so. The variant as tall as the
/// file (`height`), whose segments are the file's fragments, or else the tallest under it.
pub async fn hls_video(http: &reqwest::Client, master_url: &str, user_agent: &str, height: u32) -> anyhow::Result<(Vec<(f64, String)>, u32)> {
    let get = |url: String| async move {
        let r = http.get(url).header("User-Agent", user_agent).timeout(std::time::Duration::from_secs(8)).send().await.and_then(reqwest::Response::error_for_status).map_err(reqwest::Error::without_url)?;
        let base = r.url().clone();
        anyhow::Ok((base, r.text().await.map_err(reqwest::Error::without_url)?))
    };
    let (base, master) = get(master_url.to_owned()).await?;
    let (uri, tall) = hls_video_variant(&master, height).ok_or_else(|| anyhow::anyhow!("no H.264 video in the HLS manifest"))?;
    let (base, media) = get(base.join(&uri)?.into()).await?;
    let playlist = crate::hls::media_playlist(&base, &media)?;
    log::info!("video: HLS {tall}p, {} segments", playlist.segments.len());
    Ok((playlist.segments, tall))
}

/// The URI of the H.264 variant in an HLS master playlist that's `height` tall, or else the
/// tallest under it; of two as tall, the lower frame rate (as [`pick_video`]). With its height.
fn hls_video_variant(master: &str, height: u32) -> Option<(String, u32)> {
    let attr = |l: &str, name: &str| {
        let v = &l[l.find(&format!("{name}="))? + name.len() + 1..];
        Some(v.split(',').next()?.trim_matches('"').to_owned())
    };
    let mut lines = master.lines().map(str::trim);
    let mut best: Option<(u32, std::cmp::Reverse<u32>, String)> = None;
    while let Some(l) = lines.next() {
        let Some(inf) = l.strip_prefix("#EXT-X-STREAM-INF:") else { continue };
        let Some(uri) = lines.next().filter(|u| !u.is_empty() && !u.starts_with('#')) else { continue };
        // CODECS lists the audio after a comma inside its quotes.
        let codecs = inf.find("CODECS=\"").map(|at| &inf[at + 8..]).and_then(|c| c.split('"').next()).unwrap_or_default();
        if !codecs.split(',').any(|c| c.starts_with("avc1")) {
            continue;
        }
        let Some(h) = attr(inf, "RESOLUTION").and_then(|r| r.split_once('x')?.1.parse::<u32>().ok()).filter(|&h| h <= height) else { continue };
        let fps = attr(inf, "FRAME-RATE").and_then(|f| f.parse::<f64>().ok()).map_or(0, |f| f.round() as u32);
        // The file's own height first, then the tallest; of the same, the lower frame rate.
        let key = (if h == height { u32::MAX } else { h }, std::cmp::Reverse(fps));
        if best.as_ref().is_none_or(|(bh, bf, _)| key > (*bh, *bf)) {
            best = Some((key.0, key.1, uri.to_owned()));
        }
    }
    best.map(|(h, _, uri)| (uri, if h == u32::MAX { height } else { h }))
}

async fn player(http: &reqwest::Client, video_id: &str, visitor_data: &str) -> anyhow::Result<Value> {
    let body = json!({
        "context": {"client": {
            "clientName": "VISIONOS",
            "clientVersion": "1.02",
            "deviceMake": "Apple",
            "deviceModel": "RealityDevice17,1",
            "userAgent": UA,
            "osName": "visionOS",
            "osVersion": "26.5.23O471",
            "hl": "en",
            "gl": "US",
            "visitorData": visitor_data,
        }},
        "videoId": video_id,
        "contentCheckOk": true,
        "racyCheckOk": true,
    });
    let resp: Value = http
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .header("User-Agent", UA)
        .header("X-YouTube-Client-Name", "101")
        .header("X-YouTube-Client-Version", "1.02")
        .header("X-Goog-Visitor-Id", visitor_data)
        .header("Origin", "https://www.youtube.com")
        .timeout(std::time::Duration::from_secs(8))
        .json(&body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let status = &resp["playabilityStatus"];
    if status["status"] != "OK" {
        return Err(Refused {
            status: status["status"].as_str().unwrap_or("UNPLAYABLE").to_owned(),
            reason: status["reason"].as_str().unwrap_or("no reason given").to_owned(),
        }
        .into());
    }
    Ok(resp)
}

/// The player's `playabilityStatus` when it won't play the video: `status` is
/// LOGIN_REQUIRED, UNPLAYABLE, ERROR and so on, `reason` the words it gives.
#[derive(Debug)]
pub struct Refused {
    pub status: String,
    pub reason: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.status, self.reason)
    }
}

impl std::error::Error for Refused {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_is_the_tallest_h264_within_the_limit() {
        let format = |itag: u64, mime: &str, height: u64| json!({"itag": itag, "mimeType": mime, "height": height, "width": height * 16 / 9, "url": format!("u{itag}"), "contentLength": "90000", "initRange": {"start": "0", "end": "740"}, "indexRange": {"start": "741", "end": "2000"}});
        let formats = [format(137, "video/mp4; codecs=\"avc1.640028\"", 1080), format(136, "video/mp4; codecs=\"avc1.4D401F\"", 720), format(135, "video/mp4; codecs=\"avc1.4D401E\"", 480), format(247, "video/webm; codecs=\"vp9\"", 720), format(398, "video/mp4; codecs=\"av01.0.05M.08\"", 720)];
        let v = pick_video(&formats, 720).unwrap();
        assert_eq!((v.url.as_str(), v.height, v.init_end, v.index), ("u136", 720, 740, (741, 2000)));
        assert_eq!((v.itag, v.size), (136, Some(90000)));
        assert_eq!(pick_video(&formats, 480).unwrap().url, "u135");
        assert_eq!(pick_video(&formats, 100), None);
        assert_eq!(pick_video(&formats[3..], 1080), None);
        // The 30 fps one of the same height, whichever comes first.
        let at = |itag: u64, fps: u64| {
            let mut f = format(itag, "video/mp4; codecs=\"avc1.4D401F\"", 720);
            f["fps"] = json!(fps);
            f
        };
        assert_eq!(pick_video(&[at(298, 60), at(136, 30)], 720).unwrap().url, "u136");
        assert_eq!(pick_video(&[at(136, 30), at(298, 60)], 720).unwrap().url, "u136");
    }

    #[test]
    fn hls_video_is_the_files_height_in_h264() {
        // Shaped as D8VEhcPeSlc's manifest has it: H.264 then VP9, one height twice.
        let master = "#EXTM3U\n\
            #EXT-X-STREAM-INF:BANDWIDTH=248387,CODECS=\"avc1.4D400D,mp4a.40.5\",RESOLUTION=426x182,FRAME-RATE=24,AUDIO=\"233\"\n\
            https://m/182a\n\
            #EXT-X-STREAM-INF:BANDWIDTH=332946,CODECS=\"avc1.4D400D,mp4a.40.2\",RESOLUTION=426x182,FRAME-RATE=24,AUDIO=\"234\"\n\
            https://m/182b\n\
            #EXT-X-STREAM-INF:BANDWIDTH=1058465,CODECS=\"avc1.4D401E,mp4a.40.2\",RESOLUTION=854x364,FRAME-RATE=24,AUDIO=\"234\"\n\
            https://m/364\n\
            #EXT-X-STREAM-INF:BANDWIDTH=1506662,CODECS=\"avc1.4D401F,mp4a.40.2\",RESOLUTION=1280x544,FRAME-RATE=60,AUDIO=\"234\"\n\
            https://m/544-60\n\
            #EXT-X-STREAM-INF:BANDWIDTH=1506662,CODECS=\"avc1.4D401F,mp4a.40.2\",RESOLUTION=1280x544,FRAME-RATE=24,AUDIO=\"234\"\n\
            https://m/544\n\
            #EXT-X-STREAM-INF:BANDWIDTH=1304800,CODECS=\"vp09.00.31.08,mp4a.40.2\",RESOLUTION=1280x720,FRAME-RATE=24,AUDIO=\"234\"\n\
            https://m/vp9\n";
        assert_eq!(hls_video_variant(master, 544), Some(("https://m/544".to_owned(), 544)));
        assert_eq!(hls_video_variant(master, 364), Some(("https://m/364".to_owned(), 364)));
        // No variant that tall: the tallest under it, never VP9's.
        assert_eq!(hls_video_variant(master, 720), Some(("https://m/544".to_owned(), 544)));
        assert_eq!(hls_video_variant(master, 200), Some(("https://m/182a".to_owned(), 182)));
        assert_eq!(hls_video_variant(master, 100), None);
    }
}
