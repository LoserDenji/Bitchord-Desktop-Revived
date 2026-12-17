//! Music providers, ported from Mochy-Music's source modules (modules/jiosaavn and
//! modules/monochrome): catalogs that can stand in for YouTube's stream.
//!
//! Like the hi-res addons, a provider that has the song plays its own copy — Monochrome
//! as lossless FLAC from its Conductor v2 api (or the track streamer or relay a fork
//! runs), JioSaavn as AAC up
//! to 320 kbps straight off its public API, no account for either. When neither has the
//! song, playback falls through to YouTube exactly as before. Matching is Mochy's own
//! TrackMatcher: the same recording, or nothing.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::Value;

use crate::hires::Info;
use crate::model::Track;
use crate::stream::Format;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
/// How long a search's answer is trusted before the same song asks again.
const MISS_MEMORY: Duration = Duration::from_secs(30 * 60);
/// How long a server that didn't answer is left alone before it's tried again.
const UNREACHABLE_RETRY: Duration = Duration::from_secs(10 * 60);
/// How many of a search's answers may be matched before the song counts as a miss.
const SEARCH_LIMIT: usize = 8;
/// A stream whose size stays unknown gets this placeholder; the download finds the real
/// end (the same trick the hi-res sources use).
const SIZE_PLACEHOLDER: u64 = 512 * 1024 * 1024;
/// Monochrome's own Conductor v2 api, which needs no setup: the settings' Test probes
/// it the same way a pasted link is probed.
pub const MONO_CONDUCTOR: &str = "https://conductor.monochrome.st";
/// The older track streamer, which custom servers people added still speak and a
/// stale saved line of the built-in one is filtered against.
pub const MONO_STREAMER: &str = "https://tracks.monochrome.st";
/// The relay only answers clients that say which version of its api they speak.
const RELAY_CLIENT: &str = "relay/2";

const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";
/// JioSaavn's CDN hands the file to any browser; the searches want browser headers too.
pub const JIOSAAVN_UA: &str = BROWSER_UA;
/// Monochrome asked to be told who's asking, under our own name and version, rather
/// than a borrowed browser's — the same change Mochy made to its module.
pub const MONOCHROME_UA: &str = concat!("bitchord/", env!("CARGO_PKG_VERSION"));

/// One playable answer from a provider.
pub struct Found {
    pub url: String,
    pub size: u64,
    pub duration_ms: u64,
    pub format: Format,
    pub info: Info,
    /// The header the file itself is fetched with (the CDN's, not the search's).
    pub user_agent: &'static str,
    pub selection: Selection,
}

/// The request that selected the file, independent of a later search or settings change.
#[derive(Clone)]
pub enum Selection {
    Mono { server: Server, catalog: Catalog },
    // The decrypted CDN path names the recording and the actual bitrate selected,
    // including when the original lookup fell back to a different bitrate.
    Saavn { url: String },
}

impl Selection {
    pub async fn refresh(&self, http: &reqwest::Client, mono: &Monochrome) -> anyhow::Result<(String, Format, u64)> {
        match self {
            Self::Mono { server, catalog } => {
                let found = mono.open_on(http, server, catalog).await
                    .ok_or_else(|| anyhow::anyhow!("{} gave no stream for {}", server.name, catalog.id))?;
                Ok((found.url, found.format, found.size))
            }
            Self::Saavn { url } => {
                let (available, size) = there(http, url, JIOSAAVN_UA).await;
                anyhow::ensure!(available, "JioSaavn's selected stream is unavailable");
                Ok((url.clone(), saavn_format(), size))
            }
        }
    }
}

fn saavn_format() -> Format {
    Format::File { hint: "m4a", mime: Some("audio/mp4".to_owned()) }
}

/// A song in a provider's catalog, as its search returns it (Mochy's `CatalogTrack`).
#[derive(Clone, Debug)]
pub struct Catalog {
    pub id: String,
    pub title: String,
    /// Every credited artist, as one line ("A. R. Rahman, Sunidhi Chauhan").
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
}

/// The query a provider matches against: what's playing, as the UI lists it.
pub struct Query<'a> {
    pub title: &'a str,
    pub artists: Vec<String>,
    pub duration_ms: Option<u64>,
}

impl<'a> Query<'a> {
    pub fn of(track: &'a Track) -> Self {
        Self {
            title: &track.title,
            artists: track.artists.iter().map(|a| a.name.clone()).filter(|n| !n.trim().is_empty()).collect(),
            duration_ms: track.duration.map(|s| s as u64 * 1000),
        }
    }

    fn first_artist(&self) -> String {
        self.artists.first().map(String::as_str).unwrap_or("").to_owned()
    }

    fn cache_key(&self) -> String {
        format!("{}|{}", self.title, self.artists.join(","))
    }
}

// ── Matching (a port of Mochy's TrackMatcher) ────────────────────────────────────

/// Finds the catalog song that is the same recording as the one playing, best first.
/// The same recording often sits in a catalog several times (the single, the album, a
/// deluxe); the caller may try the near-equal ones in turn.
pub fn ranked(query: &Query, candidates: Vec<Catalog>) -> Vec<Catalog> {
    let mut scored: Vec<(Catalog, f32)> = candidates.into_iter().map(|c| (c.clone(), score(query, &c))).collect();
    scored.retain(|(_, s)| *s >= 0.7);
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.into_iter().map(|(c, _)| c).collect()
}

/// How much a catalog row is the same recording: 0..1, or 0 when it can't be.
fn score(query: &Query, song: &Catalog) -> f32 {
    let title = similarity(&core(query.title), &core(&song.title));
    if title < 0.55 {
        return 0.0;
    }
    let song_artists = words(&song.artist);
    let artist = query
        .artists
        .iter()
        .map(|a| {
            let w = words(a);
            if w.is_empty() { 0.0 } else { w.iter().filter(|x| song_artists.contains(x)).count() as f32 / w.len() as f32 }
        })
        .fold(0.0_f32, f32::max);
    if artist < 0.5 {
        return 0.0;
    }
    let duration = match (query.duration_ms, song.duration_ms) {
        (Some(want), Some(have)) => {
            let diff = want.abs_diff(have) as f32 / 1000.0;
            if diff <= 2.0 {
                1.0
            } else if diff >= 15.0 {
                0.0
            } else {
                1.0 - (diff - 2.0) / 13.0
            }
        }
        _ => 0.6,
    };
    // A remix for an original (or the other way round) is a different recording: whole
    // words only, so "Alive" isn't "live" and a remix isn't also a "mix".
    let q_raw = query.title.to_lowercase();
    let s_raw = song.title.to_lowercase();
    let mismatch = VERSION_WORDS.iter().filter(|w| has_word(&q_raw, w) != has_word(&s_raw, w)).count();
    let penalty = 0.25 * mismatch as f32;
    (0.5 * title + 0.3 * artist + 0.2 * duration - penalty).clamp(0.0, 1.0)
}

/// The title without what sources hang on it ("(From "Aashiqui 2")", "feat. …", a
/// "- Official Video" tail), with the words that make it a different recording kept.
pub fn core(raw: &str) -> String {
    let mut t = raw.to_lowercase();
    for _ in 0..3 {
        let Some((start, end)) = feat_bracket(&t) else { break };
        t.replace_range(start..=end, " ");
    }
    if let Some(at) = dash_tail(&t) {
        t.truncate(at);
    }
    for _ in 0..3 {
        let Some((start, end)) = decoration_bracket(&t) else { break };
        t.replace_range(start..=end, " ");
    }
    // JioSaavn names the film a song comes from ("(From "Aashiqui 2")"); YouTube
    // usually doesn't, so the credit comes off the catalog side too.
    for _ in 0..3 {
        let Some((start, end)) = bracket_of(&t, &["from"], true) else { break };
        t.replace_range(start..=end, " ");
    }
    if let Some(at) = feat_tail(&t) {
        t.truncate(at);
    }
    words(&t).join(" ")
}

/// The words a `(...)`/`[...]` group may start with to count as a feature credit.
const FEAT_WORDS: [&str; 4] = ["feat", "ft", "with", "prod"];
/// Words a `" - Remastered 2011"` style tail must name to come off.
const DASH_WORDS: [&str; 10] = ["remaster", "remastered", "official", "video", "audio", "lyric", "lyrics", "visualizer", "visualiser", "mv"];
/// Words inside a bracket that make the whole bracket packaging ("(Clean Version)").
const BRACKET_WORDS: [&str; 12] = ["remaster", "remastered", "official", "video", "audio", "lyric", "lyrics", "visualizer", "visualiser", "mv", "explicit", "clean"];
/// Words that mark a different recording, whole words only.
const VERSION_WORDS: [&str; 16] = ["remix", "live", "acoustic", "instrumental", "karaoke", "sped up", "slowed", "nightcore", "demo", "cover", "edit", "mix", "version", "unplugged", "orchestral", "piano"];

/// The first `(...)`/`[...]` group holding one of `words`.
fn bracket_of(text: &str, words: &[&str], starts_only: bool) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(open) = text[from..].find(['(', '[']) {
        let open = from + open;
        let Some(close) = text[open..].find([')', ']']).map(|c| open + c) else { break };
        let inner = &text[open + 1..close];
        let hits = words.iter().any(|w| (starts_only && starts_with_word(inner, w)) || (!starts_only && has_word(inner, w)));
        if hits {
            return Some((open, close));
        }
        from = close + 1;
    }
    None
}

