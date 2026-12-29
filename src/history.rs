//! The listening history kept on this computer: every play, how much of it was heard,
//! and how it ended, for stats to be worked out from later. Nothing here leaves the
//! computer.
//!
//! A play is a row in `history.db` (SQLite, in the data folder), written on its own
//! thread: the UI only sends messages. A row goes in as `open` when the song starts and
//! its heard time is brought up to date every half minute and at its end, so a crash
//! loses at most that much; rows still `open` at the next launch become `crash`.
//!
//! Whether a play counts is worked out when reading, not stored: see [`counts`].

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use rusqlite::{Connection, OptionalExtension, params};

use crate::audio::AudioStatus;

pub(crate) const FILE: &str = "history.db";
const BACKUP: &str = "history-backup.db";
/// How the files of a damaged history, moved aside, are named.
const DAMAGED: &str = "history-damaged-";
/// How often the playing song's heard time is saved.
const TICK: Duration = Duration::from_secs(30);
/// How often a fresh backup is made.
const BACKUP_EVERY: Duration = Duration::from_secs(7 * 24 * 3600);
/// 2: `songs` carries the track's flags (`music_video`, `video`, `explicit`,
/// `episode`) so a row read back plays as what it was.
const SCHEMA: i32 = 2;

/// How a play ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Played to its end (or into the next song's crossfade).
    Done,
    /// Another song was started before it ended: Next, Previous, a picked song.
    Changed,
    /// Playback stopped with nothing after it.
    Stopped,
    /// The app closed while it played.
    Quit,
}

impl End {
    fn word(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Changed => "changed",
            Self::Stopped => "stopped",
            Self::Quit => "quit",
        }
    }
}

/// Whether a play counts as one, the way scrobbles do: a song of at least 30 seconds,
/// heard for half its length or four minutes, whichever is less. One of unknown length
/// counts after four minutes.
pub fn counts(heard_ms: u64, length_ms: Option<u64>) -> bool {
    const MIN_LEN: u64 = 30_000;
    const ENOUGH: u64 = 240_000;
    match length_ms.filter(|&l| l > 0) {
        Some(len) => len >= MIN_LEN && heard_ms >= (len / 2).min(ENOUGH),
        None => heard_ms >= ENOUGH,
    }
}

/// A skip: moved on from it within 30 seconds of hearing it.
pub fn skipped(heard_ms: u64, end: &str) -> bool {
    end == End::Changed.word() && heard_ms < 30_000
}

/// What's kept of a song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song {
    pub id: String,
    pub title: String,
    /// `(browse id, name)` each, in order.
    pub artists: Vec<(Option<String>, String)>,
    pub album: Option<(Option<String>, String)>,
    pub length_ms: Option<u64>,
    pub art: Option<String>,
    /// An official music video (not the song): a row read back plays as its song
    /// version, not as a plain song that asks its video up again.
    pub music_video: bool,
    /// A video to show, not a song.
    pub video: bool,
    /// Marked explicit (the "E" badge).
    pub explicit: bool,
    /// A podcast episode.
    pub episode: bool,
}

impl Song {
    pub fn of(t: &crate::model::Track) -> Self {
        Self {
            id: t.id.clone(),
            title: t.title.clone(),
            artists: t.artists.iter().map(|a| (a.id.clone(), a.name.clone())).collect(),
            album: t.album.as_ref().map(|a| (a.id.clone(), a.name.clone())),
            length_ms: t.duration.map(|d| d as u64 * 1000),
            art: crate::backend::art_url(t),
            music_video: t.music_video,
            video: t.video,
            explicit: t.explicit,
            episode: t.episode,
        }
    }

    /// The flags as the `songs` row packs them.
    fn flags(&self) -> i64 {
        (self.music_video as i64) | (self.video as i64) << 1 | (self.explicit as i64) << 2 | (self.episode as i64) << 3
    }
}

/// Where a play came from: an album, a playlist, an artist's songs…
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Context {
    pub kind: &'static str,
    pub id: Option<String>,
}

enum Msg {
    /// A play starts: its song, the account it's under, where it came from, when it
    /// started (unix ms), and `listened_us` as it did. `end_heard_us` is the one before
    /// it, already heard by now — the counter at the moment the play was left, frozen so
    /// the writer's backlog can't grow it (the next song's progress isn't its own).
    Begin { song: Song, account: Option<String>, context: Option<Context>, started_ms: u64, since: u64, end_heard_us: u64 },
    /// `listened_us` as the play's song actually started playing.
    Since(u64),
    /// The play turned out to be another song (its song version for a music video).
    Retag(Song),
    /// The play is over: how, and the counter as it was left (`since` of the play going
    /// on is the subtraction's other side; the writer takes the larger of that and what
    /// its own half-minutely save already wrote).
    End { end: End, heard_us: u64 },
    /// Forget the play going on, unsaved (it never started, or history was turned off or
    /// cleared).
    Drop,
    Clear,
    Export(PathBuf, u64),
    Quit,
}

/// What the writer reports back, for the UI to show.
pub enum Note {
    Cleared,
    /// The history is cleared but for something of it that wouldn't go (the error
    /// says what): the clear's own refresh runs as for `Cleared`, and the error
    /// shows in the cleared toast's place.
    ClearedExcept(String),
    Exported(usize),
    Failed(String),
}

/// The play going on, as the UI tracks it.
struct Open {
    generation: u64,
    song: String,
    /// The engine's mark for its start has been taken (`Msg::Since`).
    marked: bool,
    /// `listened_us` as that mark was taken — the play's heard time is counted from here.
    since: u64,
    /// It played to its end: whatever comes next, it ended `Done`.
    played_out: bool,
}

/// A play whose account key hadn't arrived when it started (the session looks it up
/// on first use), waiting to be begun once `resume_deferred` has the key.
struct Deferred {
    generation: u64,
    song: Song,
    context: Option<Context>,
    /// The listening store the play belongs to (None signed out): only that store
    /// resumes it — a sign-in in the meantime swaps the store, and the play goes
    /// with its own account, not under the new one's key.
    scope: Option<String>,
}

