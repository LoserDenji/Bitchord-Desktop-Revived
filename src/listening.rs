//! What you listen to, kept on this computer: the songs you skip, the ones you've asked
//! out of recommendations, and your liked songs. The plays themselves live in the
//! listening history (`history.rs`'s SQLite store, recorded there as they play); the
//! queries Home's local rows and the recommendation rows ask of are worked out here,
//! over that store — the port of Mochy's listening history (its `event` table and
//! `ListeningSignals`), which the fork first kept as JSON and now shares with the Recap.
//!
//! A store's own signals live in the same SQLite file (`history.db`'s
//! `listening_signals` table, one scope's rows each; the liked songs through its
//! `songs` table), written in place — a few rows is a sub-millisecond WAL write. A
//! store from before the move still carries everything in its `listening/<scope>.json`
//! file: on load its signals are brought over and the file is gone, while its plays
//! wait in a `<scope>.pending.json` until their account is known, then are imported
//! once (see `pending_import`).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::model::Track;
use rusqlite::params;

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

/// The fork's own recommendation signals, kept per account as rows of the listening
/// history's own SQLite store (`listening_signals`), and one set for signed-out
/// listening. The plays and skips themselves are the history's (`history.rs`).
#[derive(Debug, Default)]
pub struct Listening {
    /// Plays and skips from before the history moved to SQLite, imported into it once
    /// (the `.pending.json` keeps them until the import runs).
    pub events: VecDeque<Event>,
    pub skips: VecDeque<Skip>,
    /// Songs named "Not recommended" from a song's menu; they never come back.
    pub banned: Vec<String>,
    /// Artists blocked from a song's menu, lowercased, beside the skip-derived ones:
    /// nothing of theirs grows a row or lines a radio up.
    pub blocked: Vec<String>,
    /// Liked songs, newest first (the taste counts only the newest fifty).
    pub liked: Vec<Track>,
    /// Whether this account's history and likes were pulled in once, on its first
    /// sign-in here — the store is the account's own, so a different one seeds its
    /// own store, never blocked by this.
    pub seeded: bool,
    /// What autoplay last served, newest last, kept so fresh recommendations don't
    /// hand the same songs straight back. A played one leaves by becoming heard, a
    /// skipped one by its skip; the rest age out of the cap.
    pub recent_reco: VecDeque<String>,
    /// Plays and skips since Home's recommendation rows were last rebuilt; crossing
    /// either threshold refreshes them (see `refresh_due`).
    plays_since_refresh: u32,
    skips_since_refresh: u32,
    /// The history's own file, read for the queries and written for the signals (it's
    /// in WAL mode, so the history's writer thread never waits on it). None only when
    /// it couldn't be opened at all.
    db: Option<rusqlite::Connection>,
    /// Whose plays the queries read: the signed-in account's history key, None signed
    /// out — the same account the plays themselves are written under.
    account: Option<String>,
    /// Signed in, and the session hasn't said its key yet: the queries read nothing
    /// until it does, not the signed-out half of the history.
    account_pending: bool,
    /// This store's own key ("" signed out): whose signals are read and written, one
    /// set per signed-in account beside the signed-out one.
    scope: String,
    /// Where the history lives, for the import and the seeding.
    dir: Option<PathBuf>,
    /// The waiting batch's identity: a hash of its plays and skips whole, as the
    /// file that brought them in was read (see `import_key`). Set at the read
    /// itself, so the batch keeps its name through a failed park, changed
    /// signals, a failed removal — the plays are the batch, and they don't
    /// change while they wait.
    batch: Option<u64>,
    /// The recent plays as `recently_played` last answered them, and when: the hero
    /// asks every frame it shows (the greeting card's rows, the deck's last track),
    /// and the query behind it walks the account's whole history — that walk, on the
    /// UI thread, was the first slide's frame drops. A play or skip ending
    /// (`note_left`), a ban, a real account switch (`set_account` — not the same
    /// key said again, which `sync_history` does every frame), a landed seed, or a
    /// history clear (`history_cleared`) drops it.
    recent: Mutex<Option<(Vec<Track>, Instant)>>,
}

/// A store as the JSON version kept it whole: what `load` reads one last time, the
/// shape of the `listening/<scope>.json` files from before the move.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct OldStore {
    pub(crate) events: VecDeque<Event>,
    pub(crate) skips: VecDeque<Skip>,
    pub(crate) banned: Vec<String>,
    pub(crate) blocked: Vec<String>,
    pub(crate) liked: Vec<Track>,
    pub(crate) seeded: bool,
    pub(crate) recent_reco: VecDeque<String>,
}

