//! Romanization and translation of lyric lines, the way the better-lyrics extension gets
//! them (translation.ts): Unison's translate endpoint first, which answers both at once,
//! then Google Translate's keyless `gtx` endpoint for whatever is still missing. Lyrics
//! that ship their own (Apple-style TTML) use those instead; see the renderer.
//! Results are cached on disk per song, source and target language, in `translations/`:
//! the least recently used go when the folder passes `CAP`, and any left unused for `TTL`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::Value;

const UNISON_TRANSLATE: &str = "https://unison.betterlyrics.org/translate";
/// Same API under two client IDs. Google sometimes answers the first with a 429
/// "automated queries" page for a while; the Chrome dictionary extension's client
/// keeps working when it does.
const ENDPOINTS: [(&str, &str); 2] = [
    ("https://translate.googleapis.com/translate_a/single", "gtx"),
    ("https://clients5.google.com/translate_a/single", "dict-chrome-ex"),
];
const BATCH_SEPARATOR: &str = "\n\n;\n\n";

/// Per-line extras, index-aligned with the lines they were asked for.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Extras {
    pub roman: Vec<Option<String>>,
    pub trans: Vec<Option<String>>,
    /// Fingerprint of the lines these were made from. The same song can be shown from a
    /// different source (a custom pick) with the same number of lines, and that source's
    /// translation must not be served in its place.
    #[serde(default)]
    pub lines_hash: u64,
    /// Source language detected while translating (for fallback target selection when the
    /// lyrics provider omitted or misreported its language metadata).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_lang: Option<String>,
}

/// The folder's size, past which the least recently used entries go.
const CAP: u64 = 25 * 1024 * 1024;
/// An entry unused this long goes (seconds).
const TTL: u64 = 28 * 24 * 60 * 60;
/// The folder is trimmed after this many writes, and when the app starts.
const SWEEP_EVERY: u32 = 25;

pub struct Client {
    http: reqwest::Client,
    dir: PathBuf,
    writes: AtomicU32,
}

impl Client {
    pub fn new(http: reqwest::Client, data_dir: &Path) -> Self {
        let dir = data_dir.join("translations");
        let startup = dir.clone();
        std::thread::spawn(move || sweep(&startup, SystemTime::now(), CAP));
        Self { http, dir, writes: AtomicU32::new(0) }
    }

    /// The kept extras in `file` if they were made from these lines, marking it as used.
    /// One unused for `TTL` is deleted instead.
    fn load(&self, file: &Path, hash: u64, len: usize, now: SystemTime) -> Option<Extras> {
        if expired(&std::fs::metadata(file).ok()?, now) {
            let _ = std::fs::remove_file(file);
            return None;
        }
        let e = serde_json::from_slice::<Extras>(&std::fs::read(file).ok()?).ok()?;
        if e.roman.len() != len || e.lines_hash != hash {
            return None;
        }
        crate::cache::touch(file);
        Some(e)
    }

    fn store(&self, file: &Path, e: &Extras, now: SystemTime) {
        if let Err(err) = crate::cache::write_atomic(file, &serde_json::to_vec(e).unwrap_or_default()) {
            log::warn!("translations: couldn't write {}: {err}", file.display());
        }
        if self.writes.fetch_add(1, Ordering::Relaxed) % SWEEP_EVERY == SWEEP_EVERY - 1 {
            sweep(&self.dir, now, CAP);
        }
    }

    /// Romanization (non-Latin lines only) and translation into `target` for `lines`.
    /// `cache_key` names the song and source; `lang` is the language the lyrics say they're in.
    /// When `fallback_target` is set and the lyrics turn out to already be in `target`
    /// (even if `lang` is missing or wrong), retries with `fallback_target` and returns
    /// the language actually used alongside the extras.
    pub async fn extras(&self, cache_key: &str, lines: &[String], lang: Option<&str>, target: &str, fallback_target: Option<&str>, translate: bool) -> Option<(String, Extras)> {
        let fallback = translate.then_some(fallback_target).flatten().filter(|fb| !fb.is_empty() && !same_lang(fb, target));
        let first = self.extras_once(cache_key, lines, lang, target, fallback.is_some(), translate).await?;
        if let Some(fb) = fallback
            && first.detected_lang.as_deref().is_some_and(|d| same_lang(d, target))
        {
            let retry_lang = first.detected_lang.as_deref().or(lang);
            // One that came back without a translation (offline, say) doesn't take away what
            // the first found, nor does one without the romanization.
            if let Some(mut second) = self.extras_once(cache_key, lines, retry_lang, fb, false, translate).await
                && second.trans.iter().any(Option::is_some)
            {
                for (r, had) in second.roman.iter_mut().zip(first.roman) {
                    *r = r.take().or(had);
                }
                return Some((fb.to_owned(), second));
            }
        }
        Some((target.to_owned(), first))
    }