/// The UI's handle on the history.
pub struct History {
    tx: Sender<Msg>,
    notes: Receiver<Note>,
    status: Arc<AudioStatus>,
    open: Option<Open>,
    deferred: Option<Deferred>,
    /// Plays are recorded (the setting, and not a test instance).
    on: bool,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl History {
    pub fn start(data_dir: &Path, status: Arc<AudioStatus>, on: bool) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let (note_tx, notes) = crossbeam_channel::unbounded();
        let dir = data_dir.to_owned();
        let writer_status = status.clone();
        let thread = std::thread::Builder::new()
            .name("history".into())
            .spawn(move || run(&dir, &writer_status, &rx, &note_tx))
            .inspect_err(|e| log::warn!("history: couldn't start its thread: {e}"))
            .ok();
        Self { tx, notes, status, open: None, deferred: None, on, thread }
    }

    /// Turned off, the play going on isn't kept either.
    pub fn set_on(&mut self, on: bool) {
        if !on {
            self.open = None;
            self.deferred = None;
            let _ = self.tx.send(Msg::Drop);
        }
        self.on = on;
    }

    /// A new play of `song` starts, as `generation`: the one before ends.
    pub fn begin(&mut self, generation: u64, song: Song, account: Option<String>, context: Option<Context>) {
        self.end(End::Changed);
        self.deferred = None;
        if !self.on {
            return;
        }
        self.open = Some(Open { generation, song: song.id.clone(), marked: false, since: 0, played_out: false });
        let _ = self.tx.send(Msg::Begin { song, account, context, started_ms: crate::unix_ms(), since: self.status.listened_us(), end_heard_us: self.status.listened_us() });
    }

    /// A play whose account key hasn't arrived waits rather than being filed under
    /// signed-out listening (a new play replaces it — its predecessor never began).
    /// `scope`: the listening store the play belongs to, which only its own store
    /// resumes (see [`Deferred::scope`]).
    pub fn defer(&mut self, generation: u64, song: Song, context: Option<Context>, scope: Option<String>) {
        self.end(End::Changed);
        if self.on {
            self.deferred = Some(Deferred { generation, song, context, scope });
        }
    }

    /// [`History::defer`]'s play, begun as soon as its account key is there (`None`
    /// signed out: the wait was only for a signed-in one's) — and only on the store
    /// it was deferred for: one that has been switched away from stays waiting,
    /// not recorded under the account now active, and its own store takes it back
    /// should it return before the app closes.
    pub fn resume_deferred(&mut self, account: Option<String>, scope: Option<String>) {
        if self.deferred.as_ref().is_some_and(|d| d.scope == scope)
            && let Some(d) = self.deferred.take()
        {
            self.begin(d.generation, d.song, account, d.context);
        }
    }

    /// The same play goes on as `generation` (a jump back in an A-B loop, a download that
    /// broke off opening again, a music video swapped for its song). False when there's
    /// none going on.
    pub fn carry_on(&mut self, generation: u64) -> bool {
        self.mark();
        let Some(o) = &mut self.open else { return false };
        o.generation = generation;
        true
    }

    /// The play going on reached its end.
    pub fn played_out(&mut self) {
        if let Some(o) = &mut self.open {
            o.played_out = true;
        }
    }

    /// Nothing came after the play that was as good as over: it goes on, and can still
    /// end another way.
    pub fn plays_on(&mut self) {
        if let Some(o) = &mut self.open {
            o.played_out = false;
        }
    }

    /// The play going on is over. One whose song never started playing isn't kept.
    pub fn end(&mut self, end: End) {
        self.mark();
        if let Some(o) = self.open.take() {
            let _ = self.tx.send(match (o.marked, o.played_out) {
                (false, _) => Msg::Drop,
                // The counter as it was left: the writer's backlog can't grow the play's
                // heard time into the next song's.
                (true, true) => Msg::End { end: End::Done, heard_us: self.status.listened_us().saturating_sub(o.since) },
                (true, false) => Msg::End { end, heard_us: self.status.listened_us().saturating_sub(o.since) },
            });
        }
    }

    /// Take the engine's mark for the play's start, once its song has started playing.
    fn mark(&mut self) {
        if let Some(o) = &mut self.open
            && !o.marked
            && let Some(at) = self.status.listened_since(o.generation)
        {
            o.marked = true;
            o.since = at;
            let _ = self.tx.send(Msg::Since(at));
        }
    }

    /// The play going on is heard as another song than it was noted as: its song version
    /// for a music video, found once it started (see `retag`).
    pub fn wants_song(&self, song: Option<&crate::model::Track>) -> bool {
        self.open.as_ref().zip(song).is_some_and(|(o, t)| o.song != t.id)
    }

    pub fn retag(&mut self, song: Song) {
        if let Some(o) = &mut self.open {
            o.song = song.id.clone();
            let _ = self.tx.send(Msg::Retag(song));
        }
    }

    /// Every frame: notes when the play's song started playing, and whether it was
    /// stopped. `generation` is what the app plays now. Returns what the writer has to say.
    pub fn frame(&mut self, generation: u64) -> Option<Note> {
        if self.open.as_ref().is_some_and(|o| o.generation != generation) {
            self.end(End::Stopped);
        }
        self.mark();
        self.notes.try_recv().ok()
    }

    /// Forget every play kept (the one going on too).
    pub fn clear(&mut self) {
        self.open = None;
        self.deferred = None;
        let _ = self.tx.send(Msg::Drop);
        let _ = self.tx.send(Msg::Clear);
    }

    pub fn export(&self, path: PathBuf) {
        // The counter as of this send, not as of the writer's handling of it: an End
        // queued behind the export, with the next song already playing, would make a
        // live reading count that song's progress into this play's saved heard time
        // (which its own frozen ending can no longer correct down).
        let _ = self.tx.send(Msg::Export(path, self.status.listened_us()));
    }

