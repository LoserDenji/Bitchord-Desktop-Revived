//! The Listening stats page's data: everything the play history says about one
//! month or one year, worked out from the same events Home's local rows grow
//! from — the port of Mochy's `RecapRepository` (its `aggregate` and the
//! habits/new-finds/repeat extras), reading `crate::listening` instead of a
//! database. Nothing here leaves the machine; the genre names come from iTunes
//! by artist name only, the same lookup Home's genre rows use.
//!
//! Timestamps are real unix seconds here (Mochy's table stores local time as
//! if it were UTC), so the wall clock of a play comes back by asking the
//! system's zone for each timestamp — the day, weekday and hour buckets are
//! the listener's own, DST shifts included.

use std::collections::HashMap;

use crate::model::Track;

/// The period a page of stats is about: one month, or a whole year.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct StatsRange {
    pub kind: Kind,
    pub year: i32,
    /// 1..=12; January when the range is a whole year.
    pub month: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Kind {
    #[default]
    Month,
    Year,
}

impl StatsRange {
    pub fn month_of(year: i32, month: u32) -> Self {
        Self { kind: Kind::Month, year, month }
    }

    pub fn year_of(year: i32) -> Self {
        Self { kind: Kind::Year, year, month: 1 }
    }

    /// The period's first day.
    pub fn start(&self) -> Civil {
        match self.kind {
            Kind::Month => Civil { y: self.year, m: self.month, d: 1 },
            Kind::Year => Civil { y: self.year, m: 1, d: 1 },
        }
    }

    /// Days in the month, or 12 for a year: how many buckets [`ListeningStats::bucket_ms`] has.
    pub fn bucket_count(&self) -> usize {
        match self.kind {
            Kind::Month => days_in_month(self.year, self.month),
            Kind::Year => 12,
        }
    }

    /// The period before this one.
    pub fn previous(&self) -> Self {
        match self.kind {
            Kind::Month => {
                let (y, m) = if self.month == 1 { (self.year - 1, 12) } else { (self.year, self.month - 1) };
                Self::month_of(y, m)
            }
            Kind::Year => Self::year_of(self.year - 1),
        }
    }

    /// What the page calls the period: "October", or "2026" for a whole year.
    pub fn label(&self) -> String {
        match self.kind {
            Kind::Month => month_full(self.month).into(),
            Kind::Year => self.year.to_string(),
        }
    }

    /// The period's days as epoch days, end-exclusive.
    fn day_span(&self) -> (i64, i64) {
        let start = self.start().epoch_day();
        let until = match self.kind {
            Kind::Month => Civil { y: self.year, m: self.month + 1, d: 1 }.epoch_day(),
            Kind::Year => Civil { y: self.year + 1, m: 1, d: 1 }.epoch_day(),
        };
        (start, until)
    }
}

/// A song as the stats name it: what it is, and what it got of listening.
#[derive(Clone, Debug)]
pub struct StatSong {
    pub track: Track,
    /// Seconds of it that played in the period.
    pub played: u64,
    pub plays: usize,
}

/// An artist as the stats rank them: what played of theirs, and their picture.
#[derive(Clone, Debug)]
pub struct StatArtist {
    pub name: String,
    /// The browse id, when the play history knows one.
    pub id: Option<String>,
    /// Seconds of their music that played in the period.
    pub played: u64,
    pub plays: usize,
    /// A cover off one of their songs, for the circle beside the name.
    pub thumbs: Vec<crate::model::Thumb>,
    /// The song of theirs played the most in the period.
    pub top_song: Option<StatSong>,
}

/// The one day a single song got played the most, when it's at least a few times.
#[derive(Clone, Debug)]
pub struct RepeatDay {
    pub song: StatSong,
    /// The day it happened, as the tooltip spells it ("wed, nov 19").
    pub when: String,
    pub plays: usize,
}

/// When and how steadily the listening happened, for the habits card.
#[derive(Clone, Debug, Default)]
pub struct ListeningHabits {
    pub active_days: usize,
    pub elapsed_days: usize,
    pub longest_streak: usize,
    /// The biggest day, as the tooltip spells it; empty when nothing played.
    pub biggest_day: String,
    pub biggest_day_ms: u64,
    pub longest_session_ms: u64,
    /// The sitting's first play, as "nov 19, 3:24 PM" spells it; empty when unknown.
    pub longest_session_start: String,
}