    /// One pass of [`Client::extras`]: `redetect` says a cached answer without a detected
    /// language and without translations can't be trusted to not be the lyrics' own
    /// language already, so it's asked again instead of served.
    async fn extras_once(&self, cache_key: &str, lines: &[String], lang: Option<&str>, target: &str, redetect: bool, translate: bool) -> Option<Extras> {
        // A romanization-only result must not satisfy a later request for translations.
        let suffix = if translate { "" } else { "_roman_only" };
        let file = self.dir.join(format!("{}.json", safe_name(&format!("{cache_key}_{target}{suffix}"))));
        let hash = lines_hash(lines);
        let mut stale: Option<Extras> = None;
        if let Some(e) = self.load(&file, hash, lines.len(), SystemTime::now()) {
            // Entries cached before detected_lang existed have no way to say whether empty
            // translations meant the lyrics were already in `target`.
            let stale_for_fallback = redetect && translate && e.detected_lang.is_none() && e.trans.iter().all(Option::is_none);
            if !stale_for_fallback {
                return Some(e);
            }
            // Kept anyway: the re-ask can come back short (offline, say), and it must not
            // take away what the cache already had — the disk file only survives because
            // `store` runs on a complete pass.
            stale = Some(e);
        }
        // Distinct non-empty lines only; choruses repeat.
        let mut uniq: Vec<&str> = Vec::new();
        for l in lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty() && *l != "♪") {
            if !uniq.contains(&l) {
                uniq.push(l);
            }
        }
        if uniq.is_empty() {
            return None;
        }
        let mut roman: Vec<Option<String>> = vec![None; uniq.len()];
        let mut trans: Vec<Option<String>> = vec![None; uniq.len()];
        let mut detected_lang: Option<String> = None;
        let mut unison_unneeded = false;
        let mut complete = true;

        match self.unison(&uniq, lang, target).await {
            Ok((rows, all_unneeded)) => {
                unison_unneeded = translate && all_unneeded;
                for (i, (t, r)) in rows.into_iter().enumerate() {
                    if let Some(t) = t.filter(|t| !t.eq_ignore_ascii_case(uniq[i])) {
                        trans[i] = Some(t);
                    }
                    if let Some(r) = r.filter(|r| non_latin(uniq[i]) && !r.eq_ignore_ascii_case(uniq[i])) {
                        roman[i] = Some(r);
                    }
                }
            }
            Err(e) => log::info!("unison translate: {e:#}"),
        }

        // Google for the rest.
        let need_roman: Vec<usize> = (0..uniq.len()).filter(|&i| roman[i].is_none() && non_latin(uniq[i])).collect();
        if !need_roman.is_empty() {
            let texts: Vec<&str> = need_roman.iter().map(|&i| uniq[i]).collect();
            let rl = romanization_language(lang, &texts);
            match self.romanize(&texts, &rl).await {
                Ok(out) => {
                    for (k, &i) in need_roman.iter().enumerate() {
                        roman[i] = out.get(k).cloned().flatten().filter(|r| !r.eq_ignore_ascii_case(uniq[i]));
                    }
                }
                Err(e) => {
                    complete = false;
                    log::warn!("romanization failed: {e:#}");
                }
            }
        }
        let need_trans: Vec<usize> = (0..uniq.len()).filter(|&i| trans[i].is_none()).collect();
        if unison_unneeded && trans.iter().all(Option::is_none) {
            detected_lang = Some(target.to_owned());
        } else if translate && !need_trans.is_empty() && lang.is_none_or(|l| !same_lang(l, target) || need_trans.iter().any(|&i| non_latin(uniq[i]))) {
            // Non-Latin lines first, like the extension, so one language leads detection.
            let mut order = need_trans.clone();
            order.sort_by_key(|&i| !non_latin(uniq[i]));
            let texts: Vec<&str> = order.iter().map(|&i| uniq[i]).collect();
            match self.translate(&texts, target).await {
                Ok((out, detected)) => {
                    // A few lines Unison left as they are (names, "la la") don't say what
                    // the song is in.
                    detected_lang = detected.filter(|_| speaks_for_song(need_trans.len(), uniq.len()));
                    for (k, &i) in order.iter().enumerate() {
                        trans[i] = out.get(k).cloned().flatten().filter(|t| !t.eq_ignore_ascii_case(uniq[i]));
                    }
                }
                Err(e) => {
                    complete = false;
                    log::warn!("translation failed: {e:#}");
                }
            }
        }