    /// The app closes: the play going on ends `Quit`, and the writer finishes (waited for
    /// a little, as everything it wrote is already safe).
    pub fn quit(&mut self) {
        self.end(End::Quit);
        // A play still waiting for its account key is better signed-out than lost —
        // and ended like any play: its own start mark taken, then its end, so the
        // heard time it had isn't the nothing a freshly-begun row would count — and
        // a play whose song never started playing is dropped, like any other.
        if let Some(d) = self.deferred.take() {
            self.begin(d.generation, d.song, None, d.context);
            self.mark();
            self.end(End::Quit);
        }
        let _ = self.tx.send(Msg::Quit);
        if let Some(t) = self.thread.take() {
            let until = std::time::Instant::now() + Duration::from_secs(2);
            while !t.is_finished() && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// The writer's play going on.
struct Row {
    id: i64,
    since: u64,
    /// The heard time its row has.
    saved_ms: u64,
}

fn run(dir: &Path, status: &AudioStatus, rx: &Receiver<Msg>, notes: &Sender<Note>) {
    let mut db = match open(dir) {
        Ok(db) => db,
        Err(e) => {
            log::warn!("history: couldn't open {}: {e:#}", dir.join(FILE).display());
            // Nothing is kept this run; say so if asked for anything.
            while let Ok(m) = rx.recv() {
                match m {
                    Msg::Clear | Msg::Export(..) => {
                        let _ = notes.send(Note::Failed(format!("{e:#}")));
                    }
                    Msg::Quit => return,
                    _ => {}
                }
            }
            return;
        }
    };
    backup_if_due(&db, dir);
    let mut row: Option<Row> = None;
    // The counter as the playing song last left it: a message already carries each ending's
    // own reading, so the backlog (an export, a slow commit) can't grow a play's heard
    // time into whatever played after it. Still live for the half-minute saves.
    let heard = |r: &Row| status.listened_us().saturating_sub(r.since) / 1000;
    loop {
        let msg = match rx.recv_timeout(TICK) {
            Ok(m) => m,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                if let Some(r) = &mut row {
                    let heard_ms = heard(r);
                    log_err(save_progress(&db, r, heard_ms));
                }
                continue;
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        };
        match msg {
            Msg::Begin { song, account, context, started_ms, since, end_heard_us } => {
                if let Some(r) = row.take() {
                    log_err(finish(&db, r.id, (end_heard_us.saturating_sub(r.since) / 1000).max(r.saved_ms), End::Changed));
                }
                match begin(&mut db, &song, account.as_deref(), context.as_ref(), started_ms) {
                    Ok(id) => row = Some(Row { id, since, saved_ms: 0 }),
                    Err(e) => log::warn!("history: couldn't note a play: {e:#}"),
                }
            }
            Msg::Since(at) => {
                if let Some(r) = &mut row {
                    r.since = at;
                }
            }
            Msg::Retag(song) => {
                if let Some(r) = &row {
                    log_err(retag(&mut db, r.id, &song));
                }
            }
            Msg::End { end, heard_us } => {
                if let Some(r) = row.take() {
                    log_err(finish(&db, r.id, (heard_us / 1000).max(r.saved_ms), end));
                }
            }
            Msg::Drop => {
                if let Some(r) = row.take() {
                    log_err(db.execute("DELETE FROM plays WHERE id = ?1", [r.id]).map(drop).map_err(Into::into));
                }
            }
            Msg::Clear => {
                row = None;
                let _ = notes.send(match clear(&mut db, dir) {
                    Ok(Clearance::Whole) => Note::Cleared,
                    Ok(Clearance::Left(e)) => Note::ClearedExcept(format!("{e:#}")),
                    Err(e) => Note::Failed(format!("{e:#}")),
                });
            }
            Msg::Export(path, listened_us) => {
                if let Some(r) = &mut row {
                    let heard_ms = listened_us.saturating_sub(r.since) / 1000;
                    log_err(save_progress(&db, r, heard_ms));
                }
                let _ = notes.send(match export(&db, &path) {
                    Ok(n) => Note::Exported(n),
                    Err(e) => Note::Failed(format!("{e:#}")),
                });
            }
            Msg::Quit => {
                if let Some(r) = row.take() {
                    log_err(finish(&db, r.id, heard(&r), End::Quit));
                }
                break;
            }
        }
    }
}

fn log_err(r: anyhow::Result<()>) {
    if let Err(e) = r {
        log::warn!("history: {e:#}");
    }
}

/// The history's integrity check found this wrong with it.
#[derive(Debug)]
struct Damaged(String);

impl std::fmt::Display for Damaged {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "integrity check: {}", self.0)
    }
}

impl std::error::Error for Damaged {}

/// Whether `e` says the file itself is damaged, not that it can't be used for now (in use,
/// a full disk) or here (made by a newer version).
fn is_damage(e: &anyhow::Error) -> bool {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    e.is::<Damaged>() || e.downcast_ref::<rusqlite::Error>().is_some_and(|e| matches!(e.sqlite_error_code(), Some(DatabaseCorrupt | NotADatabase)))
}

/// Open the history, putting the backup in place of one that's damaged. One that won't open
/// for any other reason is left as it is.
fn open(dir: &Path) -> anyhow::Result<Connection> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(FILE);
    match open_at(&path) {
        Ok(db) => Ok(db),
        Err(e) if is_damage(&e) && path.exists() => {
            log::warn!("history: {} is damaged ({e:#}), putting the backup in its place", path.display());
            let aside = dir.join(format!("{DAMAGED}{}.db", crate::unix_secs()));
            for ext in ["", "-wal", "-shm"] {
                let from = PathBuf::from(format!("{}{ext}", path.display()));
                if from.exists() {
                    std::fs::rename(&from, PathBuf::from(format!("{}{ext}", aside.display())))?;
                }
            }
            let backup = dir.join(BACKUP);
            if backup.exists() {
                std::fs::copy(&backup, &path)?;
            }
            open_at(&path)
        }
        Err(e) => Err(e),
    }
}