fn feat_bracket(text: &str) -> Option<(usize, usize)> {
    bracket_of(text, &FEAT_WORDS, true)
}

fn decoration_bracket(text: &str) -> Option<(usize, usize)> {
    bracket_of(text, &BRACKET_WORDS, false)
}

/// Where a `" - Remastered 2011"` style tail starts, if it names packaging.
fn dash_tail(text: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = [" - ", " – "].iter().filter_map(|d| text[from..].find(d).map(|at| from + at)).next() {
        let tail = &text[at..];
        if DASH_WORDS.iter().any(|w| has_word(tail, w)) {
            return Some(at);
        }
        from = at + 3;
    }
    None
}

/// Where a `feat. whoever` tail starts.
fn feat_tail(text: &str) -> Option<usize> {
    for marker in ["feat.", "feat ", "ft.", "ft "] {
        if let Some(at) = text.find(marker) {
            // A whole word, not the middle of another ("featuring" holds "feat").
            let before_ok = at == 0 || !text[..at].ends_with(|c: char| c.is_alphanumeric());
            if before_ok {
                return Some(at);
            }
        }
    }
    None
}

fn starts_with_word(text: &str, word: &str) -> bool {
    let t = text.trim_start();
    let Some(rest) = t.strip_prefix(word) else { return false };
    rest.starts_with(|c: char| !c.is_alphanumeric()) || rest.is_empty()
}

/// `word` as a whole word in `text` (multi-word phrases too: "sped up").
fn has_word(text: &str, word: &str) -> bool {
    let norm: String = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    format!(" {} ", norm).contains(&format!(" {} ", word))
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && *w != "the" && *w != "and")
        .map(str::to_owned)
        .collect()
}

fn similarity(a: &str, b: &str) -> f32 {
    if a == b {
        return 1.0;
    }
    let wa: std::collections::HashSet<&str> = a.split(' ').filter(|w| !w.is_empty()).collect();
    let wb: std::collections::HashSet<&str> = b.split(' ').filter(|w| !w.is_empty()).collect();
    if wa.is_empty() || wb.is_empty() {
        return 0.0;
    }
    let shared = wa.intersection(&wb).count();
    let union = wa.union(&wb).count();
    shared as f32 / union.max(1) as f32
}

/// Titles come html-escaped ("Tum Hi Ho (From &quot;Aashiqui 2&quot;)").
fn unescape(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .trim()
        .to_owned()
}

fn enc(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect::<String>().replace('+', "%20")
}

fn host_of(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default()
}

fn origin_of(url: &str) -> String {
    url::Url::parse(url).map(|u| u.origin().ascii_serialization()).unwrap_or_default()
}

/// What a JSON object's string field says, when it says anything non-blank.
fn string_at(v: &Value, path: &[&str]) -> Option<String> {
    let mut at = v;
    for key in path {
        at = at.get(key)?;
    }
    at.as_str().map(|s| s.to_owned()).filter(|s| !s.trim().is_empty())
}

fn array_at<'a>(v: &'a Value, key: &str) -> Option<&'a Vec<Value>> {
    v.get(key).and_then(Value::as_array)
}

// ── Shared bookkeeping ───────────────────────────────────────────────────────────

/// Songs looked up lately: the matches (so the next play skips the search) and the
/// misses (so the next play of a song a provider hasn't got doesn't pay for it again).
/// Order of arrival is kept, so a full memory sheds its oldest quarter rather than
/// everything at once (a clear-all forgets a whole listening session's worth at the
/// 513th song, and the next N songs each re-search).
#[derive(Default)]
struct Memory {
    matches: HashMap<String, Catalog>,
    order: std::collections::VecDeque<String>,
    misses: HashMap<String, Instant>,
    miss_order: std::collections::VecDeque<String>,
}

/// How many entries each half of the memory holds before it sheds its oldest quarter.
const MEMORY_ENTRIES: usize = 512;

impl Memory {
    fn hit(&self, key: &str) -> Option<Catalog> {
        self.matches.get(key).cloned()
    }

    fn missed(&self, key: &str) -> bool {
        self.misses.get(key).is_some_and(|at| at.elapsed() < MISS_MEMORY)
    }

    fn remember(&mut self, key: &str, song: Catalog) {
        if !self.matches.contains_key(key) {
            self.order.push_back(key.to_owned());
            while self.order.len() > MEMORY_ENTRIES {
                if let Some(oldest) = self.order.pop_front() {
                    self.matches.remove(&oldest);
                }
            }
        }
        self.matches.insert(key.to_owned(), song);
    }

    fn mark_miss(&mut self, key: &str) {
        if !self.misses.contains_key(key) {
            self.miss_order.push_back(key.to_owned());
            while self.miss_order.len() > MEMORY_ENTRIES {
                if let Some(oldest) = self.miss_order.pop_front() {
                    self.misses.remove(&oldest);
                }
            }
        }
        self.misses.insert(key.to_owned(), Instant::now());
    }
}

/// Servers (or one API) that didn't answer, left alone for a while so one dead server
/// costs one song a timeout, not every song.
#[derive(Default)]
struct Outage {
    down: HashMap<String, (String, Instant)>,
}

impl Outage {
    /// Why `url` is being left alone right now, `None` once its time is up.
    fn reason(&self, url: &str) -> Option<&str> {
        self.down.get(url).filter(|(_, at)| at.elapsed() < UNREACHABLE_RETRY).map(|(r, _)| r.as_str())
    }

    fn mark(&mut self, url: &str, reason: String) {
        self.down.insert(url.to_owned(), (reason, Instant::now()));
    }

    fn clear(&mut self, url: &str) {
        self.down.remove(url);
    }
}

/// The lookup memory every Monochrome path shares: the next play of a song shouldn't
/// re-search whichever path found it.
static MEMORY: LazyLock<Mutex<Memory>> = LazyLock::new(|| Mutex::new(Memory::default()));

async fn get_text(http: &reqwest::Client, url: &str, headers: &[(&str, &str)]) -> anyhow::Result<String> {
    let response = http.get(url).timeout(REQUEST_TIMEOUT).headers(headers_of(headers)).send().await?;
    let status = response.status();
    anyhow::ensure!(status.is_success(), "HTTP {}", status.as_u16());
    Ok(response.text().await?)
}

/// An api answer with its status and headers kept: a 401 wants a session and a 429 a
/// rest, both of which are information before anything is an error.
async fn ask(http: &reqwest::Client, url: &str, headers: &[(&str, &str)]) -> anyhow::Result<(u16, reqwest::header::HeaderMap, String)> {
    let response = http.get(url).timeout(REQUEST_TIMEOUT).headers(headers_of(headers)).send().await?;
    let code = response.status().as_u16();
    let head = response.headers().clone();
    Ok((code, head, response.text().await?))
}

/// The tiny ranged ask with its status and headers — the same read of the file's first
/// bytes as [`head_bytes`], but a 429 is a rest to honor rather than just a failure.
async fn head_probe(http: &reqwest::Client, url: &str, headers: &[(&str, &str)]) -> Option<(u16, reqwest::header::HeaderMap, Option<u64>, Vec<u8>)> {
    let response = http.get(url).timeout(REQUEST_TIMEOUT).header("Range", "bytes=0-41").header("Accept-Encoding", "identity").headers(headers_of(headers)).send().await.ok()?;
    let code = response.status().as_u16();
    let head = response.headers().clone();
    let total = total_of(&head);
    let body = response.bytes().await.map(|b| b.to_vec()).unwrap_or_default();
    Some((code, head, total, body))
}

/// The size a ranged answer tells, from its Content-Range or its Content-Length.
fn total_of(head: &reqwest::header::HeaderMap) -> Option<u64> {
    head.get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|r| r.rsplit('/').next().and_then(|s| s.trim().parse::<u64>().ok()))
        .or_else(|| head.get(reqwest::header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok()))
        .filter(|n| *n > 0)
}

fn headers_of(list: &[(&str, &str)]) -> reqwest::header::HeaderMap {
    let mut map = reqwest::header::HeaderMap::new();
    for (k, v) in list {
        if let (Ok(k), Ok(v)) = (reqwest::header::HeaderName::from_bytes(k.as_bytes()), reqwest::header::HeaderValue::from_str(v)) {
            map.insert(k, v);
        }
    }
    map
}

/// A tiny ranged ask, which doubles as an existence check, a size lookup and a read of
/// the file's first bytes: `(total size, first bytes, headers)`. Fails when the server
/// says anything but yes.
async fn head_bytes(http: &reqwest::Client, url: &str, headers: &[(&str, &str)]) -> anyhow::Result<(Option<u64>, Vec<u8>, reqwest::header::HeaderMap)> {
    let response = http
        .get(url)
        .timeout(REQUEST_TIMEOUT)
        .header("Range", "bytes=0-41")
        .header("Accept-Encoding", "identity")
        .headers(headers_of(headers))
        .send()
        .await?;
    let status = response.status();
    anyhow::ensure!(status.is_success(), "HTTP {}", status.as_u16());
    let head = response.headers().clone();
    let total = head
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|r| r.rsplit('/').next().and_then(|s| s.trim().parse::<u64>().ok()))
        .or_else(|| head.get(reqwest::header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok()));
    let body = response.bytes().await.map(|b| b.to_vec()).unwrap_or_default();
    Ok((total.filter(|n| *n > 0), body, head))
}

// ── JioSaavn ─────────────────────────────────────────────────────────────────────