/// A skip older than this is forgotten.
const SKIP_DAYS: u64 = 14;
/// How long the recent-plays cache stands when nothing has dropped it: the history's
/// own writer thread is a moment behind the note that queued its write, and the
/// expiry is what catches a write landing after its moment.
const RECENT_STALE: Duration = Duration::from_secs(4);
/// How many distinct recent plays the cache holds — past every asker's limit (the
/// hero's 8, the recommendations' 20), short of the whole history.
const RECENT_CACHED: usize = 32;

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
    /// A store over its own history file, for tests: `rows` are noted as plays
    /// (song, when it started, seconds heard, and how it ended — the word the
    /// history writes, "done"/"changed"/…). What `note_left` used to record.
    #[cfg(test)]
    pub(crate) fn with_plays(dir: &Path, rows: &[(Track, u64, u32, &str)]) -> Self {
        let db = crate::history::open_for_tests(dir);
        for (t, started, played, ended) in rows {
            crate::history::upsert_song(&db, &crate::history::Song::of(t)).unwrap();
            db.execute(
                "INSERT INTO plays (song_id, account, started_ms, utc_offset_min, heard_ms, length_ms, ended) VALUES (?1, 'acct', ?2, 0, ?3, ?4, ?5)",
                params![t.id, *started as i64 * 1000, *played as i64 * 1000, t.duration.map(|d| d as i64 * 1000), ended],
            )
            .unwrap();
        }
        drop(db);
        let mut l = Self::load(dir, Some("scope"));
        l.set_account(Some("acct".into()), false);
        l
    }

    /// A song stopped being current after `listened` seconds of actual playing. The
    /// history (`history.rs`) notes the play itself; this only keeps Home's
    /// recommendation rows knowing one came in.
    pub fn note_left(&mut self, track: Track, _started_at: u64, listened: f32) {
        match noted(listened, track.duration) {
            Some(true) => self.skips_since_refresh += 1,
            Some(false) => self.plays_since_refresh += 1,
            None => {}
        }
        // The play on its way into the history moves the recent plays the hero asks
        // for; the next ask rebuilds them rather than serving the last lot.
        *self.recent.lock().unwrap() = None;
    }

    /// Whose plays the queries read (the same account `history.rs` writes under);
    /// None signed out. `pending`: signed in and the key not said yet — nothing reads
    /// until it is.
    pub fn set_account(&mut self, account: Option<String>, pending: bool) {
        // The recent-plays cache drops only on a real switch — a different key, or
        // the key arriving after its pending wait. `sync_history` says the same
        // account every frame, and a clear there would leave the hero's per-frame
        // ask walking the whole history again: the exact walk the cache stands
        // against.
        if self.account != account || self.account_pending != pending {
            *self.recent.lock().unwrap() = None;
        }
        self.account = account;
        self.account_pending = pending;
    }

    /// The history the cache answered from is gone — cleared from Settings: the
    /// rows that rebuild right after must read an empty history, never the cache
    /// that still holds the one that was cleared.
    pub fn history_cleared(&mut self) {
        *self.recent.lock().unwrap() = None;
    }

    /// The plays of the listening's account, from `since_ms` on (0 for all of them),
    /// oldest first. Nothing while there's no history file yet.
    fn plays_since(&self, since_ms: i64) -> Vec<Event> {
        let mut out = Vec::new();
        if self.account_pending {
            return out;
        }
        let Some(db) = &self.db else { return out };
        let Ok(mut q) = db.prepare(
            "SELECT p.song_id, s.title, s.album_id, s.album, coalesce(p.length_ms, s.length_ms), s.art,
                    p.started_ms, p.heard_ms, p.ended, s.flags
             FROM plays p JOIN songs s ON s.id = p.song_id
             WHERE p.started_ms >= ?1 AND p.account IS ?2
             ORDER BY p.started_ms, p.id",
        ) else {
            return out;
        };
        let rows = q.query_map(rusqlite::params![since_ms, self.account], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<i64>>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, i64>(6)?, r.get::<_, i64>(7)?, r.get::<_, String>(8)?, r.get::<_, i64>(9)?))
        });
        if let Ok(rows) = rows {
            for row in rows.flatten() {
                // Only what the fork's own events were (see `noted`): a song heard out
                // past half a minute, and one too short to say anything about never.
                // A banned one never shows (the old store's ban took its events out;
                // its history stays, for the Recap).
                let (id, title, album_id, album, length, art, started, heard, ended, flags) = row;
                if self.banned.iter().any(|b| b == &id) {
                    continue;
                }
                let heard_ms = heard.max(0) as u64;
                let length_ms = length.filter(|l| *l > 0).map(|l| l as u64);
                if ended == "open" || noted(heard_ms as f32 / 1000.0, length_ms.map(|l| (l / 1000) as u32)) != Some(false) {
                    continue;
                }
                let artists = song_artists(db, &id);
                let track = track_of(id, title, artists, album_id, album, length, art, flags);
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
        if self.account_pending {
            return out;
        }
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
                if self.banned.iter().any(|b| b == &id) {
                    continue;
                }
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
        // A banned song sits out of the recent plays the cache answered with.
        *self.recent.lock().unwrap() = None;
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
        // The cache answers while it stands: the hero asks for this every frame it
        // shows, and the query behind it walks the account's whole history — on the
        // UI thread, that walk was the first slide's frame drops.
        if limit <= RECENT_CACHED {
            let recent = self.recent.lock().unwrap();
            if let Some((tracks, at)) = recent.as_ref()
                && at.elapsed() < RECENT_STALE
            {
                return tracks.iter().take(limit).cloned().collect();
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for e in self.recent_plays(0).into_iter().rev() {
            if seen.insert(e.track.id.clone()) {
                out.push(e.track.clone());
                if out.len() == limit.max(RECENT_CACHED) {
                    break;
                }
            }
        }
        if limit <= RECENT_CACHED {
            *self.recent.lock().unwrap() = Some((out.clone(), Instant::now()));
        }
        out.into_iter().take(limit).collect()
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
    /// `note`: the setting is on, so the plays may be kept at all. Seeding stays
    /// retryable until its import has landed.
    pub fn seed_from(&mut self, note: bool, history: Vec<Track>, liked: Vec<Track>) {
        if self.seeded {
            return;
        }
        let at = crate::unix_secs() - 1;
        let (dir, account, scope) = (self.dir.clone(), self.account.clone(), self.scope.clone());
        let mut rows = Vec::new();
        for (i, t) in history.into_iter().enumerate() {
            // One event each: the list only names songs, not how often they played.
            let played = t.duration.unwrap_or(180) as u64;
            rows.push(crate::history::ImportRow { started_ms: (at - i as u64 * 60) * 1000, heard_ms: played * 1000, ended: crate::history::End::Done, song: crate::history::Song::of(&t), account: account.clone() });
        }
        let done = |l: &mut Self, liked: Vec<Track>| {
            l.liked = liked.into_iter().take(50).collect();
            l.seeded = true;
        };
        if !note || !crate::backend::reports_plays() {
            // The setting is off, or this is a background instance that reports no
            // plays (see `reports_plays`): no plays are kept, and the likes alone
            // are the taste.
            done(self, liked);
        } else if rows.is_empty() {
            done(self, liked);
        } else if let Some(dir) = dir {
            match crate::history::import(&dir, &format!("seed:{scope}"), &rows) {
                // Landed — or there was nothing to land; either way this account's
                // seeding is over.
                Ok(_) => {
                    // The seeded plays are the history's newest now, and the caller
                    // rebuilds Home's rows straight after: the cache — still
                    // answering from the plays before the seed — must not feed
                    // that rebuild.
                    *self.recent.lock().unwrap() = None;
                    done(self, liked);
                }
                // Untried until the ask comes round again (a launch or a Home load).
                Err(e) => log::warn!("listening: couldn't seed the history: {e:#}"),
            }
        }
    }

    /// Plays and skips from before the history moved to SQLite, as rows to import into
    /// it under `account`: once imported (see `import_done`) the hand-off file is gone.
    /// A banned song's plays don't come with it — it was asked out of recommendations,
    /// and its old plays don't line any radio up.
    pub fn pending_import(&self, account: Option<&str>) -> Vec<crate::history::ImportRow> {
        let mut rows: Vec<crate::history::ImportRow> = self
            .events
            .iter()
            .filter(|e| !self.banned.contains(&e.track.id))
            .map(|e| crate::history::ImportRow {
                started_ms: e.at * 1000,
                heard_ms: e.played as u64 * 1000,
                ended: crate::history::End::Done,
                song: crate::history::Song::of(&e.track),
                account: account.map(str::to_owned),
            })
            .collect();
        rows.extend(self.skips.iter().filter(|s| !self.banned.contains(&s.song)).map(|s| crate::history::ImportRow {
            // How much of it was heard isn't in the old store: a skip was moved on from
            // within half a minute, so it carries just that much — past the never-heard
            // floor, so it still reads as the skip it was, and never near a play's 30.
            started_ms: s.at * 1000,
            heard_ms: 300,
            ended: crate::history::End::Changed,
            song: crate::history::Song {
                id: s.song.clone(),
                title: String::new(),
                artists: s.artists.iter().map(|name| (None, name.clone())).collect(),
                ..Default::default()
            },
            account: account.map(str::to_owned),
        }));
        rows
    }

    /// The import landed: the old plays and skips are the history's now, and the
    /// hand-off file that carried them is gone.
    pub fn import_done(&mut self, dir: &Path) {
        self.events.clear();
        self.skips.clear();
        self.batch = None;
        let _ = std::fs::remove_file(pending_file(dir, self.scope_key()));
    }

    /// The key naming a batch of waiting rows for its import (see
    /// `history::import`): the store's scope, and the batch's identity as it
    /// was read into waiting (see `batch`). None when the rows in memory have
    /// no read behind them — their import waits for a load that gives the
    /// batch a durable name, rather than landing it under one it can't be
    /// recognized by later (a park that failed, a file that wouldn't read).
    pub fn import_key(&self) -> Option<String> {
        self.batch.map(|id| marker_of(&self.scope, id))
    }

    /// The history was cleared: the plays waiting anywhere for their import are as
    /// gone as the ones already in it (the signals are no part of the history, and
    /// stay) — out of the pending files, and out of the old JSON stores of accounts
    /// that never loaded into SQLite: a later sign-in brings such an account its
    /// taste over, not its plays back. Each thrown-out batch is marked imported
    /// first, in the history's own file — a file that wouldn't delete or rewrite
    /// can be read again after a restart, and the marker turns that import into
    /// the no-op it must be. What couldn't be finished is said back, as the error
    /// to show.
    pub fn forget_pending_imports(&mut self, dir: &Path) -> Option<String> {
        self.events.clear();
        self.skips.clear();
        let mut left: Vec<String> = Vec::new();
        // The waiting batch in this store's memory first: its file may be the
        // one the loop below gets to, and a marker that wouldn't write is said —
        // the rows are gone from the database already, and the marker is what
        // keeps their file from handing them back.
        if let (Some(id), Some(db)) = (self.batch.take(), self.db.as_ref()) {
            if let Err(e) = db.execute(
                "INSERT OR IGNORE INTO listening_imported (key, at_ms) VALUES (?1, ?2)",
                rusqlite::params![marker_of(&self.scope, id), crate::unix_ms() as i64],
            ) {
                left.push(format!("{}'s clear marker wouldn't write: {e}", self.scope));
            }
        }
        if let Ok(entries) = std::fs::read_dir(dir.join(DIR)) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let (pending, store) = (name.ends_with(".pending.json"), name.ends_with(".json"));
                if !pending && !store {
                    continue;
                }
                // The scope as the file system named it: the stem, with the
                // signed-out store's "out" back to the empty scope it is.
                let stem = name.trim_end_matches(".json").trim_end_matches(".pending");
                let scope = if stem == "out" { "" } else { stem };
                // The marker first, ahead of every removal and rewrite: what it
                // protects is the file's plays, and its own failure keeps the
                // file standing — said, and left to a later clear.
                let marked = match self.db.as_ref() {
                    Some(db) => mark_batch(db, scope, &entry.path()),
                    None => Some("the history's file couldn't be opened".to_owned()),
                };
                if let Some(e) = &marked {
                    left.push(format!("{name}: {e}"));
                }
                if pending {
                    // The removal is attempted whatever the marker did: taking the
                    // file out is its plays' own going, and succeeds on its own
                    // where the marker failed. Both failing — an unmarked file,
                    // still standing — is said as the clear's leftover, and a later
                    // clear takes it again.
                    if let Err(e) = std::fs::remove_file(entry.path())
                        && e.kind() != std::io::ErrorKind::NotFound
                    {
                        left.push(format!("{name}: {e}"));
                    }
                } else if let Err(e) = strip_old_store_plays(&entry.path()) {
                    left.push(format!("{name}: {e}"));
                }
            }
        }
        // The flat store from before per-account ones gets the same taking-out.
        let flat = match self.db.as_ref() {
            Some(db) => mark_batch(db, "", &dir.join(PRE_ACCOUNT)),
            None => Some("the history's file couldn't be opened".to_owned()),
        };
        if let Some(e) = flat {
            left.push(format!("{}: {e}", PRE_ACCOUNT));
        }
        if let Err(e) = strip_old_store_plays(&dir.join(PRE_ACCOUNT)) {
            left.push(format!("{}: {e}", PRE_ACCOUNT));
        }
        (!left.is_empty()).then(|| left.join("; "))
    }

    /// This store's own key, as the file system named it (None: the signed-out store).
    fn scope_key(&self) -> Option<&str> {
        (!self.scope.is_empty()).then(|| self.scope.as_str())
    }

    /// Read the store for `scope` from the data dir: the signals out of the history's
    /// own table, and — if this store is from before the move — a last look at the old
    /// JSON file, whose signals are brought over and whose plays are left in a
    /// `.pending.json` until their account is known. A missing or unreadable store is
    /// an empty one (a fresh install, or an older version's file that didn't parse).
    pub fn load(dir: &Path, scope: Option<&str>) -> Self {
        let mut l = Self { scope: scope.unwrap_or("").to_owned(), db: open_signals(dir), dir: Some(dir.to_owned()), ..Default::default() };
        take_over(l.db.as_ref(), dir, scope);
        l.read_signals();
        // A store from before the move, seen for the first time: its signals are
        // brought over now, and its plays wait in a `.pending.json` for the account
        // they belong to. Once migrated, the SQLite side owns the signals — a JSON
        // file a pre-SQLite version wrote afterwards (a downgrade, then back) is
        // stale, not a record to come back over, and goes.
        let migrated = l
            .db
            .as_ref()
            .map(|db| db.query_row("SELECT 1 FROM listening_migrated WHERE scope = ?1", [&l.scope], |_| Ok(())).is_ok())
            .unwrap_or(false);
        if migrated {
            // The signals are SQLite's — whatever file shows up here brings no
            // signals back over. What else it's carrying says below whether it
            // goes or parks.
            match std::fs::read(file(dir, scope)) {
                // Unreadable: it could be carrying unimported plays behind whatever
                // keeps it unreadable — permissions can stop a read while the folder
                // still allows the delete — so it stays, and a later read says.
                Err(_) => {}
                Ok(bytes) => match serde_json::from_slice::<OldStore>(&bytes) {
                    // Not the old store's shape: nothing of it can ever come back
                    // over, and it goes.
                    Err(_) => {
                        let _ = std::fs::remove_file(file(dir, scope));
                    }
                    // One that still carries plays: the other thing a park that
                    // failed left behind. They wait to be parked, behind a pending
                    // file that may already hold some (a park never writes its
                    // plays over the ones waiting in it) — and the file goes only
                    // once it has them somewhere or never had them.
                    Ok(old) if !old.events.is_empty() || !old.skips.is_empty() => {
                        if !pending_file(dir, scope).exists() {
                            std::fs::rename(file(dir, scope), pending_file(dir, scope))
                                .inspect_err(|e| log::warn!("listening: couldn't park the old store's plays: {e}"))
                                .is_ok();
                        }
                    }
                    // No plays waiting in it: its signals are SQLite's and its
                    // plays went long since — it goes.
                    Ok(_) => {
                        let _ = std::fs::remove_file(file(dir, scope));
                    }
                },
            }
        } else if let Ok(bytes) = std::fs::read(file(dir, scope))
            && let Ok(old) = serde_json::from_slice::<OldStore>(&bytes)
        {
            // The batch's identity is taken from this read — the plays as the file
            // carries them, before anything filters or parks them.
            let id = batch_of(&old);
            l.batch = Some(id);
            let landed = {
                l.take_signals_of(old);
                l.write_signals()
            };
            // The file only goes once its signals are in SQLite — a failed write keeps
            // it (nothing is lost by trying again), and its plays wait in the pending
            // one beside it for their account. The signals' landing writes its own
            // marker outright (SQLite owns them from here, park or no park): a park
            // that fails leaves the file with its plays, which the marker's own load
            // parks rather than deletes — the plays are never dropped with the only
            // copy of them, and the file's signals never come back over.
            if landed {
                if let Some(db) = &l.db {
                    let _ = db.execute("INSERT OR IGNORE INTO listening_migrated (scope) VALUES (?1)", [&l.scope]);
                }
                if l.events.is_empty() && l.skips.is_empty() {
                    let _ = std::fs::remove_file(file(dir, scope));
                } else {
                    std::fs::rename(file(dir, scope), pending_file(dir, scope))
                        .inspect_err(|e| log::warn!("listening: couldn't park the old store's plays: {e}"))
                        .is_ok();
                }
            }
        }
        // A restart before the import ran: the waiting plays are picked up again.
        if l.events.is_empty() && l.skips.is_empty()
            && let Ok(bytes) = std::fs::read(pending_file(dir, scope))
            && let Ok(old) = serde_json::from_slice::<OldStore>(&bytes)
        {
            l.batch = Some(batch_of(&old));
            l.events = old.events;
            l.skips = old.skips;
        }
        l
    }


    /// Write the signals in place: a few rows in one transaction, a sub-millisecond
    /// WAL write. (A store from before the move is never written back — the
    /// `.pending.json` is the only file left, and only until the import.) Whether
    /// it landed.
    pub fn store(&self) -> bool {
        self.write_signals()
    }

    /// The signals of a store read from the old JSON file: they're the record's own
    /// (this run wrote nothing to SQLite before the move), plays and skips kept for
    /// the import.
    fn take_signals_of(&mut self, old: OldStore) {
        self.events = old.events;
        self.skips = old.skips;
        self.banned = old.banned;
        self.blocked = old.blocked;
        self.liked = old.liked;
        self.seeded = old.seeded;
        self.recent_reco = old.recent_reco;
    }

    /// The signals out of the history's own table, this scope's rows.
    fn read_signals(&mut self) {
        let scope = self.scope.clone();
        let Some(db) = self.db.as_ref() else { return };
        let Some((banned, blocked, liked, reco, seeded)) = signals_of(db, &scope) else { return };
        self.banned = banned;
        self.blocked = blocked;
        self.liked = liked;
        self.recent_reco = reco;
        self.seeded = seeded;
    }

    /// This scope's signals into the history's own table, whole (the rows before are
    /// gone — the in-memory signals are the record). Whether it landed.
    fn write_signals(&self) -> bool {
        let Some(db) = &self.db else { return false };
        (|| -> anyhow::Result<()> {
            let tx = db.unchecked_transaction()?;
            tx.execute("DELETE FROM listening_signals WHERE scope = ?1", [&self.scope])?;
            let mut add = |kind: &str, ord: i64, value: &str| -> anyhow::Result<()> {
                tx.execute("INSERT INTO listening_signals (scope, kind, ord, value) VALUES (?1, ?2, ?3, ?4)", params![self.scope, kind, ord, value])?;
                Ok(())
            };
            for (i, id) in self.banned.iter().enumerate() {
                add("banned", i as i64, id)?;
            }
            for (i, name) in self.blocked.iter().enumerate() {
                add("blocked", i as i64, name)?;
            }
            for (i, id) in self.recent_reco.iter().enumerate() {
                add("reco", i as i64, id)?;
            }
            if self.seeded {
                add("seeded", 0, "1")?;
            }
            drop(add);
            for (i, t) in self.liked.iter().enumerate() {
                let song = crate::history::Song::of(t);
                crate::history::upsert_song(&tx, &song)?;
                tx.execute("INSERT INTO listening_signals (scope, kind, ord, value) VALUES (?1, 'liked', ?2, ?3)", params![self.scope, i as i64, song.id])?;
            }
            tx.commit()?;
            Ok(())
        })()
        .inspect_err(|e| log::warn!("listening: couldn't save the store's signals: {e:#}"))
        .is_ok()
    }
}

/// FNV-1a over `bytes`: written out rather than taken from a hasher, so the
/// batch keys it feeds stay the same across releases (a library's algorithm
/// may drift; the file's identity must not).
fn fnv(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

/// A batch's identity: a hash of its plays and skips whole, before any
/// recommendation filtering takes rows out of an import. What it names (see
/// `Listening::batch` and `import_key`) is the batch itself — a retry of it
/// reads the same plays whatever its signals did since, and a distinct batch
/// is another name.
fn batch_of(old: &OldStore) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for e in &old.events {
        hash = fnv(hash, e.track.id.as_bytes());
        hash = fnv(hash, &e.at.to_le_bytes());
        hash = fnv(hash, &e.played.to_le_bytes());
    }
    for s in &old.skips {
        hash = fnv(hash, s.song.as_bytes());
        hash = fnv(hash, &s.at.to_le_bytes());
    }
    hash
}

/// The `listening_imported` marker naming a batch (what `import_key` returns,
/// and what a clear writes for a batch it throws out without importing: the
/// marker is what says those plays are never to come back — it lives in the
/// history's own file, so it survives a file that wouldn't go).
fn marker_of(scope: &str, id: u64) -> String {
    format!("store:{scope}@{id:x}")
}

/// A waiting batch marked imported, in the history's own file, so its plays can
/// never come back over — the durable way of throwing one out (a clear uses it:
/// the file the batch waits in may not delete, but the marker still says the
/// import is done). `None`: the batch is durably marked, or there was nothing
/// waiting to mark; `Some`: what failed — the batch's file keeps standing then,
/// said as the clear's leftover.
fn mark_batch(db: &rusqlite::Connection, scope: &str, path: &Path) -> Option<String> {
    match std::fs::read(path) {
        // Not there: nothing waiting. An unreadable one could be carrying a
        // protected batch behind whatever keeps it unreadable.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(e.to_string()),
        Ok(bytes) => match serde_json::from_slice::<OldStore>(&bytes) {
            // Not the old store's shape: no load could ever bring its plays over.
            Err(_) => None,
            Ok(old) if old.events.is_empty() && old.skips.is_empty() => None,
            Ok(old) => db
                .execute(
                    "INSERT OR IGNORE INTO listening_imported (key, at_ms) VALUES (?1, ?2)",
                    rusqlite::params![marker_of(scope, batch_of(&old)), crate::unix_ms() as i64],
                )
                .map(|_| ())
                .map_err(|e| e.to_string())
                .err(),
        },
    }
}

/// An old JSON store's plays taken out of it where it lies, its signals kept: a
/// store an account never loaded still holds its plays whole, and a clear that
/// leaves them would let them back in when that account next signs in.
///
/// The file can be an inactive account's only record of its likes and bans, so it
/// is never truncated: the stripped copy is written beside it whole, synced onto
/// the disk, and only then takes its name — a write that dies midway leaves the
/// original exactly what it was. What couldn't be done is said back, as the error
/// to show (the file's plays stand behind their own marker by then).
fn strip_old_store_plays(path: &Path) -> Result<(), String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        // Not there: nothing of the flat store's to take out.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    // Not the old store's shape: no load could ever bring its plays over either.
    let Ok(mut old) = serde_json::from_slice::<OldStore>(&bytes) else { return Ok(()) };
    if old.events.is_empty() && old.skips.is_empty() {
        return Ok(());
    }
    old.events.clear();
    old.skips.clear();
    let stripped = serde_json::to_vec(&old).map_err(|e| e.to_string())?;
    let temp = path.with_file_name(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let written = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
        out.write_all(&stripped)?;
        out.sync_all()?;
        Ok(())
    })()
    .and_then(|_| std::fs::rename(&temp, path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(e.to_string());
    }
    Ok(())
}