fn open_at(path: &Path) -> anyhow::Result<Connection> {
    open_with(path, true)
}

/// The same open, without the launch recovery that relabels every open play `crash`:
/// an import during playback must not touch the play the writer has going on.
fn open_at_without_recovery(path: &Path) -> anyhow::Result<Connection> {
    open_with(path, false)
}

fn open_with(path: &Path, recovery: bool) -> anyhow::Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(2))?;
    let ok: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if ok != "ok" {
        return Err(Damaged(ok).into());
    }
    // Before anything is written to it.
    let version = schema(&db)?;
    anyhow::ensure!(version <= SCHEMA, "made by a newer version of the app (schema {version})");
    db.pragma_update(None, "journal_mode", "WAL")?;
    // Every write is a play's start, end or half-minute: rare enough to make each safe on disk.
    db.pragma_update(None, "synchronous", "FULL")?;
    db.pragma_update(None, "foreign_keys", true)?;
    migrate(&db)?;
    if recovery {
        // Plays still going on when the app last stopped: it crashed (or lost power).
        db.execute("UPDATE plays SET ended = 'crash' WHERE ended = 'open'", [])?;
    }
    Ok(db)
}

/// The history on a connection of its own, for reading stats while the writer goes on
/// (it's in WAL mode, so neither waits for the other). None while there's no history yet.
pub fn open_read(dir: &Path) -> anyhow::Result<Option<Connection>> {
    let path = dir.join(FILE);
    if !path.exists() {
        return Ok(None);
    }
    // Not opened read-only: a reader of a WAL file may need to make its shared-memory index.
    // Nothing is written all the same.
    let db = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_timeout(Duration::from_secs(2))?;
    db.pragma_update(None, "query_only", true)?;
    match schema(&db)? {
        // The writer hasn't made its tables yet — or hasn't moved an older schema-1
        // file up to the flags column this version reads (every start does, and a
        // reader that beats it finds no flags to select): both read as no history.
        0 | 1 => Ok(None),
        SCHEMA => Ok(Some(db)),
        v => anyhow::bail!("made by another version of the app (schema {v})"),
    }
}

/// A history file with its tables, for other modules' tests to fill.
#[cfg(test)]
pub(crate) fn open_for_tests(dir: &Path) -> Connection {
    open(dir).unwrap()
}

/// A play from before the history was SQLite (the fork's JSON listening store, or a
/// first run's seeding), to bring into it.
pub struct ImportRow {
    pub song: Song,
    pub account: Option<String>,
    pub started_ms: u64,
    pub heard_ms: u64,
    pub ended: End,
}

/// Bring plays from before the history was SQLite into it, as they were: each one
/// finished when it was (an old skip is a `changed` play that heard next to nothing).
/// `key` names what the rows are — the same key arriving twice (a crash between the
/// commit and the caller's own tidy-up) writes nothing the second time. Returns how
/// many were written.
pub fn import(dir: &Path, key: &str, rows: &[ImportRow]) -> anyhow::Result<usize> {
    let mut db = open_without_recovery(dir)?;
    if db.query_row("SELECT 1 FROM listening_imported WHERE key = ?1", [key], |_| Ok(())).optional()?.is_some() {
        return Ok(0);
    }
    let tx = db.transaction()?;
    let mut n = 0;
    for row in rows {
        let mut song = row.song.clone();
        if song.title.is_empty() {
            // An old skip: named its song and artists only, so it must not overwrite the
            // song's own record where a play already put one (the fork's store carried
            // both). The next play of it, if any, fills in the rest.
            song.title = song.id.clone();
            tx.execute(
                "INSERT OR IGNORE INTO songs (id, title, album_id, album, length_ms, art) VALUES (?1, ?1, NULL, NULL, NULL, NULL)",
                params![song.id],
            )?;
            for (pos, (id, name)) in song.artists.iter().enumerate() {
                tx.execute(
                    "INSERT OR IGNORE INTO song_artists (song_id, pos, artist_id, name) VALUES (?1, ?2, ?3, ?4)",
                    params![song.id, pos as i64, id, name],
                )?;
            }
        } else {
            upsert_song(&tx, &song)?;
        }
        tx.execute(
            "INSERT INTO plays (song_id, account, started_ms, utc_offset_min, heard_ms, length_ms, ended) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![song.id, row.account, row.started_ms as i64, crate::ytmapi::utc_offset_minutes(), row.heard_ms as i64, length(&song), row.ended.word()],
        )?;
        n += 1;
    }
    // The marker rides the same transaction as the rows: an import either lands whole
    // or leaves no trace, and a replay of a landed one is a no-op.
    tx.execute("INSERT INTO listening_imported (key, at_ms) VALUES (?1, ?2)", params![key, crate::unix_ms() as i64])?;
    tx.commit()?;
    Ok(n)
}

/// The import's open: the same file and migration, without the launch recovery that
/// relabels open plays (the writer's play going on is not a crash).
fn open_without_recovery(dir: &Path) -> anyhow::Result<Connection> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(FILE);
    open_at_without_recovery(&path)
}

fn schema(db: &Connection) -> rusqlite::Result<i32> {
    db.pragma_query_value(None, "user_version", |r| r.get(0))
}