        let pick = |table: &[Option<String>], l: &str| uniq.iter().position(|u| *u == l.trim()).and_then(|i| table[i].clone());
        let mut e = Extras {
            roman: lines.iter().map(|l| pick(&roman, l)).collect(),
            trans: lines.iter().map(|l| pick(&trans, l)).collect(),
            lines_hash: hash,
            detected_lang,
        };
        if complete {
            self.store(&file, &e, SystemTime::now());
        } else if let Some(cached) = stale {
            // The pass came back short (offline, say): the romanization it did find stays,
            // and what the cache had fills its gaps — the entry on disk is untouched.
            for (r, had) in e.roman.iter_mut().zip(cached.roman) {
                *r = r.take().or(had);
            }
        }
        Some(e)
    }

    /// Unison answers translation and romanization for every line in one request. The
    /// bool says every line came back already in `target` (its own language).
    async fn unison(&self, lines: &[&str], lang: Option<&str>, target: &str) -> anyhow::Result<(Vec<UnisonRow>, bool)> {
        let mut body = serde_json::json!({ "lines": lines, "to": target });
        if let Some(l) = lang {
            body["from"] = l.into();
        }
        let v: Value = self.http.post(UNISON_TRANSLATE).json(&body).timeout(Duration::from_secs(15)).send().await?.error_for_status()?.json().await?;
        parse_unison_rows(&v, lines.len())
    }

    async fn call(&self, query: &[(&str, &str)], text: &str) -> anyhow::Result<Value> {
        let mut last = None;
        for (url, client) in ENDPOINTS {
            let mut q = vec![("client", client)];
            q.extend_from_slice(query);
            let resp = self.http.post(url).query(&q).form(&[("q", text)]).timeout(Duration::from_secs(15)).send().await?;
            match resp.error_for_status() {
                Ok(r) => return Ok(r.json().await?),
                Err(e) => last = Some(e),
            }
        }
        Err(last.expect("at least one endpoint").into())
    }

    /// Romanization comes back as one run-on string, so lines are joined with a numeric
    /// separator that survives (`romanizeBatch`).
    async fn romanize(&self, lines: &[&str], lang: &str) -> anyhow::Result<Vec<Option<String>>> {
        let mut sep = "0000".to_owned();
        while lines.iter().any(|l| l.contains(&sep)) {
            sep.push('0');
        }
        let latn = format!("{lang}-Latn");
        let v = self.call(&[("sl", lang), ("tl", &latn), ("dt", "t"), ("dt", "rm")], &lines.join(&format!(" {sep} "))).await?;
        let mut full = String::new();
        for part in v[0].as_array().into_iter().flatten() {
            if let Some(r) = part[3].as_str().or_else(|| part[2].as_str()) {
                full.push_str(r);
            }
        }
        let out: Vec<Option<String>> = full.split(sep.as_str()).map(|s| Some(s.trim().to_owned()).filter(|s| !s.is_empty())).collect();
        anyhow::ensure!(out.len() == lines.len(), "romanization split into {} parts, expected {}", out.len(), lines.len());
        Ok(out)
    }

    /// `translateBatch`'s Google pass: lines joined with a separator Google keeps. The
    /// second answer is the language Google says the text was in.
    async fn translate(&self, lines: &[&str], target: &str) -> anyhow::Result<(Vec<Option<String>>, Option<String>)> {
        let v = self.call(&[("sl", "auto"), ("tl", target), ("dt", "t")], &lines.join(BATCH_SEPARATOR)).await?;
        parse_google_translate(&v, lines.len())
    }
}