/// Everything a period's events say, in the shape the page draws.
#[derive(Clone, Debug)]
pub struct ListeningStats {
    pub range: StatsRange,
    pub total_ms: u64,
    pub plays: usize,
    pub song_count: usize,
    pub artist_count: usize,
    pub album_count: usize,
    /// Most played first (by plays, then time), up to [`MAX_SONGS`].
    pub top_songs: Vec<StatSong>,
    /// Most listened first (by time), up to [`MAX_ARTISTS`].
    pub top_artists: Vec<StatArtist>,
    /// Listening seconds per weekday, Monday first.
    pub weekday_ms: [u64; 7],
    /// Listening seconds per hour of the day, 0..23.
    pub hour_ms: [u64; 24],
    /// Listening seconds per day of the month, or per month of the year.
    pub bucket_ms: Vec<u64>,
    pub habits: Option<ListeningHabits>,
    /// Songs whose first play in the history kept here falls in this period, best
    /// first, with how many there were.
    pub new_songs: Vec<StatSong>,
    pub new_song_count: usize,
    pub new_ms: u64,
    pub repeat: Option<RepeatDay>,
    /// The period before this one, `None` when nothing was played then; partial
    /// means only up to the same day of it (a running month held against its
    /// own stretch of the one before, or every month would look like a slump).
    pub previous_total_ms: Option<u64>,
    pub previous_is_partial: bool,
}

/// Songs and artists to keep in the top lists.
pub const MAX_SONGS: usize = 20;
pub const MAX_ARTISTS: usize = 25;

impl ListeningStats {
    pub fn is_empty(&self) -> bool {
        self.plays == 0
    }
}

/// One play's wall clock, in the listener's zone: what Mochy reads straight
/// out of its stored local time.
struct WallClock {
    day: i64,
    /// 1..=7, Monday first (Mochy's `DayOfWeek.value`).
    weekday: usize,
    /// 0..=23.
    hour: usize,
    day_of_month: usize,
    month: usize,
    year: i32,
    minute: u32,
}

/// The zone's offset at `at`, east of UTC in seconds, the DST answer included —
/// Unix's own `localtime_r`.
#[cfg(unix)]
fn zone_offset_secs(at: u64) -> i64 {
    // SAFETY: localtime_r fills the out-parameter from a valid time_t.
    unsafe {
        let t = at as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() { 0 } else { tm.tm_gmtoff }
    }
}

