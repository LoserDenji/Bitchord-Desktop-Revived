//! What you listen to, kept on this computer: the songs you skip, the ones you've asked
//! out of recommendations, and your liked songs. The plays themselves live in the
//! listening history (`history.rs`'s SQLite store, recorded there as they play); the
//! queries Home's local rows and the recommendation rows ask of are worked out here,
//! over that store — the port of Mochy's listening history (its `event` table and
//! `ListeningSignals`), which the fork first kept as JSON and now shares with the Recap.
//!
//! A store's own file (`listening/<scope>.json`) is the signals only: what's banned,
//! blocked, liked, seeded and what autoplay last served. A store from before the
//! history moved to SQLite still carries its plays, which are imported into it once
//! (see `pending_import`).

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use crate::model::Track;

// Each occupied path has one writer, and holds its latest requested snapshot.
static PENDING: LazyLock<Mutex<HashMap<PathBuf, Arc<Vec<u8>>>>> = LazyLock::new(Default::default);

/// One song played, as the history keeps it: what played, when it started, and how much
/// of it actually did. `history.rs` records the plays; this shape is what its rows read
/// back as, for the queries below.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Event {
    pub track: Track,
    /// Unix seconds, when the song started playing.
    pub at: u64,
    /// Seconds of it that played (pauses don't count).
    pub played: u32,
}

/// A song moved on from in its first half a minute, as the history keeps it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Skip {
    pub song: String,
    pub artists: Vec<String>,
    pub at: u64,
}

/// The fork's own recommendation signals, kept per account in the data dir's
/// `listening/`, and one for signed-out listening, written off the UI thread the way
/// `HomeCache` is. The plays and skips themselves are the history's (`history.rs`).
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Listening {
    /// Plays and skips from before the history moved to SQLite, imported into it once
    /// (the file's own part in that is keeping them until the import runs).
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    pub events: VecDeque<Event>,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    pub skips: VecDeque<Skip>,
    /// Songs named "Not recommended" from a song's menu; they never come back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub banned: Vec<String>,
    /// Artists blocked from a song's menu, lowercased, beside the skip-derived ones:
    /// nothing of theirs grows a row or lines a radio up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<String>,
    /// Liked songs, newest first (the taste counts only the newest fifty).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub liked: Vec<Track>,
    /// Whether this account's history and likes were pulled in once, on its first
    /// sign-in here — the store is the account's own, so a different one seeds its
    /// own store, never blocked by this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seeded: bool,
    /// What autoplay last served, newest last, kept so fresh recommendations don't
    /// hand the same songs straight back. A played one leaves by becoming heard, a
    /// skipped one by its skip; the rest age out of the cap.
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    pub recent_reco: VecDeque<String>,
    /// Plays and skips since Home's recommendation rows were last rebuilt; crossing
    /// either threshold refreshes them (see `refresh_due`).
    #[serde(skip)]
    plays_since_refresh: u32,
    #[serde(skip)]
    skips_since_refresh: u32,
    /// The history read for the queries (it's in WAL mode, so the writer never waits
    /// on it). None while there's no history file yet.
    #[serde(skip)]
    db: Option<rusqlite::Connection>,
    /// Whose plays the queries read: the signed-in account's history key, None signed
    /// out — the same account the plays themselves are written under.
    #[serde(skip)]
    account: Option<String>,
    /// Where the history lives, for the import and the seeding.
    #[serde(skip)]
    dir: Option<PathBuf>,
}

/// A skip older than this is forgotten.
const SKIP_DAYS: u64 = 14;

/// The skip test, as Mochy's `onTrackLeft` runs it: a song dropped in its first
/// half and half a minute. Queued but never heard (<0.3 s), and anything too short
/// to say something about (a jingle), count for neither a skip nor a play.
fn noted(listened: f32, duration: Option<u32>) -> Option<bool> {
    if listened < 0.3 {
        return None;
    }
    let Some(d) = duration else { return Some(listened < 30.0) };
    if d < 40 {
        return None;
    }
    Some(listened < 30.0 && listened < d as f32 / 2.0)
}

impl Listening {
    /// A song stopped being current after `listened` seconds of actual playing. The
    /// history (`history.rs`) notes the play itself; this only keeps Home's
    /// recommendation rows knowing one came in.
    pub fn note_left(&mut self, track: Track, _started_at: u64, listened: f32) {
        match noted(listened, track.duration) {
            Some(true) => self.skips_since_refresh += 1,
            Some(false) => self.plays_since_refresh += 1,
            None => {}
        }
    }