/// JioSaavn's catalog as plain AAC files up to 320 kbps, no account and no DRM; it has
/// no lossless and misses many big international labels, and is strongest on Indian
/// music. (Ported from Mochy's `JioSaavnModule`.)
pub struct JioSaavn {
    inner: Mutex<SaavnInner>,
    quality: Mutex<SaavnQuality>,
}

#[derive(Default)]
struct SaavnInner {
    /// Songs found for a query, so the next play of the same song skips the search.
    matches: HashMap<String, Song>,
    /// Queries the catalog had nothing for, so the next play doesn't pay for it again.
    misses: HashMap<String, Instant>,
    outage: Outage,
}

impl SaavnInner {
    fn missed(&self, key: &str) -> bool {
        self.misses.get(key).is_some_and(|at| at.elapsed() < MISS_MEMORY)
    }

    fn mark_miss(&mut self, key: &str) {
        if self.misses.len() > 512 {
            self.misses.clear();
        }
        self.misses.insert(key.to_owned(), Instant::now());
    }
}

/// The stream quality picked in Settings (Mochy's module choices).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SaavnQuality {
    /// JioSaavn's best, 160 for the songs that don't have it.
    #[default]
    K320,
    /// Half the data, still clear.
    K160,
    /// For slow or metered networks.
    K96,
}

impl SaavnQuality {
    pub fn label(self) -> &'static str {
        match self {
            Self::K320 => "AAC 320",
            Self::K160 => "AAC 160",
            Self::K96 => "AAC 96",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::K320 => "320",
            Self::K160 => "160",
            Self::K96 => "96",
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key {
            "96" => Self::K96,
            "160" => Self::K160,
            _ => Self::K320,
        }
    }

    pub const ALL: [SaavnQuality; 3] = [Self::K320, Self::K160, Self::K96];
}

/// One row of the search: the song and what's needed to stream it.
#[derive(Clone)]
struct Song {
    catalog: Catalog,
    encrypted_url: String,
    has320: bool,
}

impl JioSaavn {
    pub fn new() -> Self {
        Self { inner: Mutex::new(SaavnInner::default()), quality: Mutex::new(SaavnQuality::default()) }
    }

    pub fn set_quality(&self, quality: SaavnQuality) {
        *self.quality.lock().unwrap() = quality;
    }

    pub fn quality(&self) -> SaavnQuality {
        *self.quality.lock().unwrap()
    }

    /// JioSaavn's copy of the song, `None` when it has none (a miss, not a fault).
    pub async fn find(&self, http: &reqwest::Client, query: &Query<'_>) -> anyhow::Result<Option<Found>> {
        if let Some(reason) = self.inner.lock().unwrap().outage.reason("jiosaavn") {
            return Err(anyhow::anyhow!("{reason}"));
        }
        let key = query.cache_key();
        if self.inner.lock().unwrap().missed(&key) {
            return Ok(None);
        }
        // The cache is read and written between the asks (its lock mustn't cross one).
        let cached = self.inner.lock().unwrap().matches.get(&key).cloned();
        let song = match cached {
            Some(song) => song,
            None => {
                let search = format!("{} {}", core(query.title), query.first_artist()).trim().to_owned();
                let url = format!(
                    "https://www.jiosaavn.com/api.php?__call=search.getResults&_format=json&_marker=0&api_version=4&ctx=android&p=1&n={SEARCH_LIMIT}&q={}",
                    enc(&search)
                );
                let text = match get_text(http, &url, &JIOSAAVN_HEADERS).await {
                    Ok(text) => {
                        self.inner.lock().unwrap().outage.clear("jiosaavn");
                        text
                    }
                    Err(e) => {
                        let reason = format!("JioSaavn didn't answer ({e:#})");
                        self.inner.lock().unwrap().outage.mark("jiosaavn", reason.clone());
                        return Err(anyhow::anyhow!(reason));
                    }
                };
                let songs = songs_in(&text);
                let Some(best) = ranked(query, songs.iter().map(|s| s.catalog.clone()).collect()).into_iter().next() else {
                    self.inner.lock().unwrap().mark_miss(&key);
                    log::info!("jiosaavn: no matching recording of \u{201c}{}\u{201d}", query.title);
                    return Ok(None);
                };
                let Some(best) = songs.into_iter().find(|s| s.catalog.id == best.id) else {
                    self.inner.lock().unwrap().mark_miss(&key);
                    return Ok(None);
                };
                self.inner.lock().unwrap().matches.insert(key, best.clone());
                best
            }
        };
        log::info!("jiosaavn: \u{201c}{}\u{201d} by {}{}", song.catalog.title, song.catalog.artist, song.catalog.album.as_ref().map(|a| format!(" ({a})")).unwrap_or_default());

        // The link JioSaavn hides behind DES, the same fixed key its apps use.
        let Some(given) = decrypt_media_url(&song.encrypted_url) else {
            return Err(anyhow::anyhow!("JioSaavn's link couldn't be read"));
        };
        let wanted = match self.quality() {
            SaavnQuality::K96 => 96,
            SaavnQuality::K160 => 160,
            SaavnQuality::K320 => if song.has320 { 320 } else { 160 },
        };
        let (url, kbps, size) = stream_at(http, &given, wanted).await;
        let duration_ms = song.catalog.duration_ms.unwrap_or(0);
        let info = Info {
            source: "JioSaavn".to_owned(),
            host: host_of(&url),
            codec: "AAC".to_owned(),
            quality: format!("AAC {}", kbps.map(|k| k.to_string()).unwrap_or_else(|| "?".to_owned())),
            bitrate_kbps: kbps,
            sample_rate: Some(44_100),
            bit_depth: None,
            channels: None,
            atmos: false,
            size,
            duration_ms,
        };
        let selection = Selection::Saavn { url: url.clone() };
        Ok(Some(Found { url, size, duration_ms, format: saavn_format(), info, user_agent: JIOSAAVN_UA, selection }))
    }
}

/// The explicit cookie lets the uncensored versions show up next to the clean ones.
const JIOSAAVN_HEADERS: [(&str, &str); 3] = [("Accept", "application/json"), ("User-Agent", JIOSAAVN_UA), ("Cookie", "explicit_content=1")];

/// The settings' Test: one search, and the API's answer speaks for the server.
pub async fn probe_saavn(http: &reqwest::Client) -> (bool, String) {
    let url = format!("https://www.jiosaavn.com/api.php?__call=search.getResults&_format=json&_marker=0&api_version=4&ctx=android&p=1&n=1&q={}", enc("test"));
    match get_text(http, &url, &JIOSAAVN_HEADERS).await {
        Ok(text) if serde_json::from_str::<Value>(&text).is_ok_and(|j| array_at(&j, "results").is_some()) => {
            (true, "JioSaavn is reachable · search works".to_owned())
        }
        Ok(_) => (false, "JioSaavn answered, but not with a search".to_owned()),
        Err(e) => (false, format!("JioSaavn didn't answer ({e:#})")),
    }
}

/// The search's rows, with the encrypted link each one streams from.
fn songs_in(text: &str) -> Vec<Song> {
    let Ok(root) = serde_json::from_str::<Value>(text) else { return Vec::new() };
    let Some(results) = array_at(&root, "results") else { return Vec::new() };
    results
        .iter()
        .filter_map(|song| {
            let more = song.get("more_info")?;
            let encrypted = string_at(more, &["encrypted_media_url"])?;
            let id = string_at(song, &["id"])?;
            let title = string_at(song, &["title"]).map(|t| unescape(&t))?;
            let artists = more.get("artistMap").and_then(|m| m.get("primary_artists")).and_then(Value::as_array).map(|list| {
                list.iter().filter_map(|a| a.get("name").and_then(Value::as_str).map(|n| unescape(n))).collect::<Vec<_>>().join(", ")
            });
            let album = string_at(more, &["album"]).map(|a| unescape(&a));
            let duration_ms = string_at(more, &["duration"]).and_then(|d| d.parse::<u64>().ok()).map(|s| s * 1000);
            Some(Song {
                catalog: Catalog { id, title, artist: artists.unwrap_or_default(), album, duration_ms },
                encrypted_url: encrypted,
                has320: string_at(more, &["320kbps"]).is_some_and(|v| v.eq_ignore_ascii_case("true")),
            })
        })
        .collect()
}

/// The media key JioSaavn's apps decrypt their links with (DES-ECB, base64 input).
const MEDIA_KEY: &[u8; 8] = b"38346591";

fn decrypt_media_url(encrypted: &str) -> Option<String> {
    use base64::Engine;
    use ecb::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyInit};
    type DesEcb = ecb::Decryptor<des::Des>;
    let mut text: String = encrypted.trim().chars().filter(|c| !c.is_whitespace()).collect();
    while text.len() % 4 != 0 {
        text.push('=');
    }
    let data = base64::engine::general_purpose::STANDARD.decode(text.as_bytes()).ok()?;
    let plain = DesEcb::new_from_slice(MEDIA_KEY).ok()?.decrypt_padded_vec_mut::<Pkcs7>(&data).ok()?;
    let url = String::from_utf8(plain).ok()?;
    let url = url.trim();
    url.starts_with("http").then(|| url.to_owned())
}