/// Windows has no `localtime_r`; its own conversion (`SystemTimeToTzSpecificLocalTime`,
/// which Windows' own `localtime` builds on) answers for the zone in force,
/// so the offset comes back as the local minus UTC instants.
#[cfg(windows)]
fn zone_offset_secs(at: u64) -> i64 {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
    // SAFETY: plain Win32 structs on the stack; the calls only read and fill them.
    unsafe {
        // Unix seconds to FILETIME: the Windows epoch is 1601-01-01, 100 ns ticks.
        let ticks = (at as i64 + 11_644_473_600) * 10_000_000;
        let utc_ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        let mut utc = SYSTEMTIME::default();
        if FileTimeToSystemTime(&utc_ft, &mut utc).is_err() {
            return 0;
        }
        let mut local = SYSTEMTIME::default();
        if SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err() {
            return 0;
        }
        let mut local_ft = FILETIME::default();
        if SystemTimeToFileTime(&local, &mut local_ft).is_err() {
            return 0;
        }
        let file = |ft: &FILETIME| (ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64;
        (file(&local_ft) as i64 - file(&utc_ft) as i64) / 10_000_000
    }
}

/// The event's own civil time, by the system's zone (DST shifts included):
/// calendar arithmetic over the zone's own offset, the same on every platform.
fn wall_clock(at: u64) -> WallClock {
    let local = at as i64 + zone_offset_secs(at);
    let day = local.div_euclid(86_400);
    let secs_of_day = local.rem_euclid(86_400);
    let c = civil_from_epoch_day(day);
    WallClock {
        day,
        // 1970-01-01 was a Thursday: Monday-first weekday 4.
        weekday: (day + 3).rem_euclid(7) as usize + 1,
        hour: (secs_of_day / 3600) as usize,
        day_of_month: c.d as usize,
        month: c.m as usize,
        year: c.y,
        minute: ((secs_of_day % 3600) / 60) as u32,
    }
}

/// Everything the events of `range` say, with the extras behind the cards.
///
/// The events are the ones the listening history kept (each a whole play) —
/// seeded stand-ins aside, which are Home's taste, not listening that happened;
/// the history kept is capped, so "played before" reaches only as far back as
/// the store does (a song counts as new when no earlier play of it survived
/// in it).
pub fn aggregate(listening: &crate::listening::Listening, range: StatsRange, today: Civil) -> ListeningStats {
    let (from, until) = range.day_span();
    // One zone answer per event is plenty: the history holds whole plays, each
    // minutes apart from the next, so their offsets agree.
    let local_at = |e: &crate::listening::Event| local_day(e.at);
    let events: Vec<&crate::listening::Event> = listening
        .events
        .iter()
        .filter(|e| {
            let day = local_at(e);
            !e.seed && day >= from && day < until
        })
        .collect();

    // What was played before the period: ids only, one pass over everything.
    // A seeded stand-in isn't a play that happened, so one of it before the
    // period doesn't hold its song out of the period's new finds.
    let mut played_before: std::collections::HashSet<&str> = Default::default();
    for e in &listening.events {
        let day = local_at(e);
        if !e.seed && day < from {
            played_before.insert(e.track.id.as_str());
        }
    }

    struct Acc {
        ms: u64,
        plays: usize,
        /// Where its track lives in `events`, so the row names the song the
        /// numbers belong to (a repeat before a new song's first play would
        /// otherwise shift every later slot).
        first: usize,
    }
    let mut per_song: Vec<Acc> = Default::default();
    let mut by_id: HashMap<&str, usize> = Default::default();
    let mut weekday = [0u64; 7];
    let mut hour = [0u64; 24];
    let mut buckets = vec![0u64; range.bucket_count()];
    let mut total = 0u64;
    let mut albums: std::collections::HashSet<&str> = Default::default();
    for (i, e) in events.iter().enumerate() {
        let ms = (e.played as u64) * 1000;
        total += ms;
        let slot = *by_id.entry(e.track.id.as_str()).or_insert(per_song.len());
        if slot == per_song.len() {
            per_song.push(Acc { ms, plays: 1, first: i });
        } else {
            per_song[slot].ms += ms;
            per_song[slot].plays += 1;
        }
        if let Some(a) = e.track.album.as_ref().filter(|a| a.id.is_some()) {
            albums.insert(a.id.as_deref().unwrap_or_default());
        }
        let at = wall_clock(e.at);
        weekday[at.weekday - 1] += ms;
        hour[at.hour] += ms;
        let bucket = match range.kind {
            Kind::Month => at.day_of_month - 1,
            Kind::Year => at.month - 1,
        };
        if bucket < buckets.len() {
            buckets[bucket] += ms;
        }
    }

    // Best first: plays, then time.
    let order = |a: &Acc, b: &Acc| b.plays.cmp(&a.plays).then(b.ms.cmp(&a.ms));
    let mut songs: Vec<StatSong> = per_song
        .into_iter()
        .map(|acc| StatSong { track: events[acc.first].track.clone(), played: acc.ms / 1000, plays: acc.plays })
        .collect();
    songs.sort_by(|a, b| order(&Acc { ms: a.played * 1000, plays: a.plays, first: 0 }, &Acc { ms: b.played * 1000, plays: b.plays, first: 0 }));

    // One artist can come back under a few ids like a channel, a topic channel or
    // a local tag, so they're merged by name or the same person could take two
    // places in the top 10.
    struct ArtistAcc {
        name: String,
        id: Option<String>,
        thumbs: Vec<crate::model::Thumb>,
        ms: u64,
        plays: usize,
        songs: Vec<StatSong>,
    }
    let mut per_artist: Vec<ArtistAcc> = Default::default();
    let mut by_artist: HashMap<String, usize> = Default::default();
    for s in &songs {
        let mut seen: std::collections::HashSet<String> = Default::default();
        for a in &s.track.artists {
            let key = a.name.trim().to_lowercase();
            if key.is_empty() || !seen.insert(key.clone()) {
                continue;
            }
            let i = *by_artist.entry(key.clone()).or_insert(per_artist.len());
            if i == per_artist.len() {
                per_artist.push(ArtistAcc { name: a.name.trim().to_owned(), id: a.id.clone(), thumbs: s.track.thumbs.clone(), ms: 0, plays: 0, songs: Vec::new() });
            }
            let acc = &mut per_artist[i];
            acc.ms += s.played * 1000;
            acc.plays += s.plays;
            acc.songs.push(s.clone());
            if acc.thumbs.is_empty() {
                acc.thumbs = s.track.thumbs.clone();
            }
            if acc.id.is_none() {
                acc.id = a.id.clone();
            }
        }
    }
    per_artist.sort_by(|a, b| b.ms.cmp(&a.ms));
    let top_artists: Vec<StatArtist> = per_artist
        .into_iter()
        .take(MAX_ARTISTS)
        .map(|a| {
            let mut songs = a.songs;
            songs.sort_by(|x, y| y.plays.cmp(&x.plays).then(y.played.cmp(&x.played)));
            StatArtist {
                name: a.name,
                id: a.id,
                played: a.ms / 1000,
                plays: a.plays,
                thumbs: a.thumbs,
                top_song: songs.into_iter().next(),
            }
        })
        .collect();
    let artist_count = by_artist.len();

    let mut stats = ListeningStats {
        range,
        total_ms: total,
        plays: events.len(),
        song_count: by_id.len(),
        artist_count,
        album_count: albums.len(),
        top_songs: songs.iter().take(MAX_SONGS).cloned().collect(),
        top_artists,
        weekday_ms: weekday,
        hour_ms: hour,
        bucket_ms: buckets,
        habits: None,
        new_songs: Vec::new(),
        new_song_count: 0,
        new_ms: 0,
        repeat: None,
        previous_total_ms: None,
        previous_is_partial: false,
    };
    if stats.is_empty() {
        return stats;
    }

    // The extras, from the same plays: habits, new finds, the song on repeat.
    let mut day_ms: HashMap<i64, u64> = Default::default();
    let mut day_song_plays: HashMap<i64, HashMap<String, usize>> = Default::default();
    let mut sorted: Vec<&crate::listening::Event> = events.clone();
    sorted.sort_by_key(|e| e.at);
    for e in &sorted {
        let at = wall_clock(e.at);
        *day_ms.entry(at.day).or_default() += (e.played as u64) * 1000;
        *day_song_plays.entry(at.day).or_default().entry(e.track.id.clone()).or_default() += 1;
    }

    stats.habits = Some(habits_of(range, &sorted, &day_ms, today));

    // A song counts as new when no earlier play of it survives in the history
    // kept here — the store's cap can have dropped one, so this is the history's
    // word, not the listener's whole life. The songs are already best first.
    let new_songs: Vec<StatSong> = songs.iter().filter(|s| !played_before.contains(s.track.id.as_str())).cloned().collect();
    stats.new_song_count = new_songs.len();
    stats.new_ms = new_songs.iter().map(|s| s.played * 1000).sum();
    stats.new_songs = new_songs.into_iter().take(10).collect();

    // The one day one song got played the most, when it's at least three
    // times. Ties go to the later day, then to the better-ranked song, so
    // what wins never depends on how the maps happened to hash.
    let rank_of = |id: &str| songs.iter().position(|s| s.track.id == id).unwrap_or(usize::MAX);
    let mut flat: Vec<(usize, i64, &str, usize)> = day_song_plays
        .iter()
        .flat_map(|(day, counts)| counts.iter().map(move |(id, n)| (*day, id.as_str(), *n)))
        .filter(|(_, _, n)| *n >= 3)
        .map(|(day, id, n)| (rank_of(id), day, id, n))
        .collect();
    flat.sort_by(|a, b| b.3.cmp(&a.3).then(b.1.cmp(&a.1)).then(a.0.cmp(&b.0)));
    stats.repeat = flat.first().map(|&(_, day, id, n)| {
        let song = songs.iter().find(|s| s.track.id == id).expect("ranked songs come from the same events");
        RepeatDay { song: song.clone(), when: short_day(day), plays: n }
    });

    // How the period compares with the one before: held against its own stretch
    // while it's still running (see `previous_total_ms`).
    let running = today.epoch_day() >= from && today.epoch_day() < until;
    let previous = range.previous();
    let (p_from, p_until) = previous.day_span();
    let until = if running {
        // The same number of days into it, not past this period's start.
        (p_from + (today.epoch_day() - from) + 1).min(from)
    } else {
        from
    };
    let mut prev_total = 0u64;
    let mut prev_any = false;
    for e in &listening.events {
        if e.seed {
            continue;
        }
        let day = local_day(e.at);
        if day >= p_from && day < until.min(p_until) {
            prev_total += (e.played as u64) * 1000;
            prev_any = true;
        }
    }
    if prev_any {
        stats.previous_total_ms = Some(prev_total);
        stats.previous_is_partial = running;
    }
    stats
}

/// Plays closer than this (on top of the song itself) count as one sitting.
const SESSION_GAP_MS: u64 = 10 * 60_000;

fn habits_of(range: StatsRange, sorted: &[&crate::listening::Event], day_ms: &HashMap<i64, u64>, today: Civil) -> ListeningHabits {
    let (from, until) = range.day_span();
    let last_day = (until - 1).min(today.epoch_day().max(from));
    let elapsed = (last_day - from + 1).max(1) as usize;

    // The streak walk needs the days in order: a HashMap's keys come back in
    // whatever order they hashed to, and a shuffled run would count every day
    // as its own streak.
    let mut streak = 0;
    let mut best = 0;
    let mut previous: Option<i64> = None;
    let mut days: Vec<i64> = day_ms.keys().copied().collect();
    days.sort_unstable();
    for day in days {
        streak = match previous {
            Some(p) if day == p + 1 => streak + 1,
            _ => 1,
        };
        best = best.max(streak);
        previous = Some(day);
    }

    // A play's stored time is when it started, so the gap runs from the previous
    // play's end — the moment its audio last sounded, which a pause pushed as
    // much past `at + played` as it stood still; the stores from before that
    // moment was kept fall back on the estimate. The next play's own length is
    // no part of how long the quiet after the last one was.
    let mut session_ms = 0u64;
    let mut session_start = sorted.first().map(|e| e.at).unwrap_or(0);
    let mut longest_ms = 0u64;
    let mut longest_start = session_start;
    for (i, e) in sorted.iter().enumerate() {
        if i > 0 {
            let prev = sorted[i - 1];
            let gap = e.at.saturating_sub(prev.last_at.unwrap_or(prev.at + prev.played as u64)) * 1000;
            if gap > SESSION_GAP_MS {
                session_ms = 0;
                session_start = e.at;
            }
        }
        session_ms += (e.played as u64) * 1000;
        if session_ms > longest_ms {
            longest_ms = session_ms;
            longest_start = session_start;
        }
    }

    let biggest = day_ms.iter().max_by_key(|(_, ms)| **ms);
    ListeningHabits {
        active_days: day_ms.values().filter(|ms| **ms > 0).count(),
        elapsed_days: elapsed,
        longest_streak: best,
        biggest_day: biggest.map(|(d, _)| short_day(*d)).unwrap_or_default(),
        biggest_day_ms: biggest.map(|(_, ms)| *ms).unwrap_or(0),
        longest_session_ms: longest_ms,
        longest_session_start: if longest_ms > 0 { short_at(longest_start) } else { String::new() },
    }
}

/// "wed, nov 19" style, the way the chart's tooltip names a day.
pub fn short_day(epoch_day: i64) -> String {
    let c = civil_from_epoch_day(epoch_day);
    format!("{}, {} {}", weekday_short(c), month_short(c.m), c.d)
}

/// "nov 19, 3:24 PM" style, for the longest sitting's first play.
fn short_at(at: u64) -> String {
    let w = wall_clock(at);
    format!("{} {}, {}", month_short(w.month as u32), w.day_of_month, time_label(at))
}

/// "3:24 PM" style, the localized short time of a moment in the listener's zone.
pub fn time_label(at: u64) -> String {
    let w = wall_clock(at);
    let (h, half) = match w.hour {
        0 => (12, "AM"),
        1..=11 => (w.hour, "AM"),
        12 => (12, "PM"),
        _ => (w.hour - 12, "PM"),
    };
    format!("{h}:{:02} {half}", w.minute)
}

/// The day `at` falls in by the listener's wall clock — the same day the
/// buckets and month spans count, where `at / 86_400` alone would be UTC's.
pub fn local_day(at: u64) -> i64 {
    (at as i64 + zone_offset_secs(at)).div_euclid(86_400)
}

/// An hour of the day as the chart labels it ("12 AM", "6 AM", "12 PM", "6 PM").
pub fn hour_label(h: usize) -> String {
    let (h, half) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    format!("{h} {half}")
}

pub fn month_full(m: u32) -> &'static str {
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"][(m - 1) as usize]
}