    /// Whose plays the queries read (the same account `history.rs` writes under);
    /// None signed out.
    pub fn set_account(&mut self, dir: &Path, account: Option<String>) {
        if self.account != account || self.db.is_none() {
            self.account = account;
            self.db = crate::history::open_read(dir).ok().flatten();
        }
    }

    /// The plays of the listening's account, from `since_ms` on (0 for all of them),
    /// oldest first. Nothing while there's no history file yet.
    fn plays_since(&self, since_ms: i64) -> Vec<Event> {
        let mut out = Vec::new();
        let Some(db) = &self.db else { return out };
        let Ok(mut q) = db.prepare(
            "SELECT p.song_id, s.title, s.album_id, s.album, coalesce(p.length_ms, s.length_ms), s.art,
                    p.started_ms, p.heard_ms, p.ended
             FROM plays p JOIN songs s ON s.id = p.song_id
             WHERE p.started_ms >= ?1 AND p.account IS ?2
             ORDER BY p.started_ms, p.id",
        ) else {
            return out;
        };
        let rows = q.query_map(rusqlite::params![since_ms, self.account], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<i64>>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, i64>(6)?, r.get::<_, i64>(7)?, r.get::<_, String>(8)?))
        });
        if let Ok(rows) = rows {
            for row in rows.flatten() {
                // Only what the fork's own events were (see `noted`): a song heard out
                // past half a minute, and one too short to say anything about never.
                let (id, title, album_id, album, length, art, started, heard, ended) = row;
                let heard_ms = heard.max(0) as u64;
                let length_ms = length.filter(|l| *l > 0).map(|l| l as u64);
                if ended == "open" || noted(heard_ms as f32 / 1000.0, length_ms.map(|l| (l / 1000) as u32)) != Some(false) {
                    continue;
                }
                let artists = song_artists(db, &id);
                let track = track_of(id, title, artists, album_id, album, length, art);
                out.push(Event { track, at: (started / 1000).max(0) as u64, played: (heard_ms / 1000) as u32 });
            }
        }
        out
    }

    /// The last `days` of the account's plays (oldest first); `days` of 0 is all of
    /// them. The taste's decay and heard set read the same window.
    pub fn recent_plays(&self, days: u64) -> Vec<Event> {
        let since = if days == 0 { 0 } else { crate::unix_ms() as i64 - (days * 86_400_000) as i64 };
        self.plays_since(since)
    }

    /// The recent skips of the listening's account, as Mochy's `onTrackLeft` ruled them:
    /// a song moved on from in its first half and half a minute.
    fn skips(&self) -> Vec<Skip> {
        let mut out = Vec::new();
        let Some(db) = &self.db else { return out };
        let since = crate::unix_ms() as i64 - (SKIP_DAYS * 86_400_000) as i64;
        let Ok(mut q) = db.prepare(
            "SELECT p.song_id, p.started_ms, p.heard_ms, coalesce(p.length_ms, s.length_ms), p.ended
             FROM plays p JOIN songs s ON s.id = p.song_id
             WHERE p.ended = 'changed' AND p.heard_ms < 30000 AND p.started_ms >= ?1 AND p.account IS ?2
             ORDER BY p.started_ms, p.id",
        ) else {
            return out;
        };
        let rows = q.query_map(rusqlite::params![since, self.account], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, Option<i64>>(3)?, r.get::<_, String>(4)?)));
        if let Ok(rows) = rows {
            for (id, started, heard, length, _ended) in rows.flatten() {
                let length_ms = length.filter(|l| *l > 0).map(|l| l as u64);
                if noted(heard.max(0) as u64 as f32 / 1000.0, length_ms.map(|l| (l / 1000) as u32)) != Some(true) {
                    continue;
                }
                let artists = song_artists(db, &id);
                out.push(Skip { song: id, artists: artists.into_iter().map(|a| a.name).collect(), at: (started / 1000).max(0) as u64 });
            }
        }
        out
    }

    /// A song was named "Not recommended": it and its skips leave.
    pub fn ban(&mut self, id: &str) {
        if !self.banned.iter().any(|b| b == id) {
            self.banned.push(id.to_owned());
        }
        self.skips.retain(|s| s.song != id);
        self.events.retain(|e| e.track.id != id);
    }

    /// An artist was blocked from a song's menu: whatever they're on sits out of
    /// recommendations until the block is taken back. The skips of theirs still
    /// stand — a block isn't a clean slate, the way Mochy's `BlockedArtists` sits
    /// beside its skip-derived rulings.
    pub fn block_artist(&mut self, name: &str) {
        let name = name.to_lowercase();
        if name.is_empty() || self.blocked.iter().any(|b| *b == name) {
            return;
        }
        self.blocked.push(name);
    }

    /// A block taken back (the toast's Undo). Skip-derived rulings stay theirs.
    pub fn unblock_artist(&mut self, name: &str) {
        let name = name.to_lowercase();
        self.blocked.retain(|b| *b != name);
    }

    /// An unlike takes the song out of the likes the taste reads.
    pub fn unliked(&mut self, id: &str) {
        self.liked.retain(|t| t.id != id);
    }

    /// A like counts newest first.
    pub fn liked(&mut self, t: Track) {
        self.liked.retain(|old| old.id != t.id);
        self.liked.insert(0, t);
        self.liked.truncate(50);
    }

    /// The songs to keep out of recommendations: named ones, and the recently skipped.
    pub fn avoid_songs(&self) -> Vec<String> {
        let mut out = self.banned.clone();
        for s in self.skips() {
            if !out.contains(&s.song) {
                out.push(s.song);
            }
        }
        out
    }

    /// Artists kept out of recommendations: the ones blocked from a song's menu, and
    /// three or more recent skips each.
    pub fn avoid_artists(&self) -> Vec<String> {
        let mut out = self.blocked.clone();
        let mut counts: std::collections::HashMap<String, u32> = Default::default();
        for s in self.skips() {
            for a in &s.artists {
                *counts.entry(a.to_lowercase()).or_default() += 1;
            }
        }
        for (artist, n) in counts {
            if n >= 3 && !out.iter().any(|b| *b == artist) {
                out.push(artist);
            }
        }
        out
    }

    /// The most played songs in the last `days`, by seconds listened; `offset`
    /// skips the very top, so "Keep listening" doesn't repeat Most played's head.
    pub fn most_played(&self, days: u64, offset: usize, limit: usize) -> Vec<Track> {
        // Seconds listened is the weight: the way Mochy's play-count query sums playTime.
        let plays = self.recent_plays(days);
        let mut sums: Vec<(&Track, u64)> = Default::default();
        let mut by_id: std::collections::HashMap<&str, usize> = Default::default();
        for e in &plays {
            let i = *by_id.entry(e.track.id.as_str()).or_insert(sums.len());
            if i == sums.len() {
                sums.push((&e.track, e.played as u64));
            } else {
                sums[i].1 += e.played as u64;
            }
        }
        sums.sort_by(|a, b| b.1.cmp(&a.1));
        sums.into_iter().skip(offset).take(limit).map(|(t, _)| t.clone()).collect()
    }

    /// The artists of what played in the last `days`, by seconds listened, with
    /// each artist's own share.
    pub fn top_artists(&self, days: u64, limit: usize) -> Vec<(crate::model::Link, u64)> {
        let mut sums: std::collections::HashMap<String, (crate::model::Link, u64)> = Default::default();
        for e in self.recent_plays(days) {
            if let Some(a) = e.track.artists.iter().find(|a| a.id.is_some()) {
                let slot = sums.entry(a.id.clone().unwrap_or_default()).or_insert((a.clone(), 0));
                slot.1 += e.played as u64;
            }
        }
        let mut out: Vec<_> = sums.into_values().collect();
        out.sort_by(|a, b| b.1.cmp(&a.1));
        out.into_iter().take(limit).collect()
    }

    /// The albums of what played in the last `days`, by seconds listened, a cover
    /// off one of their songs; `offset` skips the very top, as the songs' do.
    pub fn most_played_albums(&self, days: u64, offset: usize, limit: usize) -> Vec<(crate::model::Link, Vec<crate::model::Thumb>)> {
        let plays = self.recent_plays(days);
        let mut sums: Vec<(crate::model::Link, u64, Vec<crate::model::Thumb>)> = Default::default();
        let mut by_id: std::collections::HashMap<&str, usize> = Default::default();
        for e in &plays {
            let Some(album) = e.track.album.as_ref().filter(|a| a.id.is_some()) else { continue };
            let i = *by_id.entry(album.id.as_deref().unwrap_or_default()).or_insert(sums.len());
            if i == sums.len() {
                sums.push((album.clone(), e.played as u64, e.track.thumbs.clone()));
            } else {
                sums[i].1 += e.played as u64;
            }
        }
        sums.sort_by(|a, b| b.1.cmp(&a.1));
        sums.into_iter().skip(offset).take(limit).map(|(a, _, t)| (a, t)).collect()
    }

    /// Old favourites drifted from: what you played a lot of before the last month
    /// is five times what you've played of it since. Mochy's forgotten-favourites query.
    pub fn forgotten_favorites(&self) -> Vec<Track> {
        let month_ago = crate::unix_secs() - 30 * 86_400;
        let plays = self.recent_plays(0);
        let mut old: std::collections::HashMap<&str, u64> = Default::default();
        let mut recent: std::collections::HashMap<&str, u64> = Default::default();
        let mut song: std::collections::HashMap<&str, &Track> = Default::default();
        for e in &plays {
            song.entry(e.track.id.as_str()).or_insert(&e.track);
            let slot = if e.at < month_ago { &mut old } else { &mut recent };
            *slot.entry(e.track.id.as_str()).or_default() += e.played as u64;
        }
        let mut out: Vec<Track> = old
            .into_iter()
            .filter(|(id, before)| 0.2 * *before as f64 > recent.get(id).copied().unwrap_or(0) as f64)
            .filter_map(|(id, _)| song.get(id).map(|t| (*t).clone()))
            .collect();
        out.truncate(100);
        out
    }

    /// The last songs played, each once, newest first.
    pub fn recently_played(&self, limit: usize) -> Vec<Track> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for e in self.recent_plays(0).into_iter().rev() {
            if seen.insert(e.track.id.clone()) {
                out.push(e.track.clone());
                if out.len() == limit {
                    break;
                }
            }
        }
        out
    }

    /// Whether Home's rows grew stale behind the listener: two skips or four plays
    /// since they were last asked for.
    pub fn refresh_due(&self) -> bool {
        self.skips_since_refresh >= 2 || self.plays_since_refresh >= 4
    }

    pub fn mark_refreshed(&mut self) {
        self.plays_since_refresh = 0;
        self.skips_since_refresh = 0;
    }

    /// What autoplay just served: each sits out of recommendations a while (see
    /// `recent_reco`), so the queue and Home's rows don't hand back what the last
    /// one just did. Not one per user-started radio — the listener chose to hear it.
    pub fn note_reco(&mut self, tracks: &[Track]) {
        let fresh: Vec<String> = tracks.iter().map(|t| t.id.clone()).filter(|id| !self.recent_reco.contains(id)).collect();
        self.recent_reco.extend(fresh);
        while self.recent_reco.len() > MAX_RECENT_RECO {
            self.recent_reco.pop_front();
        }
    }

    /// First run with an account: history stands in for events (a play each, spread
    /// back over the window so decay reads them as recent), likes come newest first.
    pub fn seed_from(&mut self, history: Vec<Track>, liked: Vec<Track>) {
        if self.seeded {
            return;
        }
        let at = crate::unix_secs() - 1;
        let (dir, account) = (self.dir.clone(), self.account.clone());
        let mut rows = Vec::new();
        for (i, t) in history.into_iter().enumerate() {
            // One event each: the list only names songs, not how often they played.
            let played = t.duration.unwrap_or(180) as u64;
            rows.push(crate::history::ImportRow { started_ms: (at - i as u64 * 60) * 1000, heard_ms: played * 1000, ended: crate::history::End::Done, song: crate::history::Song::of(&t), account: account.clone() });
        }
        if let Some(dir) = dir.filter(|_| !rows.is_empty()) {
            let _ = crate::history::import(&dir, &rows);
        }
        self.liked = liked.into_iter().take(50).collect();
        self.seeded = true;
    }

    /// Plays and skips from before the history moved to SQLite, as rows to import into
    /// it under `account`: once imported (see `clear_imported`) the file never carries
    /// them again.
    pub fn pending_import(&self, account: Option<&str>) -> Vec<crate::history::ImportRow> {
        let mut rows: Vec<crate::history::ImportRow> = self
            .events
            .iter()
            .map(|e| crate::history::ImportRow {
                started_ms: e.at * 1000,
                heard_ms: e.played as u64 * 1000,
                ended: crate::history::End::Done,
                song: crate::history::Song::of(&e.track),
                account: account.map(str::to_owned),
            })
            .collect();
        rows.extend(self.skips.iter().map(|s| crate::history::ImportRow {
            // How much of it was heard isn't in the old store; a skip was moved on
            // from within half a minute, and that's what the history reads it as.
            started_ms: s.at * 1000,
            heard_ms: 0,
            ended: crate::history::End::Changed,
            song: crate::history::Song {
                id: s.song.clone(),
                title: String::new(),
                artists: s.artists.iter().map(|name| (None, name.clone())).collect(),
                album: None,
                length_ms: None,
                art: None,
            },
            account: account.map(str::to_owned),
        }));
        rows
    }

    /// The import landed: the old plays and skips leave the file, and the signals
    /// it keeps are what's left.
    pub fn clear_imported(&mut self) {
        self.events.clear();
        self.skips.clear();
    }

    /// Read the store for `account` from the data dir; missing or unreadable is an
    /// empty one (a fresh install, or an older version's file that didn't parse).
    pub fn load(dir: &Path, account: Option<&str>) -> Self {
        let path = file(dir, account);
        let pending = PENDING.lock().unwrap().get(&path).cloned();
        let mut l: Self = if let Some(json) = pending {
            serde_json::from_slice(&json).unwrap_or_default()
        } else {
            take_over(dir, account);
            std::fs::read(path)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default()
        };
        l.dir = Some(dir.to_owned());
        l
    }

    /// Write it off the UI thread: a later write always lands, and a half-written
    /// file never shows (the `HomeCache::store` dance).
    pub fn store(&self, dir: &Path, account: Option<&str>) {
        let path = file(dir, account);
        let json = Arc::new(serde_json::to_vec(self).unwrap_or_default());
        if PENDING.lock().unwrap().insert(path.clone(), json.clone()).is_some() {
            return;
        }
        std::thread::spawn(move || {
            let _ = std::fs::create_dir_all(path.parent().unwrap());
            let tmp = path.with_extension("json.tmp");
            let mut current = json;
            loop {
                if let Err(e) = std::fs::write(&tmp, current.as_slice()).and_then(|_| std::fs::rename(&tmp, &path)) {
                    log::warn!("couldn't save listening history: {e}");
                }
                let mut pending = PENDING.lock().unwrap();
                if Arc::ptr_eq(&current, &pending[&path]) {
                    pending.remove(&path);
                    break;
                }
                current = pending[&path].clone();
            }
        });
    }
}