/// How long what autoplay served stays out of recommendations; a radio asks far
/// less often than it plays through its picks, so a handful of landings covers it.
const MAX_RECENT_RECO: usize = 60;

/// The history's own file, with the fork's signals table in it: created empty on a
/// fresh install, where the history's writer thread may not have run its own open
/// yet, so its tables are made here first (its own open finds them and goes on).
fn open_signals(dir: &Path) -> Option<rusqlite::Connection> {
    let _ = std::fs::create_dir_all(dir);
    let db = rusqlite::Connection::open(dir.join(crate::history::FILE)).ok()?;
    let _ = db.busy_timeout(std::time::Duration::from_secs(2));
    let _ = db.pragma_update(None, "journal_mode", "WAL");
    let _ = db.execute_batch(
        "CREATE TABLE IF NOT EXISTS listening_signals (
            scope TEXT NOT NULL,
            kind TEXT NOT NULL,
            ord INTEGER NOT NULL,
            value TEXT NOT NULL,
            PRIMARY KEY (scope, kind, ord)
        );",
    );
    // Migrate's own check brings a fresh file up, and an already-schema-1 one gets
    // the markers over the history made here too (`load` asks after them) — a
    // table this opener once skipped on an up-to-date schema stayed missing and its
    // `INSERT`s silently failed. A migration that fails leaves a connection whose
    // transaction state is anyone's guess: none at all rather than one whose next
    // write starts inside a transaction it never opened — the history's writer
    // says the why.
    match crate::history::migrate(&db) {
        Ok(()) => Some(db),
        Err(e) => {
            log::warn!("listening: couldn't open the history's file: {e:#}");
            None
        }
    }
}