pub(crate) fn migrate(db: &Connection) -> anyhow::Result<()> {
    // The lock before the version, the version read under it: the fork has two
    // openers of one file (this writer and the signals store, `listening.rs`),
    // and both could read the older schema and both try the move — `CREATE IF NOT
    // EXISTS` no-ops whichever loses, but a column add doesn't. Whatever fails
    // rolls back rather than leaving the connection in a transaction.
    db.execute_batch("BEGIN IMMEDIATE;")?;
    let moved = (|| -> anyhow::Result<()> {
        let at = schema(db)?;
        if at < 1 {
            db.execute_batch(
                "CREATE TABLE IF NOT EXISTS songs (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    album_id TEXT,
                    album TEXT,
                    length_ms INTEGER,
                    art TEXT,
                    flags INTEGER NOT NULL DEFAULT 0
                );
                CREATE TABLE IF NOT EXISTS song_artists (
                    song_id TEXT NOT NULL REFERENCES songs(id) ON DELETE CASCADE,
                    pos INTEGER NOT NULL,
                    artist_id TEXT,
                    name TEXT NOT NULL,
                    PRIMARY KEY (song_id, pos)
                );
                CREATE TABLE IF NOT EXISTS plays (
                    id INTEGER PRIMARY KEY,
                    song_id TEXT NOT NULL REFERENCES songs(id),
                    account TEXT,
                    started_ms INTEGER NOT NULL,
                    utc_offset_min INTEGER NOT NULL,
                    heard_ms INTEGER NOT NULL DEFAULT 0,
                    length_ms INTEGER,
                    ended TEXT NOT NULL DEFAULT 'open',
                    ended_ms INTEGER,
                    context TEXT,
                    context_id TEXT
                );
                CREATE INDEX IF NOT EXISTS plays_started ON plays(started_ms);
                CREATE INDEX IF NOT EXISTS plays_song ON plays(song_id);",
            )?;
            db.execute_batch("PRAGMA user_version = 2;")?;
        } else if at < 2 {
            // The track flags arrive with schema 2: a plain column add — every row's
            // stays unset (the false of each flag) until a play of it says otherwise.
            db.execute_batch(
                "ALTER TABLE songs ADD COLUMN flags INTEGER NOT NULL DEFAULT 0;
                PRAGMA user_version = 2;",
            )?;
        }
        Ok(())
    })();
    if let Err(e) = moved {
        let _ = db.execute_batch("ROLLBACK;");
        return Err(e);
    }
    // A COMMIT can fail (a reader holds the rollback journal's lock): the
    // transaction is still open then, and the rollback takes it back rather than
    // leaving the connection in one.
    if let Err(e) = db.execute_batch("COMMIT;").map_err(Into::into) {
        let _ = db.execute_batch("ROLLBACK;");
        return Err(e);
    }
    // The markers the fork's stores keep in this file (`listening.rs`) are made here,
    // where every opener passes — not only where they're first used: a history that
    // never imported or migrated still clears (`clear` empties them) and a store's
    // `load` still finds the table it asks. An older schema-1 database gets them too,
    // which is the point of running this outside the `schema < 1` block.
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS listening_imported (key TEXT PRIMARY KEY, at_ms INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS listening_migrated (scope TEXT PRIMARY KEY);",
    )?;
    Ok(())
}

fn length(song: &Song) -> Option<i64> {
    song.length_ms.map(|l| l as i64)
}

/// Keep the song's latest name, album and artists. The fork's own signals store
/// (`listening.rs`) uses it for its liked songs as well.
pub(crate) fn upsert_song(db: &Connection, song: &Song) -> anyhow::Result<()> {
    db.execute(
        "INSERT INTO songs (id, title, album_id, album, length_ms, art, flags) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET title = excluded.title,
            album_id = coalesce(excluded.album_id, album_id), album = coalesce(excluded.album, album),
            length_ms = coalesce(excluded.length_ms, length_ms), art = coalesce(excluded.art, art),
            flags = excluded.flags",
        params![song.id, song.title, song.album.as_ref().and_then(|a| a.0.as_deref()), song.album.as_ref().map(|a| &a.1), length(song), song.art, song.flags()],
    )?;
    if !song.artists.is_empty() {
        db.execute("DELETE FROM song_artists WHERE song_id = ?1", [&song.id])?;
        let mut add = db.prepare("INSERT INTO song_artists (song_id, pos, artist_id, name) VALUES (?1, ?2, ?3, ?4)")?;
        for (pos, (id, name)) in song.artists.iter().enumerate() {
            add.execute(params![song.id, pos as i64, id, name])?;
        }
    }
    Ok(())
}