/// How long what autoplay served stays out of recommendations; a radio asks far
/// less often than it plays through its picks, so a handful of landings covers it.
const MAX_RECENT_RECO: usize = 60;

/// A history song's artists, in their order.
fn song_artists(db: &rusqlite::Connection, id: &str) -> Vec<crate::model::Link> {
    let mut out = Vec::new();
    let Ok(mut q) = db.prepare("SELECT artist_id, name FROM song_artists WHERE song_id = ?1 ORDER BY pos") else {
        return out;
    };
    if let Ok(rows) = q.query_map([id], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?))) {
        for (id, name) in rows.flatten() {
            out.push(crate::model::Link { name, id });
        }
    }
    out
}

/// A history row's song, as the rows and cards read it.
fn track_of(id: String, title: String, artists: Vec<crate::model::Link>, album_id: Option<String>, album: Option<String>, length: Option<i64>, art: Option<String>) -> Track {
    Track {
        thumbs: art.into_iter().map(|url| crate::model::Thumb { url, width: 544, height: 544 }).collect(),
        album: album.map(|name| crate::model::Link { name, id: album_id }),
        duration: length.filter(|l| *l > 0).map(|l| (l / 1000) as u32),
        ..Track { id, title, artists, ..Default::default() }
    }
}

/// Where the stores live: one per signed-in account, named for the one-way key of
/// its session's SAPISID cookie (`webmusic::Session::scope_key`), and one for
/// signed-out listening beside them. What was listened to as one account is that
/// account's taste, so switching accounts switches the store the rows grow from,
/// and signing out leaves the machine's own.
const DIR: &str = "listening";
/// What a version before per-account stores kept: every account's listening in one
/// flat file, which the first scope to load with none of its own takes over — so a
/// listener's existing history isn't lost to the change.
const PRE_ACCOUNT: &str = "listening.json";