/// The link names one bitrate's file, the others sit beside it under the same name; a
/// file the CDN doesn't have would fail mid-queue, so it's checked with one tiny ask.
async fn stream_at(http: &reqwest::Client, given: &str, kbps: u32) -> (String, Option<u32>, u64) {
    static RENDITION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)_(12|48|96|160|320)\.(mp4|m4a|aac|mp3)([?#]|$)").unwrap());
    let Some(caps) = RENDITION.captures(given) else {
        return sized(http, given, JIOSAAVN_UA, None).await;
    };
    let offered: u32 = caps[1].parse().unwrap_or(0);
    let whole = caps.get(0).unwrap();
    if offered == kbps {
        let (_, size) = there(http, given, JIOSAAVN_UA).await;
        return (given.to_owned(), Some(offered), if size > 0 { size } else { SIZE_PLACEHOLDER });
    }
    let url = format!("{}_{kbps}.{}{}", &given[..whole.start()], &caps[2], &given[whole.end()..]);
    match head_bytes(http, &url, &[("User-Agent", JIOSAAVN_UA)]).await {
        Ok((Some(total), _, _)) => (url, Some(kbps), total),
        // A file the CDN doesn't have falls back to the bitrate the link came with.
        _ => {
            let (_, size) = there(http, given, JIOSAAVN_UA).await;
            (given.to_owned(), Some(offered), if size > 0 { size } else { SIZE_PLACEHOLDER })
        }
    }
}

/// Is `url` there, and how big is it — a ranged ask, then a HEAD.
async fn there(http: &reqwest::Client, url: &str, ua: &str) -> (bool, u64) {
    if let Ok((Some(total), _, _)) = head_bytes(http, url, &[("User-Agent", ua)]).await {
        return (true, total);
    }
    if let Ok(response) = http.head(url).timeout(REQUEST_TIMEOUT).header("User-Agent", ua).send().await
        && response.status().is_success()
        && let Some(size) = response.content_length().filter(|n| *n > 0)
    {
        return (true, size);
    }
    (false, 0)
}

/// The size as the server tells it, else the placeholder ranged reads work with.
async fn sized(http: &reqwest::Client, url: &str, ua: &str, known: Option<u64>) -> (String, Option<u32>, u64) {
    let (_, size) = there(http, url, ua).await;
    let size = known.or(Some(size)).filter(|n| *n > 0).unwrap_or(SIZE_PLACEHOLDER);
    (url.to_owned(), None, size)
}

// ── Monochrome ───────────────────────────────────────────────────────────────────

/// Lossless FLAC for every song Monochrome has, no account needed — from its own
/// Conductor v2 api, and from any server a listener adds (a Monochrome site's, or a
/// relay some forks run). (Ported from Mochy's `MonochromeModule`.)

/// Monochrome's quick check trades a Turnstile token for a session at its conductor
/// api; the value calls to its own hosts carry as `s`.
const MONO_SESSION_URL: &str = "https://conductor.monochrome.st/session";
/// The hosts Monochrome's own site adds the session to — the conductor api first, the
/// older ones still, so a custom server on an old host is asked the same way.
const MONO_SESSION_HOSTS: [&str; 6] = [
    "conductor.monochrome.st",
    "apiv2.monochrome.st",
    "apiv2n2.monochrome.st",
    "search-api.monochrome.st",
    "tracks.monochrome.st",
    "senl.monochrome.st",
];
/// How many `/v2/play` attempts a failed node gets, each naming the one before it.
const MAX_PLAY_ATTEMPTS: usize = 3;
/// The wait a 429 defaults to when it says none, and the most it can ask for.
const DEFAULT_RETRY_AFTER_S: u64 = 5;
const MAX_RETRY_AFTER_S: u64 = 300;
/// A session is renewed this long before it runs out, the way Monochrome's own site
/// does, so a song never starts on one about to end.
const RENEW_AHEAD_S: i64 = 30 * 60;
/// No session back means none is needed for this long (one without an end gets the
/// same while).
const NO_SESSION_S: i64 = 40 * 60;
/// How long a check that didn't pass rests before the next, by how many in a row
/// didn't, so an unsupervised run doesn't open the check window for every song.
const CHECK_RESTS: [Duration; 4] =
    [Duration::ZERO, Duration::from_secs(60), Duration::from_secs(5 * 60), Duration::from_secs(15 * 60)];
/// A site has a handful of scripts of its own, and only a handful of its links look
/// like servers.
const MAX_SCRIPTS: usize = 8;
const MAX_SERVER_CANDIDATES: usize = 8;

pub struct Monochrome {
    inner: Mutex<MonoInner>,
    /// The quick check's answer, one check at a time: callers that arrive while a check
    /// runs wait on this and find it done, never a window per song.
    session: tokio::sync::Mutex<Option<Session>>,
    /// The dir the check window keeps its cookies in.
    check_profile: PathBuf,
}

struct MonoInner {
    outage: Outage,
    /// The servers people added, tried before the built-in one since they were added
    /// for a reason. A link's kind is remembered once it has answered.
    added: Vec<Server>,
    /// A 429's cooldown, per server, until when it is left alone.
    rate_limited: HashMap<String, Instant>,
    /// How many checks in a row didn't pass, and when the last didn't, for the rest.
    failed_checks: usize,
    last_failed: Option<Instant>,
}

/// What Monochrome's api handed out after its quick check: the value calls carry as
/// `s` (blank when it says none is needed) and when it runs out, in unix seconds.
#[derive(Clone)]
struct Session {
    value: String,
    expires_at: i64,
}

/// The kinds of server Monochrome sites play from: its own Conductor v2 api, the older
/// track streamer, and the audio relay some forks run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Conductor,
    Streamer,
    Relay,
}

/// Which of Monochrome's servers a lookup asks: the ones the listener added, or its own
/// Conductor api. Settings › Music sources lists them as separate sources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Added,
    Builtin,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Conductor => "Conductor",
            Kind::Streamer => "Streamer",
            Kind::Relay => "Relay",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "Conductor" => Some(Self::Conductor),
            "Streamer" => Some(Self::Streamer),
            "Relay" => Some(Self::Relay),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Server {
    pub url: String,
    pub kind: Kind,
    pub name: String,
}

impl Monochrome {
    pub fn new(check_profile: PathBuf) -> Self {
        Self {
            inner: Mutex::new(MonoInner {
                outage: Outage::default(),
                added: Vec::new(),
                rate_limited: HashMap::new(),
                failed_checks: 0,
                last_failed: None,
            }),
            session: tokio::sync::Mutex::new(None),
            check_profile,
        }
    }

    /// The servers people added, saved as `url|kind|name` lines (the built-in server is
    /// always there and never saved). Kinds start out unknown and are asked for when
    /// a search needs one.
    pub fn set_servers(&self, saved: &str) {
        let mut added = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for line in saved.lines() {
            let line = line.trim();
            if line.is_empty() || !seen.insert(line.to_owned()) {
                continue;
            }
            let Some((url, kind, name)) = parse_server_line(line) else { continue };
            if url == MONO_STREAMER || url == MONO_CONDUCTOR {
                continue;
            }
            added.push(Server { url, kind, name });
        }
        self.inner.lock().unwrap().added = added;
    }

    /// The servers `which` names. The added ones run as their known kind, and as all
    /// three shapes when it isn't sure yet, since a pasted link may be any.
    fn servers_for(&self, which: Which) -> Vec<Server> {
        let inner = self.inner.lock().unwrap();
        match which {
            Which::Added => inner
                .added
                .iter()
                .flat_map(|server| {
                    // A plain link's kind isn't known yet, so it gets the conductor,
                    // streamer and relay shapes in the order Mochy's identify asks them.
                    let kinds: &[Kind] = if server.kind == Kind::Streamer {
                        &[Kind::Conductor, Kind::Streamer, Kind::Relay]
                    } else {
                        std::slice::from_ref(&server.kind)
                    };
                    kinds.iter().map(|kind| Server { url: server.url.clone(), kind: *kind, name: server.name.clone() }).collect::<Vec<_>>()
                })
                .collect(),
            Which::Builtin => vec![Server { url: MONO_CONDUCTOR.to_owned(), kind: Kind::Conductor, name: host_of(MONO_CONDUCTOR) }],
        }
    }