/// One scope's signals out of the table, the liked songs read whole.
fn signals_of(db: &rusqlite::Connection, scope: &str) -> Option<(Vec<String>, Vec<String>, Vec<Track>, VecDeque<String>, bool)> {
    let mut q = db.prepare("SELECT kind, ord, value FROM listening_signals WHERE scope = ?1 ORDER BY kind, ord").ok()?;
    let rows = q.query_map([scope], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))).ok()?;
    let mut banned = Vec::new();
    let mut blocked = Vec::new();
    let mut liked: Vec<(i64, String)> = Vec::new();
    let mut reco = VecDeque::new();
    let mut seeded = false;
    for (kind, ord, value) in rows.flatten() {
        match kind.as_str() {
            "banned" => banned.push(value),
            "blocked" => blocked.push(value),
            "reco" => reco.push_back(value),
            "liked" => liked.push((ord, value)),
            "seeded" => seeded = true,
            _ => {}
        }
    }
    // Newest first (the taste counts only the newest fifty).
    liked.sort_by_key(|(ord, _)| *ord);
    let liked = liked.into_iter().filter_map(|(_, id)| read_liked_song(db, &id)).collect();
    Some((banned, blocked, liked, reco, seeded))
}

/// A liked song's whole row, as the taste and the rows read it.
fn read_liked_song(db: &rusqlite::Connection, id: &str) -> Option<Track> {
    let (title, album_id, album, length, art, flags) = db.query_row(
        "SELECT title, album_id, album, length_ms, art, flags FROM songs WHERE id = ?1",
        [id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<i64>>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, i64>(5)?)),
    ).ok()?;
    let artists = song_artists(db, id);
    Some(track_of(id.to_owned(), title, artists, album_id, album, length, art, flags))
}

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
/// A track as its `songs` row reads back, flags and all: what a history row plays
/// as is what it was, not a plain song asking its video up again.
fn track_of(id: String, title: String, artists: Vec<crate::model::Link>, album_id: Option<String>, album: Option<String>, length: Option<i64>, art: Option<String>, flags: i64) -> Track {
    Track {
        thumbs: art.into_iter().map(|url| crate::model::Thumb { url, width: 544, height: 544 }).collect(),
        album: album.map(|name| crate::model::Link { name, id: album_id }),
        duration: length.filter(|l| *l > 0).map(|l| (l / 1000) as u32),
        music_video: flags & 1 != 0,
        video: flags & 2 != 0,
        explicit: flags & 4 != 0,
        episode: flags & 8 != 0,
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

/// Where a store from before the move parks its plays until the import: beside the
/// old file, gone once they've landed in the history.
fn pending_file(dir: &Path, account: Option<&str>) -> PathBuf {
    file(dir, account).with_extension("pending.json")
}

/// The flat store from before the accounts had their own, moved to where `account`'s
/// belongs — once: it's gone afterwards, so every later scope, signed-out included,
/// starts a store of its own. A flat batch a clear threw out was marked under the
/// flat store's own (signed-out) name; the move renames its batch into the
/// account's, so the clear's marker comes along — or the taken-over batch would
/// import as new, and the cleared plays return with the account. The move waits
/// until that carrying is sure: no database, a lookup that fails, a marker that
/// won't write — the file stays flat, and a later load tries the move again.
fn take_over(db: Option<&rusqlite::Connection>, dir: &Path, account: Option<&str>) {
    let (old, new) = (dir.join(PRE_ACCOUNT), file(dir, account));
    if !old.exists() || new.exists() {
        return;
    }
    // Whether the file may move: it carries a batch a clear threw out only if the
    // flat marker says so — a lookup that found none leaves a batch nothing is
    // protecting, free to move. A file that can't be read could be carrying a
    // protected batch behind whatever keeps it unreadable (permissions can stop
    // a read while the folder still allows the rename): the move waits for a read
    // that can say — one that doesn't parse is inert either way (no load could
    // ever import it), so it moves.
    let moves = |db: &rusqlite::Connection| {
        let Ok(bytes) = std::fs::read(&old) else { return false };
        let Ok(store) = serde_json::from_slice::<OldStore>(&bytes) else { return true };
        let id = batch_of(&store);
        let flat = marker_of("", id);
        match db.query_row("SELECT 1 FROM listening_imported WHERE key = ?1", [&flat], |_| Ok(())) {
            Err(rusqlite::Error::QueryReturnedNoRows) => true,
            Ok(()) => db
                .execute(
                    "INSERT OR IGNORE INTO listening_imported (key, at_ms) VALUES (?1, ?2)",
                    rusqlite::params![marker_of(account.unwrap_or(""), id), crate::unix_ms() as i64],
                )
                .is_ok(),
            // The lookup itself failed: what the file carries can't be named — it
            // stays put, and a later load tries again.
            Err(_) => false,
        }
    };
    if !db.is_some_and(moves) {
        return;
    }
    if let Some(parent) = new.parent() {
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

    /// A listening over its own history file, with `rows` noted as the plays
    /// (`ended` is the word the history writes).
    fn listening(dir: &std::path::Path, rows: &[(Track, u64, u32, &str)]) -> Listening {
        Listening::with_plays(dir, &rows.iter().map(|(t, started, played, ended)| (t.clone(), *started, *played, *ended)).collect::<Vec<_>>())
    }

    #[test]
    fn most_played_sums_seconds_within_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let rows = vec![
            (song("old", "X", Some(100)), at(40.0), 90, "done"),
            (song("new", "X", Some(100)), at(1.0), 60, "done"),
            (song("new", "X", Some(100)), at(1.0), 60, "done"),
            (song("new", "X", Some(100)), at(1.0), 60, "done"),
            (song("newer", "X", Some(100)), at(1.0), 100, "done"),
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
        let mut rows: Vec<(Track, u64, u32, &str)> = (0..10).map(|_| (song("fav", "X", Some(100)), at(45.0), 90, "done")).collect();
        rows.push((song("fav", "X", Some(100)), at(2.0), 30, "done"));
        rows.push((song("current", "X", Some(100)), at(2.0), 90, "done"));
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
        // and out of the history-backed readers, without deleting its history: a row
        // read straight from the store stays out of Home's rows once it's banned
        let dir = tempfile::tempdir().unwrap();
        let rows = vec![(song("a", "X", Some(200)), at(1.0), 90, "done"), (song("b", "X", Some(200)), at(1.0), 90, "done")];
        let mut read = Listening::with_plays(dir.path(), &rows);
        assert_eq!(read.recently_played(5).len(), 2);
        read.ban("a");
        let ids: Vec<String> = read.recently_played(5).into_iter().map(|t| t.id).collect();
        assert_eq!(ids, vec!["b".to_owned()]);
        assert_eq!(read.avoid_songs().len(), 1, "the ban itself still rules");
    }

    /// The hero asks for the recent plays every frame it shows (the first slide's
    /// rows among them); the query behind them walks the whole history, so the answer
    /// is cached between the changes that can move it — and a ban, a play noted or
    /// an account switching must each drop it.
    #[test]
    fn the_recent_plays_answer_from_the_cache_between_changes() {
        let dir = tempfile::tempdir().unwrap();
        let rows = vec![(song("a", "X", Some(200)), at(2.0), 90, "done"), (song("b", "X", Some(200)), at(1.0), 90, "done")];
        let mut read = Listening::with_plays(dir.path(), &rows);
        // the answer the query gives, served again from the cache on the next ask
        let ids: Vec<String> = read.recently_played(5).into_iter().map(|t| t.id).collect();
        let again: Vec<String> = read.recently_played(5).into_iter().map(|t| t.id).collect();
        assert_eq!(ids, again, "the second ask answered from the cache");
        assert_eq!(ids, vec!["b".to_owned(), "a".to_owned()], "newest first");

        // the account switching drops the cache: the signed-out history is a
        // different one, and its answer (nothing under no account) must not be
        // the signed-in cache's
        read.set_account(None, false);
        assert!(read.recently_played(5).is_empty(), "one account's cache never answers for another");
        read.set_account(Some("acct".into()), false);
        let back: Vec<String> = read.recently_played(5).into_iter().map(|t| t.id).collect();
        assert_eq!(back, ids, "the ask under the account again rebuilt it");

        // a ban drops it: the banned song sits out of the rebuilt answer
        read.ban("a");
        let ids: Vec<String> = read.recently_played(5).into_iter().map(|t| t.id).collect();
        assert_eq!(ids, vec!["b".to_owned()], "the banned song sits out");
    }

    /// `sync_history` says the same account every frame; the cache must survive the
    /// repetition — a clear per call would leave the hero's per-frame ask walking
    /// the whole history again, the exact cost the cache stands against.
    #[test]
    fn a_repeated_set_account_keeps_the_recent_cache() {
        let dir = tempfile::tempdir().unwrap();
        let rows = vec![(song("a", "X", Some(200)), at(2.0), 90, "done"), (song("b", "X", Some(200)), at(1.0), 90, "done")];
        let mut read = Listening::with_plays(dir.path(), &rows);
        let ids: Vec<String> = read.recently_played(5).into_iter().map(|t| t.id).collect();
        assert_eq!(ids, vec!["b".to_owned(), "a".to_owned()]);
        // the same key said again, as every frame says it: the file moving under
        // the cache proves the next ask was not a fresh walk — a dropped cache
        // would come back empty, the walk reading the plays that are gone now
        read.set_account(Some("acct".into()), false);
        read.db.as_ref().unwrap().execute("DELETE FROM plays", []).unwrap();
        let still: Vec<String> = read.recently_played(5).into_iter().map(|t| t.id).collect();
        assert_eq!(still, ids, "an unchanged account keeps the cache standing");
        // a real switch still drops it: the other account's history is another one
        read.set_account(Some("other".into()), false);
        let other: Vec<String> = read.recently_played(5).into_iter().map(|t| t.id).collect();
        assert!(other.is_empty(), "one account's cache never answers for another");
    }

    /// A history clear rebuilds Home's rows in the same breath: the cache must drop
    /// with it (`history_cleared`), or the rows rebuild from the plays that were
    /// just cleared away.
    #[test]
    fn a_history_clear_drops_the_recent_cache_before_the_rebuild() {
        let dir = tempfile::tempdir().unwrap();
        let rows = vec![(song("a", "X", Some(200)), at(2.0), 90, "done"), (song("b", "X", Some(200)), at(1.0), 90, "done")];
        let mut read = Listening::with_plays(dir.path(), &rows);
        assert_eq!(read.recently_played(5).len(), 2, "the cache filled");
        read.db.as_ref().unwrap().execute("DELETE FROM plays", []).unwrap();
        // the clear's note, as sync_history handles it, before the rebuild
        read.history_cleared();
        assert!(read.recently_played(5).is_empty(), "the rebuild read the cleared history, not the cache");
    }

    /// A landed seed makes its plays the history's newest: the caller rebuilds
    /// Home's rows straight after, and the cache — answering from the plays before
    /// the seed — must not feed that rebuild.
    #[test]
    fn a_landed_seed_drops_the_recent_cache() {
        let dir = tempfile::tempdir().unwrap();
        let rows = vec![(song("local", "X", Some(200)), at(1.0), 90, "done")];
        let mut l = Listening::with_plays(dir.path(), &rows);
        assert_eq!(l.recently_played(5).len(), 1, "the cache filled from the local plays");
        l.seed_from(true, vec![song("seeded", "X", None)], vec![]);
        let ids: Vec<String> = l.recently_played(5).into_iter().map(|t| t.id).collect();
        assert_eq!(ids.first().map(String::as_str), Some("seeded"), "the seed's plays are the newest the cache answers");
    }

    #[test]
    fn a_blocked_artist_sits_out_and_an_unblock_only_takes_the_block_back() {
        let dir = tempfile::tempdir().unwrap();
        // three skips of theirs: the skip-derived ruling, beside a block
        let rows: Vec<(Track, u64, u32, &str)> = (0..3).map(|i| (song(&format!("s{i}"), "Skip Me", Some(200)), at(0.0), 4, "changed")).collect();
        let mut l = listening(dir.path(), &rows);
        // the block, whatever the case of the name they're blocked by
        l.block_artist("Skip Me");
        assert_eq!(l.avoid_artists(), vec!["skip me".to_owned()]);
        // taken back: the skips' own ruling stands
        l.unblock_artist("skip me");
        assert_eq!(l.avoid_artists(), vec!["skip me".to_owned()]);
        // and the block itself survives the round trip through the store
        l.unblock_artist("skip me");
        l.block_artist("Again");
        l.store();
        let back = Listening::load(dir.path(), Some("scope"));
        assert_eq!(back.blocked, vec!["again".to_owned()]);
        // an empty name blocks no one
        l.block_artist("");
        assert_eq!(l.blocked.len(), 1);
    }

    #[test]
    fn seeding_grows_rows_over_the_history_and_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut l = Listening::load(dir.path(), Some("scope"));
        l.set_account(Some("acct".into()), false);
        l.seed_from(true, vec![song("h1", "X", None), song("h2", "X", None)], vec![song("l1", "X", None)]);
        assert!(l.seeded);
        l.set_account(Some("acct".into()), false);
        assert_eq!(l.most_played(30, 0, 3).len(), 2, "the seeded plays read back");
        // a second seed adds nothing
        l.seed_from(true, vec![song("h3", "X", None)], vec![]);
        assert_eq!(l.most_played(30, 0, 3).len(), 2);
        assert_eq!(l.liked.len(), 1);
        // with the setting off, a seed keeps no plays at all
        let mut off = Listening::load(dir.path(), Some("scope"));
        off.seeded = false;
        off.seed_from(false, vec![song("h9", "X", None)], vec![song("l2", "X", None)]);
        assert!(off.seeded, "the setting is off, not the seeding failed");
        assert!(off.most_played(0, 0, 9).iter().all(|t| t.id != "h9"), "no plays were kept");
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
        // what the store carries
        let dir = tempfile::tempdir().unwrap();
        let mut kept = Listening::load(dir.path(), None);
        kept.recent_reco = l.recent_reco.clone();
        kept.store();
        assert_eq!(Listening::load(dir.path(), None).recent_reco.len(), 60);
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
        let l = listening(dir.path(), &[(t, at(0.0), 100, "done")]);
        let played = l.recently_played(5);
        assert_eq!(played.len(), 1);
        assert_eq!(played[0].id, "x");
        assert_eq!(played[0].album.as_ref().map(|a| a.name.as_str()), Some("Album"));
        assert_eq!(played[0].duration, Some(100));
    }

    #[test]
    fn a_history_song_keeps_its_flags() {
        let dir = tempfile::tempdir().unwrap();
        // A play of an official music video, marked explicit: the row reads back
        // as the video it was, not a plain song that asks its video up again.
        let t = Track { id: "x".into(), title: "X".into(), artists: vec![], duration: Some(100), music_video: true, explicit: true, ..Default::default() };
        let mut l = listening(dir.path(), &[(t, at(0.0), 100, "done")]);
        let played = l.recently_played(5);
        assert_eq!(played.len(), 1);
        assert!(played[0].music_video && played[0].explicit && !played[0].video && !played[0].episode);
        // And a liked video likewise: the flags travel with the song, not the plays.
        l.liked(Track { id: "v".into(), title: "V".into(), artists: vec![], video: true, ..Default::default() });
        l.store();
        let back = Listening::load(dir.path(), Some("scope"));
        assert_eq!(back.liked[0].id, "v");
        assert!(back.liked[0].video, "a video read back is a video");
    }

    #[test]
    fn rapid_stores_keep_the_latest_signals() {
        let dir = tempfile::tempdir().unwrap();
        let mut l = Listening::load(dir.path(), Some("a"));
        for i in 0..16 {
            l.banned = (0..=i).map(|n| format!("b{n}")).collect();
            l.store();
        }
        let back = Listening::load(dir.path(), Some("a"));
        assert_eq!(back.banned.len(), 16, "the last store is what's read back");
        // each write is whole: a scope's rows are its own
        assert!(Listening::load(dir.path(), None).banned.is_empty());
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
        let old = OldStore { banned: vec!["a".into()], seeded: true, ..Default::default() };
        std::fs::create_dir_all(&dir.join(DIR)).unwrap();
        std::fs::write(dir.join(PRE_ACCOUNT), serde_json::to_vec(&old).unwrap()).unwrap();
        let a = Listening::load(&dir, Some("a1b2"));
        assert_eq!(a.banned, vec!["a".to_owned()]);
        assert!(a.seeded);
        assert!(!dir.join(PRE_ACCOUNT).exists());
        // and brought over, the old file is gone for good
        assert!(!file(&dir, Some("a1b2")).exists());
        // A different account, and signed out: each starts empty, not seeded by A's.
        assert!(Listening::load(&dir, Some("c3d4")).banned.is_empty());
        let out = Listening::load(&dir, None);
        assert!(out.banned.is_empty() && !out.seeded);
        let _ = std::fs::remove_dir_all(&dir);
    }

#[test]
fn a_downgraded_stores_file_does_not_come_back_over_sqlite() {
    let dir = tempfile::tempdir().unwrap();
    // the first run: the old file is brought over, the marker written
    let old = OldStore { banned: vec!["kept".into()], ..Default::default() };
    std::fs::create_dir_all(dir.path().join(DIR)).unwrap();
    std::fs::write(file(dir.path(), Some("scope")), serde_json::to_vec(&old).unwrap()).unwrap();
    let l = Listening::load(dir.path(), Some("scope"));
    assert_eq!(l.banned, vec!["kept".to_owned()]);
    assert!(!file(dir.path(), Some("scope")).exists());
    // a later signal of the SQLite era
    let mut l = l;
    l.banned = vec!["newer".into()];
    l.store();
    // a downgrade writes the old shape back; the re-upgrade ignores it: SQLite owns
    // the record now
    let stale = OldStore { banned: vec!["stale".into()], ..Default::default() };
    std::fs::write(file(dir.path(), Some("scope")), serde_json::to_vec(&stale).unwrap()).unwrap();
    let back = Listening::load(dir.path(), Some("scope"));
    assert_eq!(back.banned, vec!["newer".to_owned()], "the SQLite signals win");
    assert!(!file(dir.path(), Some("scope")).exists(), "the stale file goes");
}

    #[test]
    fn old_plays_wait_in_the_pending_file_until_their_account_is_known() {
        let dir = tempfile::tempdir().unwrap();
        // a store from before the move: plays and signals in the old file
        let old = OldStore {
            events: vec![Event { track: song("a", "X", Some(200)), at: at(1.0), played: 90 }].into(),
            banned: vec!["gone".into()],
            ..Default::default()
        };
        std::fs::create_dir_all(dir.path().join(DIR)).unwrap();
        std::fs::write(file(dir.path(), Some("scope")), serde_json::to_vec(&old).unwrap()).unwrap();
        // load: the signals are the history's own now, the plays wait for the account
        let mut l = Listening::load(dir.path(), Some("scope"));
        assert_eq!(l.banned, vec!["gone".to_owned()], "the old signals are brought over");
        assert!(!file(dir.path(), Some("scope")).exists(), "the old file is gone");
        assert!(pending_file(dir.path(), Some("scope")).exists(), "its plays wait");
        let rows = l.pending_import(Some("acct"));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].heard_ms, 90_000);
        crate::history::import(dir.path(), "store:scope", &rows).unwrap();
        // a replay of the same import (a crash before the file was deleted) is a no-op
        assert_eq!(crate::history::import(dir.path(), "store:scope", &rows).unwrap(), 0);
        l.import_done(dir.path());
        assert!(!pending_file(dir.path(), Some("scope")).exists(), "the hand-off file is gone");
        // a later load finds nothing left to import, and the play reads back
        let again = Listening::load(dir.path(), Some("scope"));
        assert!(again.pending_import(None).is_empty());
        let mut read = Listening::load(dir.path(), Some("scope"));
        read.set_account(Some("acct".into()), false);
        assert_eq!(read.recently_played(3).len(), 1, "the imported play reads back");
    }

    #[test]
    fn a_park_that_fails_keeps_the_plays_and_sqlites_signals() {
        let dir = tempfile::tempdir().unwrap();
        let old = OldStore {
            events: vec![Event { track: song("a", "X", Some(200)), at: at(1.0), played: 90 }].into(),
            banned: vec!["old".into()],
            ..Default::default()
        };
        std::fs::create_dir_all(dir.path().join(DIR)).unwrap();
        std::fs::write(file(dir.path(), Some("scope")), serde_json::to_vec(&old).unwrap()).unwrap();
        // the pending file can't be written (a folder sits in its name's place): the
        // plays are still only in the old file, so it stays — the signals, though,
        // are SQLite's now, and a change of them survives the file's next read
        std::fs::create_dir(pending_file(dir.path(), Some("scope"))).unwrap();
        let mut parked = Listening::load(dir.path(), Some("scope"));
        assert_eq!(parked.banned, vec!["old".to_owned()], "the signals are brought over");
        assert!(file(dir.path(), Some("scope")).exists(), "the old file keeps its plays");
        // the batch has its name even though the park failed: the identity came
        // from the read, so the import that lands now is the one the recovered
        // file's batch answers to later — never a constant name for what its file
        // isn't
        let key = parked.import_key();
        parked.banned = vec!["new".into()];
        parked.store();
        // the next load, the folder gone, takes the file as the plays' carrier only:
        // SQLite's newer signals stay, and the plays are parked
        std::fs::remove_dir(pending_file(dir.path(), Some("scope"))).unwrap();
        let again = Listening::load(dir.path(), Some("scope"));
        assert_eq!(again.banned, vec!["new".to_owned()], "SQLite's signals win over the file's");
        assert!(pending_file(dir.path(), Some("scope")).exists(), "the plays wait");
        assert!(!file(dir.path(), Some("scope")).exists(), "the old file went");
        assert!(again.db.as_ref().map(|db| db.query_row("SELECT 1 FROM listening_migrated WHERE scope = 'scope'", [], |_| Ok(())).is_ok()).unwrap_or(false), "the signals' landing is marked");
        assert_eq!(again.import_key(), key, "the batch keeps its name through the failed park and the recovery");
    }

    #[test]
    fn a_cleared_batch_cannot_come_back_over() {
        let dir = tempfile::tempdir().unwrap();
        let old = OldStore {
            events: vec![Event { track: song("a", "X", Some(200)), at: at(1.0), played: 90 }].into(),
            ..Default::default()
        };
        std::fs::create_dir_all(dir.path().join(DIR)).unwrap();
        std::fs::write(pending_file(dir.path(), Some("other")), serde_json::to_vec(&old).unwrap()).unwrap();
        // the clear: the batch is durably marked in the history's own file before
        // its own file is touched — the delete is not what its plays hang on
        let mut l = Listening::load(dir.path(), None);
        assert!(l.forget_pending_imports(dir.path()).is_none(), "nothing stands in the clear's way");
        assert!(!pending_file(dir.path(), Some("other")).exists(), "the file went");
        // a restart that finds the file again (it wouldn't delete, or it came back):
        // the marker is what says its plays are never to return
        std::fs::write(pending_file(dir.path(), Some("other")), serde_json::to_vec(&old).unwrap()).unwrap();
        let other = Listening::load(dir.path(), Some("other"));
        let rows = other.pending_import(None);
        assert_eq!(rows.len(), 1);
        let key = other.import_key().unwrap();
        assert_eq!(crate::history::import(dir.path(), &key, &rows).unwrap(), 0, "the clear's marker holds");
    }

    #[test]
    fn a_cleared_flat_batch_cannot_return_through_takeover() {
        let dir = tempfile::tempdir().unwrap();
        let flat = OldStore {
            events: vec![Event { track: song("a", "X", Some(200)), at: at(1.0), played: 90 }].into(),
            ..Default::default()
        };
        let account = OldStore {
            events: vec![Event { track: song("b", "X", Some(200)), at: at(0.9), played: 60 }].into(),
            ..Default::default()
        };
        std::fs::write(dir.path().join(PRE_ACCOUNT), serde_json::to_vec(&flat).unwrap()).unwrap();
        std::fs::create_dir_all(dir.path().join(DIR)).unwrap();
        std::fs::write(file(dir.path(), Some("scope")), serde_json::to_vec(&account).unwrap()).unwrap();
        // the account's own store is there, so the flat one stays flat on its loads
        let mut l = Listening::load(dir.path(), Some("scope"));
        // the clear: the flat batch is marked under the flat store's own name — and
        // its file's rewrite didn't land (its plays are still in it)
        assert!(l.forget_pending_imports(dir.path()).is_none());
        std::fs::write(dir.path().join(PRE_ACCOUNT), serde_json::to_vec(&flat).unwrap()).unwrap();
        // the account's store has gone its way (imported and cleaned); the flat one
        // moves into its scope — the clear's marker comes along with the batch
        let other = Listening::load(dir.path(), Some("scope"));
        assert!(pending_file(dir.path(), Some("scope")).exists(), "the flat store moved in, and its plays parked");
        assert!(!dir.path().join(PRE_ACCOUNT).exists(), "and left the flat name behind");
        let rows = other.pending_import(None);
        assert_eq!(rows.len(), 1, "the taken-over batch reads");
        let key = other.import_key().unwrap();
        assert_eq!(crate::history::import(dir.path(), &key, &rows).unwrap(), 0, "the clear's marker followed the takeover");
    }

    #[test]
    fn a_recreated_store_never_writes_over_waiting_plays() {
        let dir = tempfile::tempdir().unwrap();
        let old = OldStore {
            events: vec![Event { track: song("a", "X", Some(200)), at: at(1.0), played: 90 }].into(),
            ..Default::default()
        };
        std::fs::create_dir_all(dir.path().join(DIR)).unwrap();
        std::fs::write(file(dir.path(), Some("scope")), serde_json::to_vec(&old).unwrap()).unwrap();
        // migrated: the plays wait in the pending file for their account
        let _ = Listening::load(dir.path(), Some("scope"));
        assert!(pending_file(dir.path(), Some("scope")).exists(), "the plays wait");
        // an older build recreates the scope's file with another play in it
        let again = OldStore {
            events: vec![Event { track: song("b", "X", Some(200)), at: at(0.5), played: 60 }].into(),
            ..Default::default()
        };
        std::fs::write(file(dir.path(), Some("scope")), serde_json::to_vec(&again).unwrap()).unwrap();
        // the load parks nothing over the waiting play: the store reads the pending
        // one, and the recreated file waits with its own
        let mut l = Listening::load(dir.path(), Some("scope"));
        assert_eq!(l.events.iter().map(|e| e.track.id.as_str()).collect::<Vec<_>>(), vec!["a"], "the waiting play is the pending one");
        assert!(file(dir.path(), Some("scope")).exists(), "the recreated file waits");
        // A imports through the real path, under a key that names its own batch
        let rows_a = l.pending_import(None);
        let key_a = l.import_key().unwrap();
        assert_eq!(crate::history::import(dir.path(), &key_a, &rows_a).unwrap(), 1);
        l.import_done(dir.path());
        // the recreated play parks, and imports under its own batch's name — not
        // A's, which would tell it the batch already landed and drop it unimported
        let l = Listening::load(dir.path(), Some("scope"));
        assert_eq!(l.events.iter().map(|e| e.track.id.as_str()).collect::<Vec<_>>(), vec!["b"], "the recreated play waits now");
        assert!(pending_file(dir.path(), Some("scope")).exists(), "it waits in the pending file");
        assert!(!file(dir.path(), Some("scope")).exists(), "the recreated file went");
        let rows_b = l.pending_import(None);
        let key_b = l.import_key().unwrap();
        assert_ne!(key_a, key_b, "the two batches are not the same batch");
        assert_eq!(crate::history::import(dir.path(), &key_b, &rows_b).unwrap(), 1, "B lands under its own name");
        // and a retry of either batch adds nothing, with both plays remaining
        assert_eq!(crate::history::import(dir.path(), &key_a, &rows_a).unwrap(), 0);
        assert_eq!(crate::history::import(dir.path(), &key_b, &rows_b).unwrap(), 0);
        let db = crate::history::open_for_tests(dir.path());
        let songs: Vec<String> = db
            .prepare("SELECT song_id FROM plays ORDER BY song_id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(songs, vec!["a".to_owned(), "b".to_owned()], "both batches' plays remain");
    }

    #[test]
    fn a_ban_since_the_import_does_not_rename_its_batch() {
        let dir = tempfile::tempdir().unwrap();
        let old = OldStore {
            events: vec![
                Event { track: song("a", "X", Some(200)), at: at(1.0), played: 90 },
                Event { track: song("c", "X", Some(200)), at: at(0.8), played: 70 },
            ]
            .into(),
            ..Default::default()
        };
        std::fs::create_dir_all(dir.path().join(DIR)).unwrap();
        std::fs::write(file(dir.path(), Some("scope")), serde_json::to_vec(&old).unwrap()).unwrap();
        let mut l = Listening::load(dir.path(), Some("scope"));
        let key = l.import_key().unwrap();
        // the import lands, but the pending file's removal fails (it stays where it
        // waits): the batch goes on, and a ban changes what its rows carry meanwhile
        let rows = l.pending_import(None);
        assert_eq!(crate::history::import(dir.path(), &key, &rows).unwrap(), 2);
        l.ban("a");
        l.store();
        // the next load reads the same file: the batch keeps its name, and the
        // retry lands as the no-op it is — the plays are not written twice over
        // the signals' having changed since
        let again = Listening::load(dir.path(), Some("scope"));
        assert_eq!(again.import_key(), Some(key.clone()), "the waiting file names the batch, whatever its signals did");
        let rows = again.pending_import(None);
        assert_eq!(rows.len(), 1, "the ban sat its song's rows out");
        assert_eq!(crate::history::import(dir.path(), &key, &rows).unwrap(), 0, "the retry adds nothing");
        let db = crate::history::open_for_tests(dir.path());
        let n: i64 = db.query_row("SELECT count(*) FROM plays", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2, "the landed plays stand");
    }
}