/// The store's own file: the account's key names it, and signed-out listening has
/// `out` beside the accounts'. An unusable key (empty, say) falls in with
/// signed-out rather than naming a file after nothing.
fn file(dir: &Path, account: Option<&str>) -> PathBuf {
    let name = match account {
        Some(key) if !key.is_empty() => format!("{key}.json"),
        _ => "out.json".to_owned(),
    };
    dir.join(DIR).join(name)
}

/// The flat store from before the accounts had their own, moved to where `account`'s
/// belongs — once: it's gone afterwards, so every later scope, signed-out included,
/// starts a store of its own.
fn take_over(dir: &Path, account: Option<&str>) {
    let (old, new) = (dir.join(PRE_ACCOUNT), file(dir, account));
    if old.exists()
        && !new.exists()
        && let Some(parent) = new.parent()
    {
        let _ = std::fs::create_dir_all(parent).and_then(|_| std::fs::rename(&old, &new));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Link;

    fn song(id: &str, artist: &str, duration: Option<u32>) -> Track {
        Track { id: id.into(), title: id.into(), artists: vec![Link { name: artist.into(), id: Some(artist.into()) }], duration, thumbs: vec![], ..Default::default() }
    }

    fn at(days_ago: f64) -> u64 {
        crate::unix_secs() - (days_ago * 86_400.0) as u64
    }

    /// A listening over its own history file, with `rows` noted as the plays.
    fn listening(dir: &std::path::Path, rows: &[(Track, u64, u32, crate::history::End)]) -> Listening {
        let db = crate::history::open_for_tests(dir);
        for (t, started, played, ended) in rows {
            let id = t.id.clone();
            db.execute(
                "INSERT INTO songs (id, title, album_id, album, length_ms, art) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![t.id, t.title, t.album.as_ref().and_then(|a| a.id.as_deref()), t.album.as_ref().map(|a| a.name.as_str()), t.duration.map(|d| d as i64 * 1000), None],
            )
            .unwrap();
            let artists: Vec<(Option<String>, String)> = t.artists.iter().map(|a| (a.id.clone(), a.name.clone())).collect();
            for (pos, (id, name)) in artists.iter().enumerate() {
                db.execute("INSERT INTO song_artists (song_id, pos, artist_id, name) VALUES (?1, ?2, ?3, ?4)", rusqlite::params![t.id, pos as i64, id, name]).unwrap();
            }
            db.execute(
                "INSERT INTO plays (song_id, account, started_ms, utc_offset_min, heard_ms, length_ms, ended) VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6)",
                rusqlite::params![id, "acct", *started as i64 * 1000, *played as i64 * 1000, t.duration.map(|d| d as i64 * 1000), ended.word()],
            )
            .unwrap();
        }
        drop(db);
        let mut l = Listening::load(dir, Some("scope"));
        l.set_account(dir, Some("acct".into()));
        l
    }

    #[test]
    fn most_played_sums_seconds_within_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let rows = vec![
            (song("old", "X", Some(100)), at(40.0), 90, crate::history::End::Done),
            (song("new", "X", Some(100)), at(1.0), 60, crate::history::End::Done),
            (song("new", "X", Some(100)), at(1.0), 60, crate::history::End::Done),
            (song("new", "X", Some(100)), at(1.0), 60, crate::history::End::Done),
            (song("newer", "X", Some(100)), at(1.0), 100, crate::history::End::Done),
        ];
        let l = listening(dir.path(), &rows);
        let ids: Vec<String> = l.most_played(30, 0, 3).into_iter().map(|t| t.id).collect();
        assert_eq!(ids, vec!["new".to_owned(), "newer".to_owned()]);
        // Offset skips the very top: what "Keep listening" wants.
        let ids: Vec<String> = l.most_played(30, 1, 3).into_iter().map(|t| t.id).collect();
        assert_eq!(ids, vec!["newer".to_owned()]);
    }

    #[test]
    fn forgotten_favorites_are_the_drifted_from() {
        let dir = tempfile::tempdir().unwrap();
        let mut rows: Vec<(Track, u64, u32, crate::history::End)> = (0..10).map(|_| (song("fav", "X", Some(100)), at(45.0), 90, crate::history::End::Done)).collect();
        rows.push((song("fav", "X", Some(100)), at(2.0), 30, crate::history::End::Done));
        rows.push((song("current", "X", Some(100)), at(2.0), 90, crate::history::End::Done));
        let l = listening(dir.path(), &rows);
        let ids: Vec<String> = l.forgotten_favorites().into_iter().map(|t| t.id).collect();
        assert_eq!(ids, vec!["fav".to_owned()]);
    }

    #[test]
    fn banning_a_song_takes_its_old_events_and_skips_out_of_the_file() {
        let mut l = Listening::default();
        l.events.push_back(Event { track: song("a", "X", Some(200)), at: at(1.0), played: 90 });
        l.skips.push_back(Skip { song: "a".into(), artists: vec!["X".into()], at: at(0.0) });
        l.ban("a");
        assert!(l.events.is_empty() && l.skips.is_empty() && l.avoid_songs().len() == 1);
    }

    #[test]
    fn a_blocked_artist_sits_out_and_an_unblock_only_takes_the_block_back() {
        let dir = tempfile::tempdir().unwrap();
        // three skips of theirs: the skip-derived ruling, beside a block
        let rows: Vec<(Track, u64, u32, crate::history::End)> = (0..3).map(|i| (song(&format!("s{i}"), "Skip Me", Some(200)), at(0.0), 4, crate::history::End::Changed)).collect();
        let mut l = listening(dir.path(), &rows);
        // the block, whatever the case of the name they're blocked by
        l.block_artist("Skip Me");
        assert_eq!(l.avoid_artists(), vec!["skip me".to_owned()]);
        // taken back: the skips' own ruling stands
        l.unblock_artist("skip me");
        assert_eq!(l.avoid_artists(), vec!["skip me".to_owned()]);
        // and the block itself survives the round trip to disk
        l.unblock_artist("skip me");
        l.block_artist("Again");
        let back: Listening = serde_json::from_slice(&serde_json::to_vec(&l).unwrap()).unwrap();
        assert_eq!(back.blocked, vec!["again".to_owned()]);
        // an empty name blocks no one
        l.block_artist("");
        assert_eq!(l.blocked.len(), 1);
    }

    #[test]
    fn seeding_grows_rows_over_the_history_and_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut l = Listening::load(dir.path(), Some("scope"));
        l.set_account(dir.path(), Some("acct".into()));
        l.seed_from(vec![song("h1", "X", None), song("h2", "X", None)], vec![song("l1", "X", None)]);
        assert!(l.seeded);
        l.set_account(dir.path(), Some("acct".into()));
        assert_eq!(l.most_played(30, 0, 3).len(), 2, "the seeded plays read back");
        // a second seed adds nothing
        l.seed_from(vec![song("h3", "X", None)], vec![]);
        assert_eq!(l.most_played(30, 0, 3).len(), 2);
        assert_eq!(l.liked.len(), 1);
    }

    #[test]
    fn likes_come_newest_first_and_cap_at_fifty() {
        let mut l = Listening::default();
        for i in 0..60 {
            l.liked(song(&format!("l{i}"), "X", None));
        }
        assert_eq!(l.liked.len(), 50);
        assert_eq!(l.liked[0].id, "l59");
        l.liked(song("l59", "X", None)); // again, still once
        l.unliked("l58");
        assert!(!l.liked.iter().any(|t| t.id == "l58"));
    }

    #[test]
    fn what_autoplay_serves_sits_out_of_recommendations_a_while() {
        let mut l = Listening::default();
        l.note_reco(&[song("r1", "X", None), song("r2", "X", None)]);
        l.note_reco(&[song("r2", "X", None), song("r3", "X", None)]); // r2 once only
        assert_eq!(l.recent_reco, vec!["r1".to_owned(), "r2".to_owned(), "r3".to_owned()]);
        for i in 0..70 {
            l.note_reco(&[song(&format!("n{i}"), "X", None)]);
        }
        assert_eq!(l.recent_reco.len(), 60, "the cap holds");
        assert!(!l.recent_reco.contains(&"r1".to_owned()), "the oldest aged out");
        // what a round trip carries
        let back: Listening = serde_json::from_slice(&serde_json::to_vec(&l).unwrap()).unwrap();
        assert_eq!(back.recent_reco.len(), 60);
    }

    #[test]
    fn refresh_crosses_at_two_skips_or_four_plays() {
        let mut l = Listening::default();
        l.note_left(song("a", "X", Some(200)), at(0.0), 4.0);
        l.note_left(song("b", "X", Some(200)), at(0.0), 4.0);
        assert!(l.refresh_due());
        l.mark_refreshed();
        assert!(!l.refresh_due());
        for i in 0..4 {
            l.note_left(song(&format!("p{i}"), "X", Some(200)), at(0.0), 60.0);
        }
        assert!(l.refresh_due());
    }

    #[test]
    fn a_history_song_keeps_its_cover_and_album() {
        let dir = tempfile::tempdir().unwrap();
        let mut t = Track { id: "x".into(), title: "X".into(), artists: vec![], duration: Some(100), ..Default::default() };
        t.album = Some(Link { name: "Album".into(), id: Some("MPRx".into()) });
        let l = listening(dir.path(), &[(t, at(0.0), 100, crate::history::End::Done)]);
        let played = l.recently_played(5);
        assert_eq!(played.len(), 1);
        assert_eq!(played[0].id, "x");
        assert_eq!(played[0].album.as_ref().map(|a| a.name.as_str()), Some("Album"));
        assert_eq!(played[0].duration, Some(100));
    }

    #[test]
    fn rapid_scope_switches_keep_the_latest_snapshot_in_memory_and_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = Listening::default();
        history.seeded = true;
        std::fs::create_dir_all(dir.path().join(DIR)).unwrap();
        std::fs::write(dir.path().join(DIR).join("a.json"), serde_json::to_vec(&history).unwrap()).unwrap();
        std::fs::write(dir.path().join(DIR).join("out.json"), serde_json::to_vec(&Listening::default()).unwrap()).unwrap();
        for _ in 1..=16 {
            history.store(dir.path(), Some("a"));
            assert!(Listening::load(dir.path(), Some("a")).seeded);
            assert!(!Listening::load(dir.path(), None).seeded);
        }
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while PENDING.lock().unwrap().keys().any(|p| p.starts_with(dir.path())) {
            assert!(std::time::Instant::now() < until, "writer did not finish");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(Listening::load(dir.path(), Some("a")).seeded);
    }

    #[test]
    fn each_scope_keeps_its_own_store_and_the_flat_one_is_taken_over_once() {
        let dir = std::env::temp_dir().join(format!("bitchord-listening-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // One store per scope: an account's is its own file, signed-out another.
        assert_eq!(file(&dir, Some("a1b2")), dir.join(DIR).join("a1b2.json"));
        assert_eq!(file(&dir, None), dir.join(DIR).join("out.json"));
        // The flat store from before them is taken over by the first scope with none
        // of its own — here the signed-in account — and by no scope after that.
        let mut l = Listening::default();
        l.banned = vec!["a".into()];
        l.seeded = true;
        std::fs::write(dir.join(PRE_ACCOUNT), serde_json::to_vec(&l).unwrap()).unwrap();
        let a = Listening::load(&dir, Some("a1b2"));
        assert_eq!(a.banned, vec!["a".to_owned()]);
        assert!(!dir.join(PRE_ACCOUNT).exists());
        // A different account, and signed out: each starts empty, not seeded by A's.
        assert!(Listening::load(&dir, Some("c3d4")).banned.is_empty());
        let out = Listening::load(&dir, None);
        assert!(out.banned.is_empty() && !out.seeded);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_plays_import_under_the_account_and_leave_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut l = Listening::default();
        // from before the move: the events and skips are still in the store
        l.events.push_back(Event { track: song("a", "X", Some(200)), at: at(1.0), played: 90 });
        l.skips.push_back(Skip { song: "b".into(), artists: vec!["X".into()], at: at(0.0) });
        let rows = l.pending_import(Some("acct"));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].heard_ms, 90_000);
        assert_eq!(rows[1].heard_ms, 0, "the old store kept no heard time for a skip");
        crate::history::import(dir.path(), &rows).unwrap();
        l.clear_imported();
        assert!(l.pending_import(None).is_empty());

        let mut read = Listening::load(dir.path(), Some("scope"));
        read.set_account(dir.path(), Some("acct".into()));
        assert_eq!(read.recently_played(3).len(), 1, "the imported play reads back");
    }
}