type UnisonRow = (Option<String>, Option<String>);

fn parse_unison_rows(v: &Value, expected: usize) -> anyhow::Result<(Vec<UnisonRow>, bool)> {
    let rows = v["lines"].as_array().ok_or_else(|| anyhow::anyhow!("{}", v["error"].as_str().unwrap_or("no lines")))?;
    anyhow::ensure!(rows.len() == expected, "unison answered {} lines for {}", rows.len(), expected);
    let all_unneeded = !rows.is_empty() && rows.iter().all(|r| r["needsTranslation"].as_bool() == Some(false));
    let parsed = rows
        .iter()
        .map(|r| {
            let t = r["translation"].as_str().filter(|_| r["needsTranslation"].as_bool().unwrap_or(true)).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
            let ro = r["romanization"].as_str().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
            (t, ro)
        })
        .collect();
    Ok((parsed, all_unneeded))
}

fn parse_google_translate(v: &Value, expected: usize) -> anyhow::Result<(Vec<Option<String>>, Option<String>)> {
    let text: String = v[0].as_array().into_iter().flatten().filter_map(|s| s[0].as_str()).collect();
    let mut out: Vec<String> = text.split(BATCH_SEPARATOR).map(str::to_owned).collect();
    if out.len() < expected {
        let semi: Vec<String> = text.split(';').filter(|l| !l.trim().is_empty()).map(str::to_owned).collect();
        let nl: Vec<String> = text.lines().filter(|l| !l.trim().is_empty()).map(str::to_owned).collect();
        if semi.len() == expected {
            out = semi;
        } else if nl.len() == expected {
            out = nl;
        } else if out.len() == 1 && expected > 1 {
            anyhow::bail!("translation failed to split: expected {}, got 1", expected);
        }
    }
    let detected = v[2].as_str().map(str::trim).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto")).map(str::to_owned);
    Ok(((0..expected).map(|i| out.get(i).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())).collect(), detected))
}

/// Whether the language found in `asked` of a song's `all` lines is the song's: they're most of it.
fn speaks_for_song(asked: usize, all: usize) -> bool {
    asked * 2 > all
}

/// Whether an entry last used at its modified time has gone unused for `TTL`.
fn expired(meta: &std::fs::Metadata, now: SystemTime) -> bool {
    meta.modified().ok().and_then(|m| now.duration_since(m).ok()).is_some_and(|age| age.as_secs() >= TTL)
}

/// Delete entries unused for `TTL`, then the least recently used until the folder is within `cap`.
fn sweep(dir: &Path, now: SystemTime, cap: u64) {
    let (evicted, total) = crate::cache::trim(dir, ".json", cap, |_, meta| expired(meta, now));
    if evicted > 0 {
        log::info!("translations: evicted {evicted} least recently used entries, {total} bytes left");
    }
}

fn safe_name(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' }).collect()
}

/// A fingerprint of the exact lines extras were made from, so a cached set is only ever
/// reused for the same lyrics.
fn lines_hash(lines: &[String]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    lines.len().hash(&mut h);
    for l in lines {
        l.hash(&mut h);
    }
    h.finish()
}

fn same_lang(a: &str, b: &str) -> bool {
    let base = |s: &str| s.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    base(a) == base(b)
}

/// Languages Google romanizes (`ROMANIZATION_LANGUAGES`).
const ROMANIZATION_LANGUAGES: &[&str] = &["ja", "ko", "zh", "ru", "hi", "ar", "th", "el", "he", "bn", "ta", "te", "ml", "kn", "gu", "pa", "si", "my", "ka", "km", "lo", "uk", "bg", "sr", "fa", "ur"];

/// `resolveRomanizationLanguage`: the lyrics' language if Google romanizes it, else
/// the script most lines are written in.
fn romanization_language(lang: Option<&str>, lines: &[&str]) -> String {
    if let Some(l) = lang.filter(|l| ROMANIZATION_LANGUAGES.iter().any(|r| same_lang(l, r))) {
        return l.to_owned();
    }
    let mut tally: Vec<(&str, usize)> = Vec::new();
    for l in lines {
        if let Some(d) = script_language(l) {
            match tally.iter_mut().find(|(k, _)| *k == d) {
                Some((_, n)) => *n += 1,
                None => tally.push((d, 1)),
            }
        }
    }
    tally.into_iter().max_by_key(|(_, n)| *n).map_or("auto".to_owned(), |(k, _)| k.to_owned())
}