    /// Monochrome's copy of the song from the servers `which` names, `None` when none
    /// of them has it. A server that just failed waits its turn, unless every one of
    /// them did.
    pub async fn find_on(&self, http: &reqwest::Client, which: Which, query: &Query<'_>) -> anyhow::Result<Option<Found>> {
        for server in &self.servers_for(which) {
            if let Some(found) = self.resolve_on(http, server, query).await {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    async fn resolve_on(&self, http: &reqwest::Client, server: &Server, query: &Query<'_>) -> Option<Found> {
        // A server that just 429'd waits the rest of its Retry-After out.
        if self.rate_limit_left(&server.url) > 0 {
            return None;
        }
        if self.inner.lock().unwrap().outage.reason(&server_key(server)).is_some() {
            return None;
        }
        let key = format!("{}|{}", server_key(server), query.cache_key());
        // The lookup memory is process-wide (see `MEMORY`); its lock mustn't cross an ask.
        let cached = {
            let memory = MEMORY.lock().unwrap();
            (memory.missed(&key), memory.hit(&key))
        };
        if cached.0 {
            return None;
        }
        let catalog = match cached.1 {
            Some(c) => c,
            None => {
                let search = format!("{} {}", query.first_artist(), core(query.title)).trim().to_owned();
                let mut answer = ask(http, &search_url(server, &search), &search_headers(server.kind)).await;
                // A gated conductor turns a session-less ask away, so one more with the
                // session we hold, and a fresh one after that.
                if answer.as_ref().is_ok_and(|(code, _, _)| *code == 401 && server.kind == Kind::Conductor && needs_session(server)) {
                    if let Some(held) = self.session_for(http).await {
                        answer = ask(http, &with_session(search_url(server, &search), Some(held.as_str())), &search_headers(server.kind)).await;
                        if answer.as_ref().is_ok_and(|(code, _, _)| *code == 401) {
                            self.forget_session().await;
                            if let Some(fresh) = self.session_for(http).await {
                                answer = ask(http, &with_session(search_url(server, &search), Some(fresh.as_str())), &search_headers(server.kind)).await;
                            }
                        }
                    }
                }
                let (code, head, text) = match answer {
                    Ok(answer) => answer,
                    Err(e) => {
                        let reason = format!("{} didn't answer ({e:#})", server.name);
                        self.inner.lock().unwrap().outage.mark(&server_key(server), reason.clone());
                        log::info!("monochrome {}: {reason}", server.url);
                        return None;
                    }
                };
                if code == 429 {
                    let wait = self.record_rate_limit(&server.url, &head, &text);
                    log::info!("monochrome {}: busy, retry in {wait}s", server.url);
                    return None;
                }
                if !(200..300).contains(&code) {
                    let reason = format!("{} answered {code}", server.name);
                    self.inner.lock().unwrap().outage.mark(&server_key(server), reason.clone());
                    log::info!("monochrome {}: {reason}", server.url);
                    return None;
                }
                self.inner.lock().unwrap().outage.clear(&server_key(server));
                let tracks = tracks_in(server.kind, &text);
                let Some(best) = ranked(query, tracks).into_iter().next() else {
                    MEMORY.lock().unwrap().mark_miss(&key);
                    log::info!("monochrome {}: no matching recording of \u{201c}{}\u{201d}", server.name, query.title);
                    return None;
                };
                MEMORY.lock().unwrap().remember(&key, best.clone());
                best
            }
        };
        log::info!("monochrome {}: \u{201c}{}\u{201d} by {}{}", server.name, catalog.title, catalog.artist, catalog.album.as_ref().map(|a| format!(" ({a})")).unwrap_or_default());

        self.open_on(http, server, &catalog).await
    }

    async fn open_on(&self, http: &reqwest::Client, server: &Server, catalog: &Catalog) -> Option<Found> {
        match server.kind {
            Kind::Conductor => self.open_conductor(http, server, catalog).await,
            Kind::Streamer | Kind::Relay => self.open_link(http, server, catalog).await,
        }
    }

    /// The head of the file: it should open as FLAC, and its STREAMINFO says how fine it
    /// is. The relay finds the file on the first ask and hands back a link of its own,
    /// which plays without the relay's header.
    async fn open_link(&self, http: &reqwest::Client, server: &Server, catalog: &Catalog) -> Option<Found> {
        let ask = stream_ask(server, &catalog.id);
        let head_headers: Vec<(&str, &str)> = if server.kind == Kind::Relay {
            vec![("User-Agent", MONOCHROME_UA), ("X-Relay-Client", RELAY_CLIENT)]
        } else {
            vec![("User-Agent", MONOCHROME_UA)]
        };
        let Some((code, head, total, body)) = head_probe(http, &ask, &head_headers).await else {
            let reason = format!("{} gave no stream", server.name);
            self.inner.lock().unwrap().outage.mark(&server_key(server), reason);
            log::info!("monochrome {}: no stream", server.url);
            return None;
        };
        if code == 429 {
            let wait = self.record_rate_limit(&server.url, &head, &String::from_utf8_lossy(&body));
            log::info!("monochrome {}: busy, retry in {wait}s", server.url);
            return None;
        }
        if !(200..300).contains(&code) {
            let reason = format!("{} gave no stream", server.name);
            self.inner.lock().unwrap().outage.mark(&server_key(server), reason);
            log::info!("monochrome {}: answered {code}", server.url);
            return None;
        }
        let url = if server.kind == Kind::Streamer {
            ask.clone()
        } else {
            match head.get("X-Relay-Stream").and_then(|v| v.to_str().ok()).map(str::to_owned) {
                Some(link) if link.starts_with(&format!("{}/", origin_of(&server.url))) => link,
                _ => {
                    log::info!("monochrome {}: the relay gave no stream link", server.url);
                    return None;
                }
            }
        };
        let Some((bits, rate)) = flac_info(&body) else {
            log::info!("monochrome {}: the stream isn't FLAC", server.url);
            return None;
        };
        Some(flac_found(server, catalog, url, total, bits, rate))
    }

    /// Conductor v2: `/v2/play` hands out a short-lived audio link, whose first bytes
    /// are probed as FLAC, the outcome reported, and a failed node failed over with
    /// `failed={rid}` — Mochy's dance, ported.
    async fn open_conductor(&self, http: &reqwest::Client, server: &Server, catalog: &Catalog) -> Option<Found> {
        let gated = needs_session(server);
        let mut held = if gated { self.session_for(http).await } else { None };
        if gated && held.is_none() {
            log::info!("monochrome {}: the quick check hasn't passed yet", server.url);
            return None;
        }
        let mut renewed = false;
        let mut failed_rid: Option<String> = None;
        let mut saw_non_flac = false;
        let mut attempts = 0;
        while attempts < MAX_PLAY_ATTEMPTS {
            let mut play = stream_ask(server, &catalog.id);
            if let Some(rid) = failed_rid.as_deref() {
                play.push_str(&format!("&failed={}", enc(rid)));
            }
            let (code, head, text) = match ask(http, &with_session(play, held.as_deref()), &search_headers(server.kind)).await {
                Ok(answer) => answer,
                Err(_) => {
                    log::info!("monochrome {}: the play ask didn't answer", server.url);
                    return None;
                }
            };
            // A 401 is a stale session, renewed once.
            if code == 401 && gated && !renewed {
                renewed = true;
                self.forget_session().await;
                held = self.session_for(http).await;
                if held.is_none() {
                    log::info!("monochrome {}: the quick check hasn't passed yet", server.url);
                    return None;
                }
                continue;
            }
            if code == 429 {
                let wait = self.record_rate_limit(&server.url, &head, &text);
                log::info!("monochrome {}: busy, retry in {wait}s", server.url);
                return None;
            }
            if code == 404 {
                log::info!("monochrome {}: no lossless stream on {}", server.url, server.name);
                return None;
            }
            if !(200..300).contains(&code) {
                log::info!("monochrome {}: the play ask answered {code}", server.url);
                return None;
            }
            let Ok(root) = serde_json::from_str::<Value>(&text) else { return None };
            let Some(raw) = root.get("url").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) else { return None };
            let Some(audio_url) = resolve_url(&server.url, raw) else { return None };
            let rid = root.get("rid").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_owned);

            let started = Instant::now();
            let answer = head_probe(http, &audio_url, &[("User-Agent", MONOCHROME_UA)]).await;
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let (code, head, total, body) = match answer {
                Some(parts) => parts,
                None => {
                    report_play(http, server, rid.as_deref(), false, elapsed_ms, false);
                    log::info!("monochrome {}: the audio link gave no answer", server.url);
                    return None;
                }
            };
            if code == 429 {
                let wait = self.record_rate_limit(&server.url, &head, &String::from_utf8_lossy(&body));
                report_play(http, server, rid.as_deref(), false, elapsed_ms, false);
                log::info!("monochrome {}: busy, retry in {wait}s", server.url);
                return None;
            }
            if (200..300).contains(&code) {
                if let Some((bits, rate)) = flac_info(&body) {
                    report_play(http, server, rid.as_deref(), true, elapsed_ms, true);
                    return Some(flac_found(server, catalog, audio_url, total, bits, rate));
                }
                saw_non_flac = true;
            }
            report_play(http, server, rid.as_deref(), false, elapsed_ms, false);
            let Some(rid) = rid else { break };
            failed_rid = Some(rid);
            attempts += 1;
        }
        if saw_non_flac {
            log::info!("monochrome {}: the stream isn't FLAC", server.url);
        }
        None
    }

    /// A session with time left plays straight away and one near its end is renewed
    /// alongside; with none the song waits for the check once. One check at a time:
    /// callers that arrive while one runs wait on it and find it done.
    async fn session_for(&self, http: &reqwest::Client) -> Option<String> {
        let mut slot = self.session.lock().await;
        if let Some(held) = slot.as_ref().filter(|s| s.expires_at - RENEW_AHEAD_S > now_secs()) {
            return Some(held.value.clone());
        }
        // A check that didn't pass rests longer each time; a live-but-stale session is
        // served while it lasts rather than waited on.
        let resting = {
            let inner = self.inner.lock().unwrap();
            inner.last_failed.is_some_and(|at| at.elapsed() < CHECK_RESTS[inner.failed_checks.min(CHECK_RESTS.len() - 1)])
        };
        if resting {
            return slot.as_ref().filter(|s| s.expires_at > now_secs()).map(|s| s.value.clone());
        }
        match self.new_session(http).await {
            Some(fresh) => {
                *slot = Some(fresh.clone());
                self.inner.lock().unwrap().failed_checks = 0;
                Some(fresh.value)
            }
            None => {
                let mut inner = self.inner.lock().unwrap();
                inner.failed_checks += 1;
                inner.last_failed = Some(Instant::now());
                None
            }
        }
    }

    /// Cloudflare's check runs on Monochrome's own page in the check window, and its
    /// token is traded for a session at its conductor api. No session back means none
    /// is needed for a while, and one without an end gets the same while.
    async fn new_session(&self, http: &reqwest::Client) -> Option<Session> {
        let profile = self.check_profile.clone();
        let token = match tokio::task::spawn_blocking(move || crate::turnstile::obtain(profile, crate::turnstile::Challenge::Monochrome)).await {
            Ok(Ok(token)) => token,
            Ok(Err(e)) => {
                log::info!("monochrome: the quick check didn't pass ({e:#})");
                return None;
            }
            Err(_) => return None,
        };
        let Ok(response) = http
            .post(MONO_SESSION_URL)
            .timeout(REQUEST_TIMEOUT)
            .header("Accept", "application/json")
            .header("User-Agent", MONOCHROME_UA)
            .json(&serde_json::json!({ "token": token }))
            .send()
            .await
        else {
            log::info!("monochrome: the quick check's trade didn't answer");
            return None;
        };
        let head = response.headers().clone();
        let code = response.status().as_u16();
        let Ok(text) = response.text().await else { return None };
        if code == 429 {
            let wait = self.record_rate_limit(MONO_CONDUCTOR, &head, &text);
            log::info!("monochrome: the quick check was asked to slow down, retry in {wait}s");
            return None;
        }
        if !(200..300).contains(&code) {
            log::info!("monochrome: the quick check's trade answered {code}");
            return None;
        }
        let Ok(root) = serde_json::from_str::<Value>(&text) else { return None };
        let value = root.get("session").and_then(Value::as_str).unwrap_or_default().to_owned();
        let now = now_secs();
        let expires_at = if value.is_empty() { None } else { root.get("expires").and_then(Value::as_i64).filter(|e| *e > now) }.unwrap_or(now + NO_SESSION_S);
        Some(Session { value, expires_at })
    }

    async fn forget_session(&self) {
        *self.session.lock().await = None;
    }

    /// A 429's cooldown, the wait it asked for long: the server is left alone until
    /// then, across the shapes one link gets tried as.
    fn record_rate_limit(&self, url: &str, head: &reqwest::header::HeaderMap, text: &str) -> u64 {
        let wait = asked_wait(head, text);
        let until = Instant::now() + Duration::from_secs(wait);
        let mut inner = self.inner.lock().unwrap();
        if inner.rate_limited.get(url).is_none_or(|at| *at < until) {
            inner.rate_limited.insert(url.to_owned(), until);
        }
        wait
    }

    /// How much longer a server's 429 cooldown runs, rounded up to whole seconds.
    fn rate_limit_left(&self, url: &str) -> u64 {
        let mut inner = self.inner.lock().unwrap();
        let Some(until) = inner.rate_limited.get(url).copied() else { return 0 };
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            inner.rate_limited.remove(url);
            return 0;
        }
        ((left.as_millis() + 999) / 1000) as u64
    }
}