pub fn month_short(m: u32) -> &'static str {
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(m - 1) as usize]
}

/// Monday-first weekday names, the way the bars label them (narrow on the phone,
/// full here where the row has room).
pub fn weekday_full(i: usize) -> &'static str {
    ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"][i]
}

fn weekday_short(c: Civil) -> &'static str {
    // 1970-01-01 was a Thursday (weekday 4, Monday first).
    let wd = (c.epoch_day() + 3).rem_euclid(7) as usize;
    ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][wd]
}

/// A calendar date, with the conversions the buckets and spans need.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Civil {
    pub y: i32,
    pub m: u32,
    pub d: u32,
}

impl Civil {
    /// Days since 1970-01-01 (Howard Hinnant's `days_from_civil`).
    pub fn epoch_day(&self) -> i64 {
        let y = if self.m <= 2 { self.y - 1 } else { self.y } as i64;
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let mp = ((self.m as i64) + 9) % 12;
        let doy = (153 * mp + 2) / 5 + (self.d as i64) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }
}

/// The date `epoch_day` days after 1970-01-01 (Howard Hinnant's `civil_from_days`).
pub fn civil_from_epoch_day(epoch_day: i64) -> Civil {
    let z = epoch_day + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    Civil { y: (y + if m <= 2 { 1 } else { 0 }) as i32, m: m as u32, d: d as u32 }
}

