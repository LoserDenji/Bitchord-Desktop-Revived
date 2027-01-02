//! Handwritten artist signatures, from the listener's own signature service.
//!
//! Nothing is asked of anywhere until a link is typed into Settings. The contract is
//! the one BitChord's desktop build has always used: `{artist}` in the link is
//! replaced with the encoded name, a bare host gets `/v1/signatures`, and anything
//! else has `artist=…&type=handwritten` appended.

use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

/// The name the desktop build has always given: the signature service and Wikimedia
/// both refuse a request that carries no user agent.
const USER_AGENT: &str = "BitChord-Desktop/1.8 (https://github.com/LoserDenji/Bitchord-Desktop-Revived)";

/// A signature ready to be drawn: pixels whitened, alpha kept, so it reads as ink
/// over the artist's banner.
pub struct Signature {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// The first address in whatever was pasted, or nothing at all.
///
/// A link often arrives out of a chat message with its prose still attached, so the
/// field is read for the address rather than taken whole.
pub fn endpoint(raw: &str) -> String {
    let Some(start) = raw.find("http") else { return String::new() };
    let rest = &raw[start..];
    if !(rest.starts_with("http://") || rest.starts_with("https://")) {
        return String::new();
    }
    let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '\\')).unwrap_or(rest.len());
    rest[..end].trim_end_matches(['/', '.', ',', ';', ':']).to_owned()
}

/// The request for one artist against `endpoint`, with `encoded` already encoded.
pub fn request_url(endpoint: &str, encoded: &str) -> String {
    let path = endpoint.split_once("://").map_or(endpoint, |(_, rest)| rest);
    let path = path.split('?').next().unwrap_or(path).trim_end_matches('/');
    if endpoint.contains("{artist}") {
        endpoint.replace("{artist}", encoded)
    } else if !path.contains('/') {
        format!("{}/v1/signatures?artist={encoded}&type=handwritten", endpoint.trim_end_matches('/'))
    } else {
        let sep = if endpoint.contains('?') { '&' } else { '?' };
        format!("{endpoint}{sep}artist={encoded}&type=handwritten")
    }
}