fn parse_server_line(line: &str) -> Option<(String, Kind, String)> {
    let mut parts = line.splitn(3, '|');
    let url = parts.next()?.trim().to_owned();
    let kind = Kind::from_name(parts.next().unwrap_or("Streamer").trim())?;
    let name = parts.next().unwrap_or("").trim().to_owned();
    let name = if name.is_empty() { host_of(&url) } else { name };
    Some((url, kind, name))
}

fn search_url(server: &Server, query: &str) -> String {
    let base = server.url.trim_end_matches('/');
    match server.kind {
        Kind::Conductor => format!("{base}/catalog/search/tracks?q={}&limit={SEARCH_LIMIT}", enc(query)),
        Kind::Streamer => format!("{base}/search/tracks?q={}&limit={SEARCH_LIMIT}", enc(query)),
        Kind::Relay => format!("{base}/search?q={}&n={SEARCH_LIMIT}", enc(query)),
    }
}

fn stream_ask(server: &Server, id: &str) -> String {
    let base = server.url.trim_end_matches('/');
    match server.kind {
        Kind::Conductor => format!("{base}/v2/play/{}?q=lossless", enc(id)),
        Kind::Streamer => format!("{base}/track/{}", enc(id)),
        Kind::Relay => format!("{base}/s/{}?q=flac", enc(id)),
    }
}

fn search_headers(kind: Kind) -> Vec<(&'static str, &'static str)> {
    match kind {
        Kind::Conductor | Kind::Streamer => vec![("Accept", "application/json"), ("User-Agent", MONOCHROME_UA)],
        Kind::Relay => vec![("Accept", "application/json"), ("User-Agent", MONOCHROME_UA), ("X-Relay-Client", RELAY_CLIENT)],
    }
}

/// A server's slot in the outage and lookup memories: url and kind, so the shapes an
/// unknown link gets tried as never poison each other.
fn server_key(server: &Server) -> String {
    format!("{}|{}", server.url, server.kind.name())
}

/// Only Monochrome's own hosts ask for a session, the ones people add from other sites
/// don't.
fn needs_session(server: &Server) -> bool {
    MONO_SESSION_HOSTS.contains(&host_of(&server.url).as_str())
}

/// The value a gated server's calls carry as `s`, blank meaning none.
fn with_session(url: String, value: Option<&str>) -> String {
    match value.filter(|v| !v.is_empty()) {
        Some(value) => format!("{url}{}s={}", if url.contains('?') { '&' } else { '?' }, enc(value)),
        None => url,
    }
}

/// A playback link as the conductor meant it: relative ones resolve against the server
/// itself, absolute ones stand.
fn resolve_url(base: &str, target: &str) -> Option<String> {
    url::Url::parse(base).ok()?.join(target).ok().map(|u| u.to_string())
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The wait a 429 asked for: its Retry-After header, its json's retryAfter, or five
/// seconds — never more than five minutes, never less than one.
fn asked_wait(head: &reqwest::header::HeaderMap, text: &str) -> u64 {
    let header = head.get("Retry-After").and_then(|v| v.to_str().ok()).and_then(|s| s.trim().parse::<u64>().ok());
    let body = serde_json::from_str::<Value>(text).ok().and_then(|v| v.get("retryAfter").and_then(Value::as_u64));
    header.or(body).unwrap_or(DEFAULT_RETRY_AFTER_S).clamp(1, MAX_RETRY_AFTER_S)
}

/// The playback report the conductor asks for — how its node link fared and how fast
/// it came — posted off the critical path so it never holds up an audio start.
fn report_play(http: &reqwest::Client, server: &Server, rid: Option<&str>, ok: bool, ms: u64, lossless: bool) {
    let Some(rid) = rid else { return };
    let url = format!("{}/v2/report/{}", server.url.trim_end_matches('/'), enc(rid));
    let payload = serde_json::json!({ "ok": ok, "ms": ms, "lossless": lossless }).to_string();
    let http = http.clone();
    tokio::spawn(async move {
        let _ = http.post(&url).header("User-Agent", MONOCHROME_UA).header("Content-Type", "text/plain").timeout(REQUEST_TIMEOUT).body(payload).send().await;
    });
}

/// The found stream from a FLAC head's own words: its STREAMINFO says how fine it is.
fn flac_found(server: &Server, catalog: &Catalog, url: String, total: Option<u64>, bits: u32, rate: u32) -> Found {
    let hi_res = bits > 16 || rate > 48_000;
    let duration_ms = catalog.duration_ms.unwrap_or(0);
    let info = Info {
        source: "Monochrome".to_owned(),
        host: host_of(&url),
        codec: "FLAC".to_owned(),
        quality: if hi_res { "Hi-Res FLAC".to_owned() } else { "FLAC".to_owned() },
        bitrate_kbps: None,
        sample_rate: Some(rate),
        bit_depth: Some(bits),
        channels: None,
        atmos: false,
        size: total.unwrap_or(0),
        duration_ms,
    };
    let mut found = Found {
        url,
        size: total.unwrap_or(0),
        duration_ms,
        format: Format::File { hint: "flac", mime: Some("audio/flac".to_owned()) },
        info,
        user_agent: MONOCHROME_UA,
        selection: Selection::Mono { server: server.clone(), catalog: catalog.clone() },
    };
    if found.size == 0 {
        found.size = SIZE_PLACEHOLDER;
    }
    found
}

/// A search's rows, in whichever shape the server answers in.
fn tracks_in(kind: Kind, text: &str) -> Vec<Catalog> {
    let Ok(root) = serde_json::from_str::<Value>(text) else { return Vec::new() };
    match kind {
        Kind::Conductor | Kind::Streamer => streamer_tracks(&root),
        Kind::Relay => relay_tracks(&root),
    }
}

/// The streamer's and conductor's rows: milliseconds of duration, artists as a list of
/// names or as objects with their own display names.
fn streamer_tracks(root: &Value) -> Vec<Catalog> {
    let Some(tracks) = array_at(root, "tracks") else { return Vec::new() };
    tracks
        .iter()
        .filter_map(|t| {
            if t.get("playable").and_then(Value::as_bool) == Some(false) {
                return None;
            }
            let id = string_at(t, &["trackId"]).or_else(|| string_at(t, &["id"]))?;
            let title = string_at(t, &["title"])?;
            // The conductor names its artists either way: a list of names, or objects
            // with their own display names.
            let artists = t
                .get("artistNames")
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "))
                .filter(|joined| !joined.is_empty())
                .or_else(|| {
                    t.get("artists").and_then(Value::as_array).map(|list| {
                        list.iter().filter_map(|a| string_at(a, &["displayName"]).or_else(|| string_at(a, &["name"]))).collect::<Vec<_>>().join(", ")
                    })
                });
            // The streamer and conductor give milliseconds; older answers gave seconds.
            let duration_ms = t.get("duration").and_then(Value::as_u64).map(|d| if d > 10_000 { d } else { d * 1000 });
            Some(Catalog {
                id,
                title,
                artist: artists.unwrap_or_default(),
                album: string_at(t, &["albumTitle"]).or_else(|| string_at(t, &["releaseTitle"])),
                duration_ms,
            })
        })
        .collect()
}

/// The relay's search: every artist on one line joined by a bare `&`, and seconds.
fn relay_tracks(root: &Value) -> Vec<Catalog> {
    let Some(rows) = array_at(root, "data") else { return Vec::new() };
    rows.iter()
        .filter_map(|t| {
            let id = string_at(t, &["id"])?;
            let title = string_at(t, &["title"])?;
            let artist = string_at(t, &["artist"]).map(|a| relay_artists(&a).join(", ")).unwrap_or_default();
            let duration_ms = t.get("duration").and_then(Value::as_u64).map(|d| if d > 10_000 { d } else { d * 1000 });
            Some(Catalog {
                id,
                title,
                artist,
                album: string_at(t, &["album"]),
                duration_ms,
            })
        })
        .collect()
}

/// A bare `&` between artists, so a name like Simon & Garfunkel keeps its spaced one.
fn relay_artists(line: &str) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut parts = Vec::new();
    let mut current = String::new();
    for (i, c) in chars.iter().enumerate() {
        if *c == '&' {
            let spaced_before = i > 0 && chars[i - 1] == ' ';
            let spaced_after = i + 1 < chars.len() && chars[i + 1] == ' ';
            if !spaced_before && !spaced_after {
                parts.push(current.trim().to_owned());
                current.clear();
                continue;
            }
        }
        current.push(*c);
    }
    parts.push(current.trim().to_owned());
    parts.into_iter().filter(|p| !p.is_empty()).collect()
}