fn begin(db: &mut Connection, song: &Song, account: Option<&str>, context: Option<&Context>, started_ms: u64) -> anyhow::Result<i64> {
    let tx = db.transaction()?;
    upsert_song(&tx, song)?;
    tx.execute(
        "INSERT INTO plays (song_id, account, started_ms, utc_offset_min, length_ms, context, context_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![song.id, account, started_ms as i64, crate::ytmapi::utc_offset_minutes(), length(song), context.map(|c| c.kind), context.and_then(|c| c.id.as_deref())],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(id)
}

fn retag(db: &mut Connection, id: i64, song: &Song) -> anyhow::Result<()> {
    let tx = db.transaction()?;
    upsert_song(&tx, song)?;
    tx.execute("UPDATE plays SET song_id = ?1, length_ms = coalesce(?2, length_ms) WHERE id = ?3", params![song.id, length(song), id])?;
    tx.commit()?;
    Ok(())
}

fn save_heard(db: &Connection, id: i64, heard_ms: u64) -> anyhow::Result<()> {
    db.execute("UPDATE plays SET heard_ms = ?1 WHERE id = ?2", params![heard_ms as i64, id])?;
    Ok(())
}

/// Save the playing song's heard time, unless its row has it already (paused).
fn save_progress(db: &Connection, row: &mut Row, heard_ms: u64) -> anyhow::Result<()> {
    if heard_ms != row.saved_ms {
        save_heard(db, row.id, heard_ms)?;
        row.saved_ms = heard_ms;
    }
    Ok(())
}

fn finish(db: &Connection, id: i64, heard_ms: u64, end: End) -> anyhow::Result<()> {
    db.execute("UPDATE plays SET heard_ms = ?1, ended = ?2, ended_ms = ?3 WHERE id = ?4", params![heard_ms as i64, end.word(), crate::unix_ms() as i64, id])?;
    Ok(())
}

fn clear(db: &mut Connection, dir: &Path) -> anyhow::Result<Clearance> {
    // The fork keeps its recommendation signals (banned, blocked, liked) in this file
    // beside the plays, and its liked songs are only rows of `songs`: a liked song's
    // metadata stays, or the store could no longer reconstruct it (a play later fills
    // the rest back in).
    db.execute_batch("CREATE TABLE IF NOT EXISTS listening_signals (scope TEXT NOT NULL, kind TEXT NOT NULL, ord INTEGER NOT NULL, value TEXT NOT NULL, PRIMARY KEY (scope, kind, ord));")?;
    // The migration markers stay: an old JSON file that shows up again (a downgrade
    // wrote it) reads as the stale thing it is and goes, not as a record to come
    // back over. Its plays can't return either — the pending file the clear removes
    // is the only other place they wait.
    // One transaction, so a clear that fails halfway leaves nothing behind of it
    // (a dropped transaction rolls back) rather than a connection stuck open in one.
    let tx = db.transaction()?;
    tx.execute("DELETE FROM plays", [])?;
    tx.execute("DELETE FROM song_artists WHERE song_id NOT IN (SELECT value FROM listening_signals WHERE kind = 'liked')", [])?;
    tx.execute("DELETE FROM songs WHERE id NOT IN (SELECT value FROM listening_signals WHERE kind = 'liked')", [])?;
    tx.commit()?;
    // Nothing of it stays behind in free pages, the journal, the backup, or damaged
    // files moved aside — each now best-effort on a delete that has landed: what
    // fails of it leaves something behind on a clear that happened, told as that,
    // not as a clear that didn't. (A backup kept would hand the plays back the
    // next time the file's found damaged; free pages unsqueezed hold them yet.)
    // The checkpoint's row says whether it could truncate at all — a reader on
    // the file leaves the journal still holding the deleted pages' images until
    // a later checkpoint, reported as the leftover it is rather than a done
    // squeeze.
    let mut leftover: Option<anyhow::Error> = (|| -> anyhow::Result<()> {
        db.execute_batch("VACUUM;")?;
        let busy: i64 = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        anyhow::ensure!(busy == 0, "the journal couldn't be truncated yet (a reader holds it)");
        Ok(())
    })()
    .err();
    let mut files = vec![dir.join(BACKUP)];
    let mut result = std::fs::read_dir(dir).and_then(|entries| {
        for entry in entries {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with(DAMAGED) {
                files.push(entry.path());
            }
        }
        Ok(())
    });
    // One that can't be deleted doesn't keep the others.
    for file in files {
        if let Err(e) = std::fs::remove_file(file)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            result = result.and(Err(e));
        }
    }
    if let Err(e) = result {
        leftover.get_or_insert(e.into());
    }
    match leftover {
        None => Ok(Clearance::Whole),
        Some(e) => Ok(Clearance::Left(e)),
    }
}

/// How a clear came out: the delete itself failing is an `Err` (the plays may all
/// still be there); what these say is what a landed clear left behind.
enum Clearance {
    /// Nothing of the history stays behind.
    Whole,
    /// The plays are gone, but something of them stayed — a file that wouldn't
    /// delete, free pages that wouldn't squeeze out — the error says what.
    Left(anyhow::Error),
}