/// `detectNonLatinLanguage`: the language a script points to, in the same order.
#[allow(clippy::single_range_in_vec_init)]
pub fn script_language(s: &str) -> Option<&'static str> {
    let has = |r: &[std::ops::RangeInclusive<u32>]| s.chars().any(|c| r.iter().any(|r| r.contains(&(c as u32))));
    let table: &[(&[std::ops::RangeInclusive<u32>], &str)] = &[
        (&[0x3040..=0x309F, 0x30A0..=0x30FF, 0x31F0..=0x31FF, 0xFF66..=0xFF9F], "ja"),
        (&[0xAC00..=0xD7AF, 0x1100..=0x11FF, 0x3130..=0x318F], "ko"),
        (&[0x4E00..=0x9FFF, 0x3400..=0x4DBF, 0xF900..=0xFAFF, 0x20000..=0x2A6DF], "zh"),
        (&[0x0400..=0x04FF, 0x0500..=0x052F], "ru"),
        (&[0x0900..=0x097F], "hi"),
        (&[0x0600..=0x06FF, 0x0750..=0x077F], "ar"),
        (&[0x0E00..=0x0E7F], "th"),
        (&[0x0370..=0x03FF], "el"),
        (&[0x0590..=0x05FF], "he"),
        (&[0x0980..=0x09FF], "bn"),
        (&[0x0B80..=0x0BFF], "ta"),
        (&[0x0C00..=0x0C7F], "te"),
        (&[0x0D00..=0x0D7F], "ml"),
        (&[0x0C80..=0x0CFF], "kn"),
        (&[0x0A80..=0x0AFF], "gu"),
        (&[0x0A00..=0x0A7F], "pa"),
        (&[0x0D80..=0x0DFF], "si"),
        (&[0x1000..=0x109F], "my"),
        (&[0x10A0..=0x10FF], "ka"),
        (&[0x1780..=0x17FF], "km"),
        (&[0x0E80..=0x0EFF], "lo"),
    ];
    table.iter().find(|(r, _)| has(r)).map(|(_, l)| *l)
}