/// What a FLAC file's STREAMINFO says: `(bits per sample, sample rate)`. `None` when the
/// bytes aren't a FLAC file at all.
fn flac_info(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || &bytes[0..4] != b"fLaC" {
        return None;
    }
    if bytes.len() < 4 + 4 + 18 {
        return Some((16, 44_100));
    }
    let b = &bytes[8..26];
    let sample_rate = ((b[10] as u32) << 12) | ((b[11] as u32) << 4) | ((b[12] as u32) >> 4);
    let bits = ((((b[12] & 0x01) as u32) << 4) | ((b[13] as u32) >> 4)) + 1;
    let sane = (8000..=768_000).contains(&sample_rate) && (8..=32).contains(&bits);
    Some(if sane { (bits, sample_rate) } else { (16, 44_100) })
}

/// A pasted link as its own base and its site's origin, spaces and a missing
/// `https://` forgiven. `None` when it isn't an http(s) link with a host.
fn link_parts(link: &str) -> Option<(String, String)> {
    let text = link.trim().replace(' ', "%20");
    let text = if text.contains("://") { text } else { format!("https://{text}") };
    let url = url::Url::parse(&text).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
        return None;
    }
    let origin = url.origin().ascii_serialization();
    let base = format!("{origin}{}", url.path()).trim_end_matches('/').to_owned();
    Some((base, origin))
}

/// Which kind of server answers a search at `base`, if any does: a real search answer
/// of that kind, not a web page or some other api that happens to say 200.
async fn identify(http: &reqwest::Client, base: &str) -> Option<Kind> {
    for kind in [Kind::Conductor, Kind::Streamer, Kind::Relay] {
        let base_server = Server { url: base.to_owned(), kind, name: host_of(base) };
        let url = search_url(&base_server, "test");
        if let Ok(text) = get_text(http, &url, &search_headers(kind)).await {
            let Ok(json) = serde_json::from_str::<Value>(&text) else { continue };
            let answers = match kind {
                Kind::Conductor | Kind::Streamer => array_at(&json, "tracks").is_some(),
                Kind::Relay => array_at(&json, "data").is_some(),
            };
            if answers {
                return Some(kind);
            }
        }
    }
    None
}

/// The settings' Test for a pasted Monochrome link: a server's own link answers a
/// search; a site's doesn't, so its page and scripts get read for the server it plays
/// from.
pub async fn probe_monochrome(http: &reqwest::Client, link: &str) -> (bool, String) {
    let Some((base, origin)) = link_parts(link) else {
        return (false, "That isn't an http(s) link, so it can't be a server.".to_owned());
    };
    if let Some(kind) = identify(http, &base).await {
        return (true, format!("{} · {} · search works", host_of(&base), kind_word(kind)));
    }
    // Not a server itself: a Monochrome site names its server in its own scripts.
    let page = match get_text(http, &origin, &[("User-Agent", MONOCHROME_UA)]).await {
        Ok(page) => page,
        Err(e) => return (false, format!("Neither a server nor a site ({e:#})")),
    };
    match server_in_site(http, &origin, &page).await {
        Some(server) => (true, format!("Site plays from {} ({})", server.name, kind_word(server.kind))),
        None => (false, "No Monochrome server found at that link.".to_owned()),
    }
}

/// The settings' word for each kind of server.
fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Conductor => "conductor",
        Kind::Streamer => "track streamer",
        Kind::Relay => "relay",
    }
}