pub fn days_in_month(year: i32, month: u32) -> usize {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            // Gregorian leap years only; every year the page can name is one.
            if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) { 29 } else { 28 }
        }
    }
}

/// "3h 05m" for a tooltip, "45m" when under an hour.
pub fn short_duration(ms: u64) -> String {
    let m = ms / 60_000;
    if m >= 60 {
        format!("{}h {:02}m", m / 60, m % 60)
    } else {
        format!("{m}m")
    }
}

/// Hours with one decimal ("3.4"), for the weekday and hour rows.
pub fn format_hours_decimal(ms: u64) -> String {
    let tenths = ms / 360_000;
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// One genre's share of the period's listening time, biggest first.
#[derive(Clone, Debug)]
pub struct GenreShare {
    pub name: String,
    pub fraction: f32,
    pub play_time_ms: u64,
}

/// The genre shares of `artists`' listening time, by the artist names iTunes
/// knows a genre for; `None` when none could be named (offline, or nobody
/// answered). `look_up` is the iTunes ask, shared with Home's genre rows.
/// Every genre there is, so the donut's shares cover the whole ring; any cap
/// on the ranking shown belongs to the list that shows it.
pub fn genre_shares(artists: &[StatArtist], known: &HashMap<String, String>) -> Option<Vec<GenreShare>> {
    let mut totals: Vec<(String, u64)> = Vec::new();
    for artist in artists {
        let key = artist.name.trim().to_lowercase();
        let Some(genre) = known.get(&key) else { continue };
        match totals.iter_mut().find(|(g, _)| g == genre) {
            Some(slot) => slot.1 += artist.played * 1000,
            None => totals.push((genre.clone(), artist.played * 1000)),
        }
    }
    let sum: u64 = totals.iter().map(|(_, t)| t).sum();
    if sum == 0 {
        return None;
    }
    totals.sort_by(|a, b| b.1.cmp(&a.1));
    Some(totals.into_iter().map(|(name, t)| GenreShare { name, fraction: t as f32 / sum as f32, play_time_ms: t }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listening::Listening;
    use crate::model::{Link, Thumb};

    fn song(id: &str, artist: &str, dur: Option<u32>) -> Track {
        Track {
            id: id.into(),
            title: id.into(),
            artists: vec![Link { name: artist.into(), id: Some(artist.into()) }],
            album: Some(Link { name: format!("{artist} album"), id: Some(format!("{artist}-album")) }),
            duration: dur,
            thumbs: vec![Thumb { url: format!("https://example/{id}.jpg"), width: 120, height: 120 }],
            ..Default::default()
        }
    }

    fn event(id: &str, artist: &str, at: u64, played: u32) -> crate::listening::Event {
        crate::listening::Event { track: song(id, artist, Some(200)), at, played, seed: false, last_at: None }
    }

    /// The UTC instant whose wall clock, in whatever zone this box runs, reads
    /// as the given civil time — so the buckets are what the test says whatever
    /// the zone (a naive timestamp would land a day off at some offsets).
    fn secs(civil_at: (i32, u32, u32, u32), mins: u32) -> u64 {
        let naive = Civil { y: civil_at.0, m: civil_at.1, d: civil_at.2 }.epoch_day() as u64 * 86_400 + civil_at.3 as u64 * 3600 + mins as u64 * 60;
        (naive as i64 - zone_offset_secs(naive)) as u64
    }

    #[test]
    fn a_month_buckets_by_day_and_names_its_top_song() {
        let mut l = Listening::default();
        // three listens through the third of the month, one more late on the fourth
        for i in 0..3 {
            l.events.push_back(event("a", "X", secs((2026, 11, 3, 9 + i), 0), 180));
        }
        l.events.push_back(event("b", "Y", secs((2026, 11, 4, 22), 30), 100));
        let s = aggregate(&l, StatsRange::month_of(2026, 11), Civil { y: 2026, m: 11, d: 30 });
        assert_eq!(s.plays, 4);
        assert_eq!(s.song_count, 2);
        assert_eq!(s.top_songs[0].track.id, "a");
        assert_eq!(s.top_songs[0].plays, 3);
        assert_eq!(s.bucket_ms.len(), 30);
        assert_eq!(s.bucket_ms[2], 540_000);
        assert_eq!(s.bucket_ms[3], 100_000);
        assert_eq!(s.weekday_ms.iter().sum::<u64>(), s.total_ms);
        assert_eq!(s.hour_ms.iter().sum::<u64>(), s.total_ms);
        // habits: four listens over two days
        let h = s.habits.unwrap();
        assert_eq!(h.active_days, 2);
        assert_eq!(h.elapsed_days, 30);
    }

    #[test]
    fn artists_merge_by_name_and_carry_their_top_song() {
        let mut l = Listening::default();
        l.events.push_back(event("a", "X", secs((2026, 11, 3, 10), 0), 180));
        l.events.push_back(event("b", "x ", secs((2026, 11, 3, 10), 0), 120)); // same artist, other case
        let s = aggregate(&l, StatsRange::month_of(2026, 11), Civil { y: 2026, m: 11, d: 30 });
        assert_eq!(s.artist_count, 1);
        assert_eq!(s.top_artists[0].plays, 2);
        assert_eq!(s.top_artists[0].top_song.as_ref().unwrap().track.id, "a");
    }

    #[test]
    fn a_song_first_played_in_the_period_is_new() {
        let mut l = Listening::default();
        l.events.push_back(event("old", "X", secs((2026, 10, 5, 10), 0), 200));
        l.events.push_back(event("new", "X", secs((2026, 11, 5, 10), 0), 200));
        let s = aggregate(&l, StatsRange::month_of(2026, 11), Civil { y: 2026, m: 11, d: 30 });
        assert_eq!(s.new_song_count, 1);
        assert_eq!(s.new_songs[0].track.id, "new");
        assert_eq!(s.new_ms, 200_000);
    }

    #[test]
    fn a_seeded_stand_in_before_the_period_isnt_an_earlier_play() {
        let mut l = Listening::default();
        // the stand-in says the song is taste, not that it was ever played
        // here — its first measured play is still a first play.
        let mut stand = event("seeded", "X", secs((2026, 10, 3, 9), 0), 180);
        stand.seed = true;
        l.events.push_back(stand);
        l.events.push_back(event("seeded", "X", secs((2026, 11, 3, 10), 0), 200));
        let s = aggregate(&l, StatsRange::month_of(2026, 11), Civil { y: 2026, m: 11, d: 30 });
        assert_eq!(s.new_song_count, 1);
        assert_eq!(s.new_songs[0].track.id, "seeded");
    }

    #[test]
    fn three_plays_of_one_song_on_one_day_make_the_repeat() {
        let mut l = Listening::default();
        for _ in 0..3 {
            l.events.push_back(event("a", "X", secs((2026, 11, 7, 9), 0), 200));
        }
        let s = aggregate(&l, StatsRange::month_of(2026, 11), Civil { y: 2026, m: 11, d: 30 });
        let r = s.repeat.unwrap();
        assert_eq!(r.plays, 3);
        assert_eq!(r.song.track.id, "a");
        assert!(r.when.contains("Nov"));
    }

    #[test]
    fn a_running_month_holds_against_its_own_stretch_of_the_last() {
        let mut l = Listening::default();
        // last month: ten minutes every day, all month.
        for d in 1..=30 {
            l.events.push_back(event("old", "X", secs((2026, 10, d, 10), 0), 600));
        }
        // this month: ten minutes every day, the first five.
        for d in 1..=5 {
            l.events.push_back(event("a", "X", secs((2026, 11, d, 10), 0), 600));
        }
        let s = aggregate(&l, StatsRange::month_of(2026, 11), Civil { y: 2026, m: 11, d: 5 });
        // only the first five days of October count: 50 minutes, not 300.
        assert_eq!(s.previous_total_ms, Some(5 * 600_000));
        assert!(s.previous_is_partial);
    }

    #[test]
    fn a_past_month_compares_against_the_whole_one_before() {
        let mut l = Listening::default();
        // the whole September, and one October play so the month isn't empty.
        for d in 1..=30 {
            l.events.push_back(event("old", "X", secs((2026, 9, d, 10), 0), 600));
        }
        l.events.push_back(event("a", "X", secs((2026, 10, 2, 10), 0), 600));
        let s = aggregate(&l, StatsRange::month_of(2026, 10), Civil { y: 2026, m: 11, d: 5 });
        assert_eq!(s.previous_total_ms, Some(30 * 600_000));
        assert!(!s.previous_is_partial);
    }

    #[test]
    fn the_sitting_breaks_on_a_long_gap() {
        let mut l = Listening::default();
        l.events.push_back(event("a", "X", secs((2026, 11, 3, 9), 0), 300));
        l.events.push_back(event("b", "X", secs((2026, 11, 3, 9), 20), 300)); // 20 min later: new sitting
        let s = aggregate(&l, StatsRange::month_of(2026, 11), Civil { y: 2026, m: 11, d: 30 });
        assert_eq!(s.habits.unwrap().longest_session_ms, 300_000);
    }

    #[test]
    fn the_next_plays_length_doesnt_extend_the_last_sitting() {
        let mut l = Listening::default();
        // the first play ran five minutes; nineteen minutes later a long one starts.
        // The quiet after the first is fourteen minutes — a new sitting whatever
        // the second song weighs.
        l.events.push_back(event("a", "X", secs((2026, 11, 3, 9), 0), 300));
        l.events.push_back(event("b", "X", secs((2026, 11, 3, 9), 19), 600));
        let s = aggregate(&l, StatsRange::month_of(2026, 11), Civil { y: 2026, m: 11, d: 30 });
        assert_eq!(s.habits.unwrap().longest_session_ms, 600_000);
    }

    #[test]
    fn a_pause_between_plays_isnt_quiet_after_the_last_one() {
        let mut l = Listening::default();
        // the first play started at nine and five minutes of it sounded, then
        // it stood still twenty; the second began two minutes after it went
        // quiet — one sitting, where the start-plus-played estimate would
        // read twenty-two minutes of quiet and split it.
        let start = secs((2026, 11, 3, 9), 0);
        let mut first = event("a", "X", start, 300);
        first.last_at = Some(start + 25 * 60);
        let mut second = event("b", "X", start + 27 * 60, 300);
        second.last_at = Some(start + 32 * 60);
        l.events.push_back(first);
        l.events.push_back(second);
        let s = aggregate(&l, StatsRange::month_of(2026, 11), Civil { y: 2026, m: 11, d: 30 });
        assert_eq!(s.habits.unwrap().longest_session_ms, 600_000);
    }

    #[test]
    fn seeded_standins_are_not_listening_that_happened() {
        let mut l = Listening::default();
        let mut stand = event("seeded", "X", secs((2026, 11, 3, 9), 0), 180);
        stand.seed = true;
        l.events.push_back(stand);
        l.events.push_back(event("a", "X", secs((2026, 11, 3, 10), 0), 100));
        let s = aggregate(&l, StatsRange::month_of(2026, 11), Civil { y: 2026, m: 11, d: 30 });
        assert_eq!(s.plays, 1);
        assert_eq!(s.total_ms, 100_000);
        assert_eq!(s.song_count, 1);
        assert_eq!(s.habits.unwrap().active_days, 1);
    }

    #[test]
    fn genre_shares_cover_every_genre_there_is() {
        let mut l = Listening::default();
        for i in 0..12 {
            l.events.push_back(event(&format!("s{i}"), &format!("A{i}"), secs((2026, 11, 3, 10), 0), 100));
        }
        let s = aggregate(&l, StatsRange::month_of(2026, 11), Civil { y: 2026, m: 11, d: 30 });
        let known: HashMap<String, String> =
            (0..12).map(|i| (format!("a{i}"), format!("G{i}"))).collect();
        let shares = genre_shares(&s.top_artists, &known).unwrap();
        assert_eq!(shares.len(), 12);
        let whole: f32 = shares.iter().map(|s| s.fraction).sum();
        assert!((whole - 1.0).abs() < 0.01, "the donut gets the whole ring");
    }

    #[test]
    fn the_longest_streak_counts_days_in_a_row() {
        let mut l = Listening::default();
        for d in [2, 3, 4, 10, 11] {
            l.events.push_back(event("a", "X", secs((2026, 11, d, 10), 0), 60));
        }
        let s = aggregate(&l, StatsRange::month_of(2026, 11), Civil { y: 2026, m: 11, d: 30 });
        assert_eq!(s.habits.unwrap().longest_streak, 3);
    }

    #[test]
    fn genre_shares_weigh_by_listening_time() {
        let mut l = Listening::default();
        l.events.push_back(event("a", "Alpha", secs((2026, 11, 3, 10), 0), 300));
        l.events.push_back(event("b", "Beta", secs((2026, 11, 3, 10), 0), 100));
        let s = aggregate(&l, StatsRange::month_of(2026, 11), Civil { y: 2026, m: 11, d: 30 });
        let known: HashMap<String, String> = [("alpha", "Pop"), ("beta", "Rock")].into_iter().map(|(k, v)| (k.into(), v.into())).collect();
        let shares = genre_shares(&s.top_artists, &known).unwrap();
        assert_eq!(shares[0].name, "Pop");
        assert!((shares[0].fraction - 0.75).abs() < 0.01);
        let none: HashMap<String, String> = Default::default();
        assert!(genre_shares(&s.top_artists, &none).is_none());
    }

    #[test]
    fn civil_round_trips_and_counts_leap_february() {
        for d in -1000..1000 {
            let c = civil_from_epoch_day(d);
            assert_eq!(c.epoch_day(), d);
        }
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2026, 11), 30);
        // 1970-01-01 was a Thursday.
        let c = civil_from_epoch_day(0);
        assert_eq!(c.y, 1970);
        let thursday = Civil { y: 1970, m: 1, d: 1 };
        let wd = (thursday.epoch_day() + 3).rem_euclid(7) as usize;
        assert_eq!(["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][wd], "Thu");
    }
}