/// Whether a line has letters outside the Latin script (kana, hangul, Cyrillic, ...).
pub fn non_latin(s: &str) -> bool {
    s.chars().any(|c| c.is_alphabetic() && !matches!(c as u32, 0..=0x024F | 0x1E00..=0x1EFF | 0x2C60..=0x2C7F | 0xA720..=0xA7FF | 0xFF21..=0xFF5A))
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    fn client(name: &str) -> Client {
        let dir = std::env::temp_dir().join(format!("bitchord-translations-test-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        Client { http: reqwest::Client::new(), dir, writes: AtomicU32::new(0) }
    }

    fn extras(lines: &[String]) -> Extras {
        Extras { roman: vec![None; lines.len()], trans: lines.iter().map(|l| Some(format!("{l}!"))).collect(), lines_hash: lines_hash(lines), detected_lang: None }
    }

    fn used_at(path: &Path, secs_ago: u64) {
        let f = std::fs::File::options().write(true).open(path).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(secs_ago)).unwrap();
    }

    #[test]
    fn a_write_lands_whole_and_leaves_no_spare() {
        let c = client("atomic");
        let lines = vec!["la".to_owned()];
        let file = c.dir.join("song.json");
        c.store(&file, &extras(&lines), SystemTime::now());
        // A leftover of a write that never finished goes at the next sweep, once it's old.
        let spare = c.dir.join("old.json.123.4.tmp");
        std::fs::write(&spare, b"half").unwrap();
        used_at(&spare, 10 * 60);
        sweep(&c.dir, SystemTime::now(), CAP);
        let names: Vec<String> = std::fs::read_dir(&c.dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["song.json"]);
        assert_eq!(c.load(&file, lines_hash(&lines), 1, SystemTime::now()).unwrap().trans[0].as_deref(), Some("la!"));
        let _ = std::fs::remove_dir_all(&c.dir);
    }

    #[test]
    fn entries_unused_for_the_ttl_go() {
        let c = client("ttl");
        let lines = vec!["la".to_owned()];
        let (old, fresh) = (c.dir.join("old.json"), c.dir.join("fresh.json"));
        c.store(&old, &extras(&lines), SystemTime::now());
        c.store(&fresh, &extras(&lines), SystemTime::now());
        used_at(&old, TTL + 60);
        used_at(&fresh, TTL - 60);
        sweep(&c.dir, SystemTime::now(), CAP);
        assert!(!old.exists() && fresh.exists());
        // Met on a read before a sweep, an expired one is a miss and is deleted.
        used_at(&fresh, TTL + 60);
        assert!(c.load(&fresh, lines_hash(&lines), 1, SystemTime::now()).is_none());
        assert!(!fresh.exists());
        let _ = std::fs::remove_dir_all(&c.dir);
    }

    #[test]
    fn a_read_keeps_an_entry_from_being_evicted() {
        let c = client("lru");
        let lines = vec!["la".repeat(500)];
        let files: Vec<PathBuf> = ["a", "b", "c"].iter().map(|n| c.dir.join(format!("{n}.json"))).collect();
        for (i, f) in files.iter().enumerate() {
            c.store(f, &extras(&lines), SystemTime::now());
            // Used an hour apart: a first, c last.
            used_at(f, 3600 * (3 - i as u64));
        }
        // Reading a makes it the most recently used.
        assert!(c.load(&files[0], lines_hash(&lines), 1, SystemTime::now()).is_some());
        let one = std::fs::metadata(&files[0]).unwrap().len();
        // Room for two: b, now the least recently used, goes.
        sweep(&c.dir, SystemTime::now(), 2 * one);
        assert!(files[0].exists() && !files[1].exists() && files[2].exists());
        // Room for one: then c.
        sweep(&c.dir, SystemTime::now(), one);
        assert!(files[0].exists() && !files[2].exists());
        let _ = std::fs::remove_dir_all(&c.dir);
    }

    #[test]
    fn writes_trim_the_folder_every_so_often() {
        let c = client("every");
        let lines = vec!["la".to_owned()];
        let stale = c.dir.join("stale.json");
        c.store(&stale, &extras(&lines), SystemTime::now());
        used_at(&stale, TTL + 60);
        for i in 1..SWEEP_EVERY - 1 {
            c.store(&c.dir.join(format!("{i}.json")), &extras(&lines), SystemTime::now());
        }
        assert!(stale.exists());
        c.store(&c.dir.join("last.json"), &extras(&lines), SystemTime::now());
        assert!(!stale.exists());
        let _ = std::fs::remove_dir_all(&c.dir);
    }
}

#[cfg(test)]
mod lines_hash_tests {
    use super::lines_hash;

    #[test]
    fn a_cache_entry_only_matches_the_lines_it_was_made_from() {
        let a = vec!["one".to_owned(), "two".to_owned()];
        let b = vec!["một".to_owned(), "hai".to_owned()];
        assert_eq!(lines_hash(&a), lines_hash(&a.clone()));
        // Same line count, different lyrics (another source for the same song): not the same.
        assert_ne!(lines_hash(&a), lines_hash(&b));
        // Same lyrics with one line moved: not the same either.
        let swapped = vec!["two".to_owned(), "one".to_owned()];
        assert_ne!(lines_hash(&a), lines_hash(&swapped));
    }
}

#[cfg(test)]
mod fallback_tests {
    use super::*;

    fn client(name: &str) -> Client {
        let dir = std::env::temp_dir().join(format!("bitchord-translations-test-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        Client { http: reqwest::Client::new(), dir, writes: AtomicU32::new(0) }
    }

    /// A client whose every request fails at once: a proxy to a port nothing listens
    /// on, which is offline as far as the passes here are concerned.
    fn offline_client(name: &str) -> Client {
        let dir = std::env::temp_dir().join(format!("bitchord-translations-test-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let proxy = reqwest::Proxy::all(format!("http://127.0.0.1:{port}")).unwrap();
        let http = reqwest::Client::builder().proxy(proxy).build().unwrap();
        Client { http, dir, writes: AtomicU32::new(0) }
    }

    #[test]
    fn an_offline_redetection_keeps_what_the_cache_had() {
        // A fallback is set, and the cached entry is from before detected_lang existed
        // with no translations: it's re-asked rather than served, and offline the pass
        // comes back short — the romanization it had isn't lost with it.
        let c = offline_client("offline-redetect");
        std::fs::create_dir_all(&c.dir).unwrap();
        let lines = vec!["さくら".to_owned()];
        let e = Extras { roman: vec![Some("sakura".into())], trans: vec![None], lines_hash: lines_hash(&lines), detected_lang: None };
        c.store(&c.dir.join(format!("{}.json", safe_name("s_en"))), &e, SystemTime::now());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let (used, got) = rt.block_on(c.extras("s", &lines, Some("ja"), "en", Some("ru"), true)).unwrap();
        assert_eq!(used.as_str(), "en");
        assert_eq!(got.roman[0].as_deref(), Some("sakura"));
        assert!(got.trans.iter().all(Option::is_none));
        // And the entry on disk is what it was: a short pass stores nothing.
        assert!(c.load(&c.dir.join(format!("{}.json", safe_name("s_en"))), lines_hash(&lines), 1, SystemTime::now()).is_some());
        let _ = std::fs::remove_dir_all(&c.dir);
    }

    #[test]
    fn unison_reports_when_every_line_skips_translation() {
        let same_lang = serde_json::json!({
            "lines": [
                { "translation": "Hallo", "needsTranslation": false },
                { "translation": "Welt", "needsTranslation": false }
            ]
        });
        let (rows, all_unneeded) = parse_unison_rows(&same_lang, 2).unwrap();
        assert!(all_unneeded);
        assert!(rows.iter().all(|(t, _)| t.is_none()));

        let mixed = serde_json::json!({
            "lines": [
                { "translation": "Hello", "needsTranslation": true },
                { "translation": "Welt", "needsTranslation": false }
            ]
        });
        let (rows, all_unneeded) = parse_unison_rows(&mixed, 2).unwrap();
        assert!(!all_unneeded);
        assert_eq!(rows[0].0.as_deref(), Some("Hello"));
    }

    #[test]
    fn a_fallback_that_fails_keeps_what_the_first_pass_found() {
        let c = client("fallback-fails");
        std::fs::create_dir_all(&c.dir).unwrap();
        let lines = vec!["Привет".to_owned(), "Hello".to_owned()];
        let store = |lang: &str, roman: Option<&str>, trans: Option<&str>| {
            let e = Extras { roman: vec![roman.map(Into::into), None], trans: vec![None, trans.map(Into::into)], lines_hash: lines_hash(&lines), detected_lang: Some("ru".into()) };
            c.store(&c.dir.join(format!("{}.json", safe_name(&format!("s_{lang}")))), &e, SystemTime::now());
        };
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let ask = || rt.block_on(c.extras("s", &lines, Some("ru"), "ru", Some("en"), true)).unwrap();

        store("ru", Some("Privet"), Some("Привет"));
        store("en", None, None);
        let (used, got) = ask();
        assert_eq!((used.as_str(), got.roman[0].as_deref(), got.trans[1].as_deref()), ("ru", Some("Privet"), Some("Привет")));

        store("en", None, Some("Hi"));
        let (used, got) = ask();
        assert_eq!((used.as_str(), got.roman[0].as_deref(), got.trans[1].as_deref()), ("en", Some("Privet"), Some("Hi")));
        let _ = std::fs::remove_dir_all(&c.dir);
    }

    #[test]
    fn a_few_leftover_lines_dont_say_what_the_song_is_in() {
        // An English song put into German, two lines left that read the same in both.
        assert!(!speaks_for_song(2, 30));
        assert!(!speaks_for_song(15, 30));
        // A German song with an English line or two, or Unison not answering at all.
        assert!(speaks_for_song(28, 30));
        assert!(speaks_for_song(1, 1));
    }

    #[test]
    fn google_translate_returns_detected_source_language() {
        let resp = serde_json::json!([
            [["Ich liebe dich\n\n;\n\nUnd du"]],
            null,
            "de"
        ]);
        let (out, detected) = parse_google_translate(&resp, 2).unwrap();
        assert_eq!(out, [Some("Ich liebe dich".to_owned()), Some("Und du".to_owned())]);
        assert_eq!(detected.as_deref(), Some("de"));

        let auto = serde_json::json!([[["Hello"]], null, "auto"]);
        let (_, detected) = parse_google_translate(&auto, 1).unwrap();
        assert_eq!(detected, None);
    }
}