/// A Monochrome site names its server in its page links or its scripts, so each
/// server-looking link in them gets tried.
async fn server_in_site(http: &reqwest::Client, origin: &str, html: &str) -> Option<Server> {
    static SCRIPT_SRC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<script[^>]+src=["']([^"']+)["']"#).unwrap());
    static MODULE_PRELOAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)<link[^>]+rel=["']modulepreload["'][^>]+href=["']([^"']+)["']|<link[^>]+href=["']([^"']+)["'][^>]+rel=["']modulepreload["']"#).unwrap()
    });
    static SERVER_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https://[a-z0-9-]+(?:\.[a-z0-9-]+)+").unwrap());
    let site = url::Url::parse(origin).ok()?;
    // The page's own links, a preconnect or modulepreload naming the server outright,
    // and the ones its scripts name, all resolved against the site.
    let refs = SCRIPT_SRC
        .captures_iter(html)
        .map(|c| c[1].to_owned())
        .chain(MODULE_PRELOAD.captures_iter(html).map(|c| c.get(1).or_else(|| c.get(2)).unwrap().as_str().to_owned()));
    let scripts: Vec<String> = refs
        .filter_map(|r| site.join(r.trim()).ok().map(|u| u.to_string()))
        .filter(|u| u.starts_with(&format!("{origin}/")))
        .take(MAX_SCRIPTS)
        .collect();
    let mut candidates: Vec<String> = SERVER_LINK.find_iter(html).map(|m| m.as_str().to_owned()).collect();
    for script in scripts {
        let Ok(text) = get_text(http, &script, &[("User-Agent", MONOCHROME_UA)]).await else { continue };
        for m in SERVER_LINK.find_iter(&text) {
            let link = m.as_str().to_owned();
            if !candidates.iter().any(|c| *c == link) {
                candidates.push(link);
            }
        }
    }
    let looks_like_server = |link: &str| {
        let host = host_of(link);
        host.starts_with("conductor.") || host.starts_with("tracks.") || link.contains("relay")
    };
    for candidate in candidates.iter().filter(|l| looks_like_server(l)).take(MAX_SERVER_CANDIDATES) {
        if let Some(kind) = identify(http, candidate).await {
            return Some(Server { url: candidate.clone(), kind, name: host_of(candidate) });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(title: &str, artist: &str, duration_ms: Option<u64>) -> Catalog {
        Catalog { id: "1".into(), title: title.into(), artist: artist.into(), album: None, duration_ms }
    }

    #[test]
    fn the_same_recording_matches() {
        let query = Query { title: "Tum Hi Ho", artists: vec!["Arijit Singh".into()], duration_ms: Some(262_000) };
        assert_eq!(ranked(&query, vec![catalog("Tum Hi Ho", "Arijit Singh", Some(262_000))]).len(), 1);
        assert_eq!(ranked(&query, vec![catalog("Tum Hi Ho (From \u{201c}Aashiqui 2\u{201d})", "Arijit Singh", Some(264_000))]).len(), 1);
        // A different recording doesn't.
        assert_eq!(ranked(&query, vec![catalog("Tum Hi Ho (Live)", "Arijit Singh", Some(300_000))]).len(), 0);
        assert_eq!(ranked(&query, vec![catalog("Tum Hi Ho (Remix)", "Arijit Singh", Some(262_000))]).len(), 0);
        // Nor a cover by someone else.
        assert_eq!(ranked(&query, vec![catalog("Tum Hi Ho", "Someone Else", Some(262_000))]).len(), 0);
    }

    #[test]
    fn titles_lose_their_packaging() {
        assert_eq!(core("Tum Hi Ho (From \"Aashiqui 2\")"), "tum hi ho");
        assert_eq!(core("Tum Hi Ho [From \"Aashiqui 2\"]"), "tum hi ho");
        assert_eq!(core("Call Me Maybe (feat. someone)"), "call me maybe");
        assert_eq!(core("Call Me Maybe feat. someone"), "call me maybe");
        assert_eq!(core("Song Name - Remastered 2011"), "song name");
        assert_eq!(core("Song Name - Official Video"), "song name");
        assert_eq!(core("Song Name (Clean Version)"), "song name");
        assert_eq!(core("Alive and Well"), "alive well");
    }

    #[test]
    fn a_remix_is_not_also_a_mix_and_alive_is_not_live() {
        // Whole words only, so neither penalty misfires on the other's title.
        let query = Query { title: "Alive", artists: vec!["Sia".into()], duration_ms: Some(200_000) };
        assert_eq!(ranked(&query, vec![catalog("Alive", "Sia", Some(200_000))]).len(), 1);
        let query = Query { title: "Sunset Mix", artists: vec!["DJ".into()], duration_ms: Some(200_000) };
        // "mix" alone doesn't read as a remix mismatch against itself.
        assert_eq!(ranked(&query, vec![catalog("Sunset Mix", "DJ", Some(200_000))]).len(), 1);
    }

    #[test]
    fn jiosaavn_links_come_out_of_des() {
        use base64::Engine;
        use ecb::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyInit};
        type DesEcb = ecb::Encryptor<des::Des>;
        let plain = b"https://aac.saavncdn.com/744/abc_96.mp4";
        let data = DesEcb::new_from_slice(MEDIA_KEY).unwrap().encrypt_padded_vec_mut::<Pkcs7>(plain);
        let text = base64::engine::general_purpose::STANDARD.encode(data);
        assert_eq!(decrypt_media_url(&text).as_deref(), Some("https://aac.saavncdn.com/744/abc_96.mp4"));
        assert_eq!(decrypt_media_url("not base64 at all"), None);
    }

    #[test]
    fn jiosaavn_rows_are_read() {
        let text = r#"{"results":[{"id":"123","title":"Tum Hi Ho (From &quot;Aashiqui 2&quot;)","more_info":{"encrypted_media_url":"AAAA","duration":"262","320kbps":"true","album":"Aashiqui 2","artistMap":{"primary_artists":[{"name":"Arijit Singh"}]}}}]}"#;
        let songs = songs_in(text);
        assert_eq!(songs.len(), 1);
        assert_eq!(songs[0].catalog.title, "Tum Hi Ho (From \"Aashiqui 2\")");
        assert_eq!(songs[0].catalog.artist, "Arijit Singh");
        assert_eq!(songs[0].catalog.duration_ms, Some(262_000));
        assert!(songs[0].has320);
    }

    #[test]
    fn monochrome_rows_are_read_both_ways() {
        let streamer = r#"{"tracks":[{"trackId":"t1","title":"Eastside","artistNames":["benny blanco","Halsey"],"duration":161,"albumTitle":"Eastside","playable":true},{"trackId":"t2","title":"Gone","playable":false}]}"#;
        let tracks = tracks_in(Kind::Streamer, streamer);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, "t1");
        assert_eq!(tracks[0].artist, "benny blanco, Halsey");
        assert_eq!(tracks[0].duration_ms, Some(161_000));

        let relay = r#"{"data":[{"id":"r1","title":"Eastside","artist":"benny blanco&Halsey & Khalid","duration":161}]}"#;
        let tracks = tracks_in(Kind::Relay, relay);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].artist, "benny blanco, Halsey & Khalid");

        // The conductor's rows name their artists as objects when the plain list is
        // blank or absent.
        let conductor = r#"{"tracks":[{"trackId":"x:1","title":"One More Time","artists":[{"displayName":"Daft Punk"},{"name":"Thomas Bangalter"}],"duration":320220,"albumTitle":"Discovery"},{"id":"x:2","title":"Two","artistNames":["  "],"artists":[{"displayName":"Busy P"}]},{"trackId":"x:3","title":"Gone","playable":false}]}"#;
        let tracks = tracks_in(Kind::Conductor, conductor);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].id, "x:1");
        assert_eq!(tracks[0].artist, "Daft Punk, Thomas Bangalter");
        assert_eq!(tracks[0].album.as_deref(), Some("Discovery"));
        assert_eq!(tracks[0].duration_ms, Some(320_220));
        assert_eq!(tracks[1].id, "x:2");
        assert_eq!(tracks[1].artist, "Busy P");
    }

    #[test]
    fn flac_heads_are_read() {
        // A minimal FLAC header: "fLaC", block header, and the 34 bytes of STREAMINFO
        // (10 of sizes, the packed rate/channels/bits, 4 of totals and 16 of md5).
        let mut head = Vec::new();
        head.extend_from_slice(b"fLaC");
        head.extend_from_slice(&[0u8; 4]);
        head.extend_from_slice(&[0u8; 10]);
        // 20 bits of sample rate, 3 of channels - 1, 5 of bits - 1, left-aligned from
        // byte 18 (so the next field's zeroes fill the last four bits of the word).
        let packed: u32 = (44_100 << 8) | (1 << 5) | 15;
        head.extend_from_slice(&(packed << 4).to_be_bytes());
        head.extend_from_slice(&[0u8; 4 + 16]);
        assert_eq!(head.len(), 42);
        assert_eq!(flac_info(&head), Some((16, 44_100)));
        // A 24-bit 96 kHz copy reads as hi-res.
        let mut hires = head.clone();
        let packed: u32 = (96_000 << 8) | (1 << 5) | 23;
        hires[18..22].copy_from_slice(&(packed << 4).to_be_bytes());
        assert_eq!(flac_info(&hires), Some((24, 96_000)));
        assert_eq!(flac_info(b"OggS"), None);
        assert_eq!(flac_info(b"fLaC"), Some((16, 44_100)));
    }

    #[test]
    fn links_are_taken_as_they_come() {
        let (base, origin) = link_parts(" tracks.monochrome.st ").unwrap();
        assert_eq!(base, "https://tracks.monochrome.st");
        assert_eq!(origin, "https://tracks.monochrome.st");
        let (base, _) = link_parts("https://monochrome.example/site/").unwrap();
        assert_eq!(base, "https://monochrome.example/site");
        assert!(link_parts("ftp://x").is_none());
    }

    #[test]
    fn the_wait_a_429_asked_for_is_clamped() {
        let mut head = reqwest::header::HeaderMap::new();
        head.insert(reqwest::header::RETRY_AFTER, "600".parse().unwrap());
        assert_eq!(asked_wait(&head, ""), 300);
        head.insert(reqwest::header::RETRY_AFTER, "0".parse().unwrap());
        assert_eq!(asked_wait(&head, ""), 1);
        assert_eq!(asked_wait(&reqwest::header::HeaderMap::new(), r#"{"retryAfter":30}"#), 30);
        assert_eq!(asked_wait(&reqwest::header::HeaderMap::new(), "no wait said"), 5);
    }

    #[test]
    fn session_marks_and_relative_playback_links() {
        let play = "https://conductor.example/v2/play/x%3A1?q=lossless".to_owned();
        assert_eq!(with_session(play.clone(), None), play);
        assert_eq!(with_session(play.clone(), Some("")), play);
        assert_eq!(with_session(play.clone(), Some("abc")), "https://conductor.example/v2/play/x%3A1?q=lossless&s=abc");
        assert_eq!(with_session("https://conductor.example/session".to_owned(), Some("abc")), "https://conductor.example/session?s=abc");

        // A playback link resolves against the server; an absolute one stands.
        assert_eq!(resolve_url("https://conductor.example", "/a/TOKEN").as_deref(), Some("https://conductor.example/a/TOKEN"));
        assert_eq!(resolve_url("https://conductor.example", "https://node.example/a/TOKEN").as_deref(), Some("https://node.example/a/TOKEN"));
        assert!(resolve_url("https://conductor.example", "http://").is_none());
    }

    #[test]
    fn only_monochromes_own_hosts_want_a_session() {
        let server = |url: &str| Server { url: url.to_owned(), kind: Kind::Conductor, name: String::new() };
        assert!(needs_session(&server(MONO_CONDUCTOR)));
        assert!(needs_session(&server(MONO_STREAMER)));
        assert!(!needs_session(&server("https://conductor.fork.example.dev")));
    }

    #[test]
    fn saved_servers_round_trip() {
        let mono = Monochrome::new(std::path::PathBuf::new());
        mono.set_servers("https://relay.example|Relay|\nhttps://tracks.other.example|Streamer|other\nhttps://conductor.fork.example|Conductor|fork\nhttps://tracks.monochrome.st|Streamer|builtin\nhttps://conductor.monochrome.st|Conductor|builtin");
        let added = mono.servers_for(Which::Added);
        // The saved servers come back with their kinds and names, the built-in ones are
        // never saved (each has its own source), and an unknown-kind link gets all
        // three shapes.
        assert_eq!(added.iter().filter(|s| s.url == "https://relay.example").count(), 1);
        assert_eq!(added.iter().filter(|s| s.url == "https://tracks.other.example").count(), 3);
        assert_eq!(added.iter().filter(|s| s.url == "https://conductor.fork.example").count(), 1);
        assert_eq!(added.iter().filter(|s| s.url == MONO_STREAMER).count(), 0);
        assert_eq!(added.iter().filter(|s| s.url == MONO_CONDUCTOR).count(), 0);
        assert_eq!(added.iter().find(|s| s.url == "https://tracks.other.example").map(|s| s.name.as_str()), Some("other"));
        let builtin = mono.servers_for(Which::Builtin);
        assert_eq!(builtin.len(), 1);
        assert_eq!(builtin[0].url, MONO_CONDUCTOR);
        assert_eq!(builtin[0].kind, Kind::Conductor);
    }
}