/// Every play as a line of JSON, oldest first. Returns how many.
fn export(db: &Connection, path: &Path) -> anyhow::Result<usize> {
    use std::io::Write;
    let temp = path.with_file_name(format!(".ytm-history-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut out = std::io::BufWriter::new(std::fs::OpenOptions::new().write(true).create_new(true).open(&temp)?);
        let mut artists = db.prepare("SELECT name FROM song_artists WHERE song_id = ?1 ORDER BY pos")?;
        let mut plays = db.prepare(
            "SELECT p.started_ms, p.utc_offset_min, p.song_id, s.title, s.album, p.heard_ms, p.length_ms, p.ended, p.context, p.context_id, p.account
             FROM plays p JOIN songs s ON s.id = p.song_id ORDER BY p.started_ms, p.id",
        )?;
        let mut rows = plays.query([])?;
        let mut n = 0;
        while let Some(r) = rows.next()? {
            let song: String = r.get(2)?;
            let names: Vec<String> = artists.query_map([&song], |a| a.get(0))?.collect::<Result<_, _>>()?;
            let heard: i64 = r.get(5)?;
            let length: Option<i64> = r.get(6)?;
            let ended: String = r.get(7)?;
            let line = serde_json::json!({
                "started_ms": r.get::<_, i64>(0)?,
                "utc_offset_min": r.get::<_, i64>(1)?,
                "video_id": song,
                "title": r.get::<_, String>(3)?,
                "artists": names,
                "album": r.get::<_, Option<String>>(4)?,
                "heard_ms": heard,
                "length_ms": length,
                "ended": ended,
                "counted": counts(heard as u64, length.map(|l| l as u64)),
                "skipped": skipped(heard as u64, &ended),
                "context": r.get::<_, Option<String>>(8)?,
                "context_id": r.get::<_, Option<String>>(9)?,
                "account": r.get::<_, Option<String>>(10)?,
            });
            serde_json::to_writer(&mut out, &line)?;
            out.write_all(b"\n")?;
            n += 1;
        }
        out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        std::fs::rename(&temp, path)?;
        anyhow::Ok(n)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// A fresh copy of the history once a week, for a damaged one to be put back from.
fn backup_if_due(db: &Connection, dir: &Path) {
    let backup = dir.join(BACKUP);
    let age = std::fs::metadata(&backup).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if age.is_some_and(|a| a < BACKUP_EVERY) {
        return;
    }
    let any: Option<i64> = db.query_row("SELECT id FROM plays LIMIT 1", [], |r| r.get(0)).optional().ok().flatten();
    if any.is_none() {
        return;
    }
    let temp = dir.join(format!(".history-backup-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        db.execute("VACUUM INTO ?1", [temp.to_string_lossy()])?;
        // (Windows flushes a file only through a handle that may write it.)
        std::fs::OpenOptions::new().write(true).open(&temp)?.sync_all()?;
        std::fs::rename(&temp, &backup)?;
        anyhow::Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&temp);
        log::warn!("history: couldn't back up: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str) -> Song {
        Song { id: id.into(), title: format!("Song {id}"), artists: vec![(Some("UC1".into()), "Artist".into())], album: None, length_ms: Some(200_000), art: None, ..Default::default() }
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ytm-history-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Quits and waits for the writer to finish, however long it takes: `History::quit` gives
    /// up after a while, and a slow one could still be making the file the test opens next.
    fn quit(h: &mut History) {
        let writer = h.thread.take().unwrap();
        h.quit();
        writer.join().unwrap();
    }

    fn plays(db: &Connection) -> Vec<(String, i64, String)> {
        let mut q = db.prepare("SELECT song_id, heard_ms, ended FROM plays ORDER BY id").unwrap();
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().collect::<Result<_, _>>().unwrap()
    }

    #[test]
    fn counted_and_skipped() {
        assert!(counts(100_000, Some(200_000)));
        assert!(!counts(99_999, Some(200_000)));
        // Long songs: four minutes is enough.
        assert!(counts(240_000, Some(3_600_000)));
        // Too short to count at all.
        assert!(!counts(29_000, Some(29_000)));
        assert!(!counts(239_000, None) && counts(240_000, None));
        assert!(skipped(10_000, "changed") && !skipped(10_000, "done") && !skipped(31_000, "changed"));
    }

    #[test]
    fn a_crash_leaves_the_play_ended_crash() {
        let dir = temp_dir();
        {
            let mut db = open(&dir).unwrap();
            let id = begin(&mut db, &song("a"), None, None, 1).unwrap();
            save_heard(&db, id, 42_000).unwrap();
            // Dropped without finishing: the app died.
        }
        let db = open(&dir).unwrap();
        assert_eq!(plays(&db), vec![("a".into(), 42_000, "crash".into())]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn writer_keeps_plays_and_heard_time() {
        let dir = temp_dir();
        let status = Arc::new(AudioStatus::default());
        let mut h = History::start(&dir, status.clone(), true);
        h.begin(1, song("a"), Some("acct".into()), Some(Context { kind: "album", id: Some("MPRE1".into()) }));
        // An A-B jump back: still one play.
        assert!(h.carry_on(2));
        status.mark_listen(2);
        h.frame(2);
        h.played_out();
        // Repeat one: a new play of the same song.
        h.begin(3, song("a"), None, None);
        status.mark_listen(3);
        h.begin(4, song("b"), None, None);
        status.mark_listen(4);
        h.frame(4);
        // Stopped: the app moved to a generation with no play.
        h.frame(5);
        quit(&mut h);
        let db = open(&dir).unwrap();
        let rows = plays(&db);
        assert_eq!(rows.iter().map(|r| (r.0.as_str(), r.2.as_str())).collect::<Vec<_>>(), vec![("a", "done"), ("a", "changed"), ("b", "stopped")]);
        let account: Option<String> = db.query_row("SELECT account FROM plays ORDER BY id LIMIT 1", [], |r| r.get(0)).unwrap();
        assert_eq!(account.as_deref(), Some("acct"));
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_clear_that_leaves_something_still_says_the_plays_are_gone() {
        let dir = temp_dir();
        let status = Arc::new(AudioStatus::default());
        let mut h = History::start(&dir, status.clone(), true);
        h.begin(1, song("a"), None, None);
        status.mark_listen(1);
        h.frame(1);
        // A damaged file that won't delete: the clear lands all the same, and the
        // note says the history is gone with what stayed behind — not a bare
        // failure, which would leave Recap and Home showing the deleted plays.
        std::fs::create_dir(dir.join("history-damaged-0.db")).unwrap();
        h.clear();
        let note = h.notes.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(note, Note::ClearedExcept(_)), "the clear is told as landed with a leftover");
        quit(&mut h);
        let db = open(&dir).unwrap();
        assert!(plays(&db).is_empty(), "the plays are gone from the file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_deferred_play_lands_only_on_its_own_account() {
        let dir = temp_dir();
        let status = Arc::new(AudioStatus::default());
        let mut h = History::start(&dir, status.clone(), true);
        // The play starts while its account's key is still being looked up.
        h.defer(1, song("a"), None, Some("scope".into()));
        status.mark_listen(1);
        // Another account's store doesn't take it; its own does, with the key said.
        h.resume_deferred(Some("other".into()), Some("other".into()));
        h.resume_deferred(Some("key".into()), Some("scope".into()));
        h.frame(1);
        quit(&mut h);
        // Still deferred when the app closes, it's recorded signed-out — with the
        // end any play gets, not a row that just began.
        let mut h = History::start(&dir, status.clone(), true);
        h.defer(2, song("b"), None, Some("scope2".into()));
        status.mark_listen(2);
        quit(&mut h);
        // And one whose song never started playing is dropped, like any other.
        let mut h = History::start(&dir, status, true);
        h.defer(3, song("c"), None, Some("scope".into()));
        quit(&mut h);
        let db = open(&dir).unwrap();
        let rows: Vec<(String, Option<String>, String)> = db
            .prepare("SELECT song_id, account, ended FROM plays ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(
            rows,
            vec![
                ("a".into(), Some("key".into()), "quit".into()),
                ("b".into(), None, "quit".into()),
            ],
            "no row for the never-started one, and none under the other account"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn turning_off_keeps_nothing_and_clear_forgets_all() {
        let dir = temp_dir();
        let status = Arc::new(AudioStatus::default());
        let mut h = History::start(&dir, status.clone(), true);
        h.begin(1, song("a"), None, None);
        h.set_on(false);
        h.begin(2, song("b"), None, None);
        h.set_on(true);
        h.begin(3, song("c"), None, None);
        status.mark_listen(3);
        h.end(End::Changed);
        quit(&mut h);
        let db = open(&dir).unwrap();
        assert_eq!(plays(&db).into_iter().map(|r| r.0).collect::<Vec<_>>(), vec!["c".to_owned()]);
        drop(db);

        let mut h = History::start(&dir, status, true);
        h.clear();
        while !matches!(h.notes.recv_timeout(Duration::from_secs(5)), Ok(Note::Cleared)) {}
        quit(&mut h);
        let db = open(&dir).unwrap();
        assert!(plays(&db).is_empty());
        let songs: i64 = db.query_row("SELECT count(*) FROM songs", [], |r| r.get(0)).unwrap();
        assert_eq!(songs, 0);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_play_that_never_started_isnt_kept() {
        let dir = temp_dir();
        let status = Arc::new(AudioStatus::default());
        let mut h = History::start(&dir, status.clone(), true);
        // Wouldn't play, and was skipped.
        h.begin(1, song("a"), None, None);
        h.frame(1);
        h.begin(2, song("b"), None, None);
        // Started since the last frame.
        status.mark_listen(2);
        h.begin(3, song("c"), None, None);
        // Stopped, and closed, while still loading.
        h.end(End::Stopped);
        h.begin(4, song("d"), None, None);
        quit(&mut h);
        let db = open(&dir).unwrap();
        assert_eq!(plays(&db), vec![("b".into(), 0, "changed".into())]);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_play_nothing_came_after_can_end_another_way() {
        let dir = temp_dir();
        let status = Arc::new(AudioStatus::default());
        let mut h = History::start(&dir, status.clone(), true);
        h.begin(1, song("a"), None, None);
        status.mark_listen(1);
        h.played_out();
        h.plays_on();
        h.begin(2, song("b"), None, None);
        status.mark_listen(2);
        h.played_out();
        quit(&mut h);
        let db = open(&dir).unwrap();
        assert_eq!(plays(&db).into_iter().map(|r| r.2).collect::<Vec<_>>(), vec!["changed".to_owned(), "done".to_owned()]);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn progress_is_written_only_when_theres_more() {
        let dir = temp_dir();
        let mut db = open(&dir).unwrap();
        let id = begin(&mut db, &song("a"), None, None, 1).unwrap();
        let mut row = Row { id, since: 0, saved_ms: 0 };
        save_progress(&db, &mut row, 30_000).unwrap();
        assert_eq!(plays(&db)[0].1, 30_000);
        let writes = db.total_changes();
        // Paused: the same again.
        save_progress(&db, &mut row, 30_000).unwrap();
        assert_eq!(db.total_changes(), writes);
        save_progress(&db, &mut row, 60_000).unwrap();
        assert_eq!(plays(&db)[0].1, 60_000);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_takes_the_backup_and_damaged_files_too() {
        let dir = temp_dir();
        let mut db = open(&dir).unwrap();
        let gone = [BACKUP, "history-damaged-1.db", "history-damaged-1.db-wal", "history-damaged-1.db-shm", "history-damaged-2.db"];
        for name in gone {
            std::fs::write(dir.join(name), b"plays").unwrap();
        }
        // One that can't be deleted as a file is a leftover on a clear that landed:
        // the others still go, and what stayed is said — not a clear that didn't
        // happen, with the plays gone and the app left showing them.
        let stuck = dir.join("history-damaged-0.db");
        std::fs::create_dir(&stuck).unwrap();
        assert!(matches!(clear(&mut db, &dir).unwrap(), Clearance::Left(_)));
        assert!(gone.iter().all(|name| !dir.join(name).exists()));
        std::fs::remove_dir(&stuck).unwrap();
        // A scope that moved to SQLite stays moved: the marker keeps its say over a
        // stale JSON file a downgrade might write after the clear.
        db.execute("INSERT INTO listening_migrated (scope) VALUES ('a1b2')", []).unwrap();
        assert!(matches!(clear(&mut db, &dir).unwrap(), Clearance::Whole));
        assert!(dir.join(FILE).exists());
        let marked: i64 = db.query_row("SELECT count(*) FROM listening_migrated", [], |r| r.get(0)).unwrap();
        assert_eq!(marked, 1, "the migration markers stay");
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_newer_versions_file_is_left_alone() {
        let dir = temp_dir();
        {
            let mut db = open(&dir).unwrap();
            begin(&mut db, &song("a"), None, None, 5).unwrap();
            db.pragma_update(None, "user_version", 99).unwrap();
        }
        std::fs::write(dir.join(BACKUP), b"the backup").unwrap();
        let before = std::fs::read(dir.join(FILE)).unwrap();
        for _ in 0..2 {
            let e = open(&dir).unwrap_err();
            assert!(e.to_string().contains("newer version"), "{e:#}");
            assert_eq!(std::fs::read(dir.join(FILE)).unwrap(), before);
            assert_eq!(std::fs::read(dir.join(BACKUP)).unwrap(), b"the backup");
            assert!(std::fs::read_dir(&dir).unwrap().all(|f| !f.unwrap().file_name().to_string_lossy().starts_with(DAMAGED)));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_writes_a_line_per_play() {
        let dir = temp_dir();
        let mut db = open(&dir).unwrap();
        let id = begin(&mut db, &song("a"), None, None, 5).unwrap();
        finish(&db, id, 150_000, End::Done).unwrap();
        let path = dir.join("out.jsonl");
        assert_eq!(export(&db, &path).unwrap(), 1);
        let line: serde_json::Value = serde_json::from_str(std::fs::read_to_string(&path).unwrap().trim()).unwrap();
        assert_eq!(line["video_id"], "a");
        assert_eq!(line["artists"][0], "Artist");
        assert_eq!(line["counted"], true);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_file_is_put_back_from_the_backup() {
        let dir = temp_dir();
        {
            let mut db = open(&dir).unwrap();
            let id = begin(&mut db, &song("a"), None, None, 5).unwrap();
            finish(&db, id, 1, End::Done).unwrap();
            backup_if_due(&db, &dir);
        }
        assert!(dir.join(BACKUP).exists());
        for ext in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(PathBuf::from(format!("{}{ext}", dir.join(FILE).display())));
        }
        std::fs::write(dir.join(FILE), b"not a database, not at all, garbage garbage garbage garbage").unwrap();
        let db = open(&dir).unwrap();
        assert_eq!(plays(&db).len(), 1);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