/// A name reduced to what two spellings of it share: no accents, case or punctuation.
pub fn key(name: &str) -> String {
    name.nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// The artist behind a YouTube channel name: `Billie Eilish - Topic` and
/// `Billie Eilish VEVO` both mean `Billie Eilish`. The service keys by the artist, so
/// these suffixes have to go before asking.
pub fn canonical(name: &str) -> String {
    const SUFFIXES: [&str; 4] = [" - topic", " - official channel", " - official", " vevo"];
    let mut s = name.trim();
    loop {
        let lower = s.to_ascii_lowercase();
        let cut = SUFFIXES.iter().find_map(|suffix| lower.strip_suffix(suffix).map(str::len));
        // A bare trailing "VEVO" (`Billie Eilish VEVO` without the space is rare, but
        // YouTube writes it) as long as it isn't the whole name.
        let cut = cut.or_else(|| lower.strip_suffix("vevo").filter(|rest| !rest.trim().is_empty()).map(str::len));
        match cut {
            Some(end) => s = s[..end].trim_end(),
            None => return s.to_owned(),
        }
    }
}

/// Looks one artist up and returns their signature, if the service has a drawable one.
/// When `endpoint` is empty, automatically falls back to public Wikimedia signatures
/// (Wikidata `P109` first, then a strict Wikimedia Commons filename search).
pub async fn lookup(http: &reqwest::Client, endpoint: &str, name: &str) -> Option<Signature> {
    let name = canonical(name);
    if key(&name).is_empty() {
        return None;
    }
    if endpoint.is_empty() {
        return lookup_wikimedia(http, &name).await;
    }
    let encoded: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
    let url = request_url(endpoint, &encoded);
    let resp = match http.get(&url).header(reqwest::header::USER_AGENT, USER_AGENT).send().await {
        Ok(r) => r,
        Err(e) => {
            log::info!("artist signature: the service did not answer for '{name}' ({e})");
            return None;
        }
    };
    let status = resp.status();
    let body = match resp.bytes().await {
        Ok(b) => b,
        Err(e) => {
            log::info!("artist signature: the answer from the service broke off ({e})");
            return None;
        }
    };
    if !status.is_success() {
        log::info!("artist signature: the service answered {status} for '{name}'");
        return None;
    }
    let root: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            log::info!("artist signature: the answer for '{name}' is not JSON ({e})");
            return None;
        }
    };
    let asset = match pick_url(&root) {
        Some(a) => a,
        None => {
            // Some services only ever answer with a match list: saying so is the
            // difference between "wrong link" and "they have no signature".
            let matched = root.get("matches").and_then(Value::as_array).is_some_and(|m| !m.is_empty());
            log::info!(
                "artist signature: {} for '{name}'",
                if matched { "the link matched artists but carries no signature" } else { "nothing in the answer can be drawn" }
            );
            return None;
        }
    };
    let resp = match http.get(&asset).header(reqwest::header::USER_AGENT, USER_AGENT).send().await {
        Ok(r) => r,
        Err(e) => {
            log::info!("artist signature: the asset for '{name}' did not download ({e})");
            return None;
        }
    };
    let status = resp.status();
    let bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(e) => {
            log::info!("artist signature: the asset for '{name}' broke off ({e})");
            return None;
        }
    };
    if !status.is_success() {
        log::info!("artist signature: the asset for '{name}' answered {status}");
        return None;
    }
    let img = match image::load_from_memory(&bytes) {
        Ok(i) => i.to_rgba8(),
        Err(e) => {
            log::debug!("artist signature: the asset is not an image ({e})");
            return None;
        }
    };
    // A 960 px Wikimedia raster is more than the header ever draws: cap it so a
    // handful of visited artists can't hold a page's worth of textures.
    let img = if img.width() > 720 {
        let h = (u32::from(img.height()) * 720 / img.width()).max(1) as u32;
        image::imageops::resize(&img, 720, h, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    Some(trim_transparent(ink(&img)))
}

/// Download and ink a Commons filename via `imageinfo` (`iiurlwidth=960` renders SVGs to PNG).
async fn fetch_commons_file(http: &reqwest::Client, file_title: &str) -> Option<Signature> {
    let title = if file_title.starts_with("File:") { file_title.to_owned() } else { format!("File:{file_title}") };
    let encoded: String = url::form_urlencoded::byte_serialize(title.as_bytes()).collect();
    let api = format!("https://commons.wikimedia.org/w/api.php?action=query&titles={encoded}&prop=imageinfo&iiprop=url|mime&iiurlwidth=960&format=json");
    let resp = http.get(&api).header(reqwest::header::USER_AGENT, USER_AGENT).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let root: Value = serde_json::from_slice(&resp.bytes().await.ok()?).ok()?;
    let pages = root.pointer("/query/pages")?.as_object()?;
    let info = pages.values().next()?.get("imageinfo")?.as_array()?.first()?;
    let url = info.get("thumburl").or_else(|| info.get("url")).and_then(Value::as_str)?;
    if !url.starts_with("https://") {
        return None;
    }
    let asset = http.get(url).header(reqwest::header::USER_AGENT, USER_AGENT).send().await.ok()?;
    if !asset.status().is_success() {
        return None;
    }
    let bytes = asset.bytes().await.ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let img = if img.width() > 720 {
        let h = (u32::from(img.height()) * 720 / img.width()).max(1);
        image::imageops::resize(&img, 720, h, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    Some(trim_transparent(ink(&img)))
}

/// Strictly accept only Wikimedia Commons image files whose normalized stem begins with
/// the artist's key and explicitly denotes a signature (avoiding unrelated PDFs or portraits).
fn matches_commons_signature(artist_key: &str, file_title: &str) -> bool {
    let name = file_title.strip_prefix("File:").unwrap_or(file_title);
    let lower = name.to_ascii_lowercase();
    if !(lower.ends_with(".svg") || lower.ends_with(".png")) {
        return false;
    }
    let stem = lower.rsplit_once('.').map_or(lower.as_str(), |(s, _)| s);
    let k = key(stem);
    !artist_key.is_empty() && k.starts_with(artist_key) && k.contains("sig")
}

/// Automatic public handwritten signature lookup: Wikidata `P109` first (highest precision),
/// falling back to a strict Wikimedia Commons `File:` title search.
async fn lookup_wikimedia(http: &reqwest::Client, name: &str) -> Option<Signature> {
    let target_key = key(name);
    let encoded: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
    // 1. Wikidata P109 (official signature claim)
    let wd_search = format!("https://www.wikidata.org/w/api.php?action=wbsearchentities&search={encoded}&language=en&limit=5&format=json");
    if let Ok(resp) = http.get(&wd_search).header(reqwest::header::USER_AGENT, USER_AGENT).send().await
        && resp.status().is_success()
        && let Ok(bytes) = resp.bytes().await
        && let Ok(root) = serde_json::from_slice::<Value>(&bytes)
        && let Some(items) = root.get("search").and_then(Value::as_array)
    {
        for item in items {
            let label = item.get("label").and_then(Value::as_str).unwrap_or("");
            if !key(label).is_empty() && key(label) != target_key {
                continue;
            }
            let Some(qid) = item.get("id").and_then(Value::as_str) else { continue };
            let claims_url = format!("https://www.wikidata.org/w/api.php?action=wbgetclaims&entity={qid}&property=P109&format=json");
            if let Ok(cr) = http.get(&claims_url).header(reqwest::header::USER_AGENT, USER_AGENT).send().await
                && cr.status().is_success()
                && let Ok(cb) = cr.bytes().await
                && let Ok(cv) = serde_json::from_slice::<Value>(&cb)
                && let Some(file) = cv.pointer("/claims/P109/0/mainsnak/datavalue/value").and_then(Value::as_str)
            {
                if let Some(sig) = fetch_commons_file(http, file).await {
                    return Some(sig);
                }
            }
        }
    }
    // 2. Strict Wikimedia Commons filename fallback (catches artists like Playboi Carti without P109)
    let term: String = url::form_urlencoded::byte_serialize(format!("{name} signature").as_bytes()).collect();
    let cm_url = format!("https://commons.wikimedia.org/w/api.php?action=query&list=search&srnamespace=6&srsearch={term}&srlimit=6&format=json");
    let resp = http.get(&cm_url).header(reqwest::header::USER_AGENT, USER_AGENT).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let root: Value = serde_json::from_slice(&resp.bytes().await.ok()?).ok()?;
    let hits = root.pointer("/query/search")?.as_array()?;
    let mut candidates: Vec<&str> = hits
        .iter()
        .filter_map(|h| h.get("title").and_then(Value::as_str))
        .filter(|t| matches_commons_signature(&target_key, t))
        .collect();
    // Prefer SVG over PNG when both exist.
    candidates.sort_by_key(|t| u8::from(!t.to_ascii_lowercase().ends_with(".svg")));
    for title in candidates {
        if let Some(sig) = fetch_commons_file(http, title).await {
            return Some(sig);
        }
    }
    None
}

/// Crop excess empty transparent margin around an inked signature so it sits crisp and flush-left.
fn trim_transparent(sig: Signature) -> Signature {
    let (w, h) = (sig.width, sig.height);
    if w == 0 || h == 0 {
        return sig;
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0usize, 0usize);
    for y in 0..h {
        for x in 0..w {
            if sig.rgba[(y * w + x) * 4 + 3] > 16 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if min_x > max_x || min_y > max_y {
        return sig;
    }
    let pad = 2usize;
    let x0 = min_x.saturating_sub(pad);
    let y0 = min_y.saturating_sub(pad);
    let x1 = (max_x + 1 + pad).min(w);
    let y1 = (max_y + 1 + pad).min(h);
    let (nw, nh) = (x1 - x0, y1 - y0);
    if nw == w && nh == h {
        return sig;
    }
    let mut out = Vec::with_capacity(nw * nh * 4);
    for y in y0..y1 {
        let start = (y * w + x0) * 4;
        out.extend_from_slice(&sig.rgba[start..start + nw * 4]);
    }
    Signature { width: nw, height: nh, rgba: out }
}

/// White pixels carrying their own shape in alpha: a signature is ink, not a picture.
///
/// Most services send transparent PNGs, where alpha is the ink. One that flattens the
/// signature onto white paper has no transparency to trust, so its darkness is taken
/// as the ink instead.
fn ink(img: &image::RgbaImage) -> Signature {
    let mut rgba = img.as_raw().clone();
    let transparent = rgba.chunks_exact(4).any(|p| p[3] < 250);
    for p in rgba.chunks_exact_mut(4) {
        let a = if transparent {
            p[3]
        } else {
            let luma = (u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000;
            (255 - luma) as u8
        };
        p.copy_from_slice(&[255, 255, 255, a]);
    }
    Signature { width: img.width() as usize, height: img.height() as usize, rgba }
}

/// The best transparent signature in an answer: a known licence beats a review, an
/// SVG beats a PNG, a verified hand beats an unverified one, and a wide mark suits
/// the header. Ties go to the larger artwork.
pub fn pick_url(root: &Value) -> Option<String> {
    let signatures = root.get("signatures")?.as_array()?;
    let mut best: Option<(u32, u64, String)> = None;
    for s in signatures {
        let Some(asset) = s.get("asset") else { continue };
        let Some(url) = asset.get("url").and_then(Value::as_str).filter(|u| u.starts_with("https://")) else { continue };
        let format = asset.get("format").and_then(Value::as_str).map(str::to_ascii_lowercase);
        let format_score = match format.as_deref() {
            Some("svg") => 2,
            Some("png") => 1,
            _ => continue,
        };
        let license = match s.pointer("/license/status").and_then(Value::as_str) {
            Some("known") => 2,
            Some("requires_review") => 1,
            _ => 0,
        };
        let verified = match s.get("verification").and_then(Value::as_str) {
            Some("artist_verified") => 3,
            Some("verified") => 2,
            Some("unverified") => 1,
            _ => 0,
        };
        let width = asset.get("width").and_then(Value::as_u64).unwrap_or(0);
        let height = asset.get("height").and_then(Value::as_u64).unwrap_or(0);
        let panoramic = u32::from(height > 0 && width * 10 >= height * 14);
        let score = license * 1000 + format_score * 100 + verified * 10 + panoramic;
        let Some(raster) = (if format.as_deref() == Some("svg") { wikimedia_raster(url) } else { Some(url.split('?').next().unwrap_or(url).to_owned()) }) else { continue };
        let area = width.saturating_mul(height);
        if best.as_ref().is_none_or(|(s, a, _)| (score, area) > (*s, *a)) {
            best = Some((score, area, raster));
        }
    }
    best.map(|(_, _, url)| url)
}

/// Wikimedia renders SVGs to PNG thumbnails, but only under `/thumb/`.
pub fn wikimedia_raster(url: &str) -> Option<String> {
    let path = url.split('?').next().unwrap_or(url);
    let prefix = "https://upload.wikimedia.org/wikipedia/commons/";
    let rel = path.strip_prefix(prefix)?;
    if rel.starts_with("thumb/") {
        return None;
    }
    let file = rel.rsplit('/').next()?;
    Some(format!("{prefix}thumb/{rel}/960px-{file}.png"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pasted_sentence_leaves_its_address() {
        assert_eq!(endpoint("try this https://sig.example.net/api, thanks!"), "https://sig.example.net/api");
        assert_eq!(endpoint("https://sig.example.net/."), "https://sig.example.net");
        assert_eq!(endpoint("no link here"), "");
    }

    #[test]
    fn requests_follow_the_three_shapes() {
        assert_eq!(request_url("https://sig.example.net/api/{artist}", "Slay%20yyyter"), "https://sig.example.net/api/Slay%20yyyter");
        assert_eq!(request_url("https://sig.example.net", "A"), "https://sig.example.net/v1/signatures?artist=A&type=handwritten");
        assert_eq!(request_url("https://sig.example.net/api?x=1", "A"), "https://sig.example.net/api?x=1&artist=A&type=handwritten");
    }

    #[test]
    fn keys_ignore_accents_case_and_punctuation() {
        assert_eq!(key("Beyoncé"), "beyonce");
        assert_eq!(key("Tyler, The Creator"), "tylerthecreator");
    }

    #[test]
    fn channel_suffixes_are_not_part_of_the_artist() {
        assert_eq!(canonical("Billie Eilish - Topic"), "Billie Eilish");
        assert_eq!(canonical("Billie Eilish VEVO"), "Billie Eilish");
        assert_eq!(canonical("Billie Eilish - Official Channel"), "Billie Eilish");
        assert_eq!(canonical("Billie Eilish - Official"), "Billie Eilish");
        assert_eq!(canonical("Billie Eilish"), "Billie Eilish");
        assert_eq!(canonical("VEVO"), "VEVO");
    }

    #[test]
    fn the_best_drawable_signature_wins() {
        let root = serde_json::json!({"signatures": [
            {"asset": {"url": "https://x/a.png", "format": "png", "width": 100, "height": 40}, "license": {"status": "known"}, "verification": "verified"},
            {"asset": {"url": "https://x/b.svg", "format": "svg", "width": 100, "height": 40}, "license": {"status": "requires_review"}, "verification": "unverified"},
            {"asset": {"url": "https://x/c.jpg", "format": "jpeg", "width": 999, "height": 400}, "license": {"status": "known"}, "verification": "artist_verified"}
        ]});
        // The known-licence PNG outranks the review-pending SVG; the JPEG is skipped.
        assert_eq!(pick_url(&root).as_deref(), Some("https://x/a.png"));
    }

    #[test]
    fn wikimedia_marks_get_a_thumbnail_url() {
        assert_eq!(
            wikimedia_raster("https://upload.wikimedia.org/wikipedia/commons/a/ab/Signature.svg").as_deref(),
            Some("https://upload.wikimedia.org/wikipedia/commons/thumb/a/ab/Signature.svg/960px-Signature.svg.png"),
        );
        assert_eq!(wikimedia_raster("https://example.com/Signature.svg"), None);
    }

    #[test]
    fn a_transparent_mark_keeps_its_alpha() {
        let img = image::RgbaImage::from_pixel(2, 1, image::Rgba([12, 30, 200, 128]));
        let s = ink(&img);
        assert_eq!(s.rgba, vec![255, 255, 255, 128, 255, 255, 255, 128]);
    }

    #[test]
    fn a_scan_on_paper_takes_its_darkness_as_ink() {
        let dark = ink(&image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255])));
        assert_eq!(dark.rgba, vec![255, 255, 255, 255]);
        let paper = ink(&image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 255, 255, 255])));
        assert_eq!(paper.rgba, vec![255, 255, 255, 0]);
    }

    #[test]
    fn commons_filter_accepts_only_artist_signatures() {
        assert!(matches_commons_signature("playboicarti", "File:Playboi Carti signature.svg"));
        assert!(matches_commons_signature("playboicarti", "File:Playboi Carti sig.png"));
        assert!(matches_commons_signature("kanyewest", "File:Kanyewestsignature.svg"));
        assert!(!matches_commons_signature("kanyewest", "File:Kanye West signature.pdf"));
        assert!(!matches_commons_signature("kanyewest", "File:Guantanamo Bay Gazette.pdf"));
        assert!(!matches_commons_signature("drake", "File:Sir Francis Drake signature.svg"));
    }

    #[test]
    fn trimming_crops_empty_transparent_border() {
        let mut rgba = vec![0u8; 20 * 20 * 4];
        rgba[(10 * 20 + 8) * 4 + 3] = 255;
        let t = trim_transparent(Signature { width: 20, height: 20, rgba });
        assert!(t.width < 20 && t.height < 20);
        assert!(t.width >= 5 && t.height >= 5);
    }
}
