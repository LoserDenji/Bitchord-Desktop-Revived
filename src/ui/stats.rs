//! The Listening stats page: the port of Mochy's `StatsScreen` — its ruler of
//! months, the cards that open into the detail behind them, and its charts —
//! reading `crate::listening_stats`. Everything here is drawn from the play
//! history on this machine; the genre names are asked of iTunes by artist name
//! only, the same ask Home's genre rows make. The page keeps Mochy's own black:
//! its ink, accent and card greys are constants here, not the theme's, so it
//! reads the same whatever the app's theme.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use super::widgets::paint_cover;
use super::App;
use crate::listening_stats::{self, Civil, GenreShare, Kind, ListeningHabits, ListeningStats, StatArtist, StatSong, StatsRange};
use crate::theme;

// ------------------------------------------------------------------ palette

/// Mochy's stats ink, accent and greys, exactly as its `StatsCharts`/`StatsScreen` name them.
const INK: Color32 = Color32::from_rgb(255, 255, 255);
const INK_SECONDARY: Color32 = Color32::from_rgb(0xB8, 0xB8, 0xB8);
const INK_MUTED: Color32 = Color32::from_rgb(0x7A, 0x7A, 0x7A);
const ACCENT: Color32 = Color32::from_rgb(0x88, 0xFF, 0x76);
const CARD: Color32 = Color32::from_rgb(0x0F, 0x0F, 0x0F);
const CHIP: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x2A);
const GRID: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
const BAR_REST: Color32 = Color32::from_rgb(0x3A, 0x3A, 0x3A);
const TOOLTIP_BG: Color32 = Color32::from_rgb(0x2C, 0x2C, 0x2C);
const HABIT_TILE: Color32 = Color32::from_rgb(0x1A, 0x1A, 0x1A);
const RULE: Color32 = Color32::from_rgb(0x3A, 0x3A, 0x3A);
const FACT_SQUARE: Color32 = Color32::from_rgb(0xD9, 0xD9, 0xD9);
const PICK_ON: Color32 = Color32::from_rgb(0x4A, 0x4A, 0x4A);
const WHEEL_EDGE: Color32 = Color32::from_rgb(0x8A, 0x8A, 0x8A);
const DONE_PILL: Color32 = Color32::from_rgb(0x66, 0x66, 0x66);
const GREY_LABEL: Color32 = Color32::from_rgb(0x47, 0x47, 0x47);
const GREY_LABEL_LIT: Color32 = Color32::from_rgb(0x6E, 0x6E, 0x6E);

/// Categorical order for genres on the dark card (validated: CVD ΔE ≥ 8.4, normal ≥ 19.3 adjacent).
const GENRE_COLORS: [Color32; 5] = [
    Color32::from_rgb(0x39, 0x87, 0xE5),
    Color32::from_rgb(0xD9, 0x59, 0x26),
    Color32::from_rgb(0x19, 0x9E, 0x70),
    Color32::from_rgb(0xC9, 0x85, 0x00),
    Color32::from_rgb(0xD5, 0x51, 0x81),
];
const GENRE_OTHER: Color32 = Color32::from_rgb(0x5A, 0x5A, 0x5A);

/// Mochy's page padding, and the corner radius its cards clip to.
const PAD: f32 = 20.0;
const CARD_RADIUS: f32 = 22.0;

// ------------------------------------------------------------------ type

/// Mochy's `statsText`: bold Inter, sizes in points (its letter-spacing rule
/// has no egui counterpart; the sizes are what the page measures with).
fn bold(size: f32) -> egui::FontId {
    theme::bold(size)
}

fn medium(size: f32) -> egui::FontId {
    theme::semibold(size)
}

fn galley(ui: &Ui, s: &str, font: egui::FontId, color: Color32) -> std::sync::Arc<egui::Galley> {
    ui.ctx().fonts_mut(|f| f.layout_no_wrap(s.to_owned(), font, color))
}

/// Where a text of `size` sits when `anchor`'s point is at `at` — Align2's own
/// maths spelled out.
fn anchored(anchor: Align2, at: Pos2, size: Vec2) -> Pos2 {
    let (dx, dy) = match anchor {
        Align2::LEFT_TOP => (0.0, 0.0),
        Align2::LEFT_CENTER => (0.0, -0.5),
        Align2::LEFT_BOTTOM => (0.0, -1.0),
        Align2::CENTER_TOP => (-0.5, 0.0),
        Align2::CENTER_CENTER => (-0.5, -0.5),
        Align2::CENTER_BOTTOM => (-0.5, -1.0),
        Align2::RIGHT_TOP => (-1.0, 0.0),
        Align2::RIGHT_CENTER => (-1.0, -0.5),
        Align2::RIGHT_BOTTOM => (-1.0, -1.0),
    };
    pos2(at.x + size.x * dx, at.y + size.y * dy)
}

/// Draw `s` anchored at `at`, returning its rect.
fn text(ui: &Ui, at: Pos2, anchor: Align2, s: &str, font: egui::FontId, color: Color32) -> Rect {
    let g = galley(ui, s, font, color);
    let size = g.size();
    let pos = anchored(anchor, at, size);
    ui.painter().galley(pos, g, color);
    Rect::from_min_size(pos, size)
}

/// Draw wrapped `s` within `w`, returning its height.
fn wrapped(ui: &Ui, at: Pos2, s: &str, font: egui::FontId, color: Color32, w: f32) -> f32 {
    let g = ui.ctx().fonts_mut(|f| f.layout(s.to_owned(), font, color, w));
    let h = g.size().y;
    ui.painter().galley(at, g, color);
    h
}

/// One line that fits `w`, ending in an ellipsis (Compose's `TextOverflow.Ellipsis`).
fn elided(ui: &Ui, s: &str, font: egui::FontId, color: Color32, w: f32) -> String {
    if s.is_empty() || galley(ui, s, font.clone(), color).size().x <= w {
        return s.to_owned();
    }
    let mut out = String::new();
    for c in s.chars() {
        out.push(c);
        if galley(ui, &format!("{out}…"), font.clone(), color).size().x > w {
            out.pop();
            return format!("{out}…");
        }
    }
    out
}

fn alpha(c: Color32, t: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (c.a() as f32 * t.clamp(0.0, 1.0)) as u8)
}

/// Mochy's `Emphasized` cubic-bezier(0.2, 0, 0, 1), solved for x=t (Newton).
fn emphasized(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let (x0, y0, x1, y1) = (0.2f32, 0.0f32, 0.0f32, 1.0f32);
    let cx = 3.0 * x0;
    let bx = 3.0 * (x1 - x0) - cx;
    let ax = 1.0 - cx - bx;
    let cy = 3.0 * y0;
    let by = 3.0 * (y1 - y0) - cy;
    let ay = 1.0 - cy - by;
    let mut s = t;
    for _ in 0..12 {
        let x = ((ax * s + bx) * s + cx) * s;
        let d = (3.0 * ax * s + 2.0 * bx) * s + cx;
        if d.abs() < 1e-6 {
            break;
        }
        s = (s - (x - t) / d).clamp(0.0, 1.0);
    }
    ((ay * s + by) * s + cy) * s
}

/// An animation that plays from 0 whenever `key` last changed, on Emphasized,
/// over `secs` — Mochy's `rememberRoll`/`rememberGrowIn` pattern. egui's own
/// value animation starts at its target, so the start time is kept here.
fn replay(ui: &Ui, id: egui::Id, key: impl Hash, secs: f32) -> f32 {
    let kh = key_keyed(&key);
    let id = id.with(kh);
    let now = ui.input(|i| i.time);
    let started = match ui.ctx().data(|d| d.get_temp::<(u64, f64)>(id)) {
        Some((k, t)) if k == kh => t,
        _ => {
            ui.ctx().data_mut(|d| d.insert_temp(id, (kh, now)));
            now
        }
    };
    let t = ((now - started) as f32 / (secs * theme::speed())).clamp(0.0, 1.0);
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    t
}

/// A stable hash of the replay key, so a changed key restarts the animation.
fn key_keyed(key: &impl Hash) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    key.hash(&mut h);
    h.finish()
}

// ------------------------------------------------------------------ the page

/// Which card keys the expand/collapse-all chip covers, in page order.
const CARD_KEYS: [&str; 7] = ["total", "genre", "artist", "song", "new", "weekday", "hour"];

/// The page's own state, on `App`: what's picked, what's loaded, what's open.
#[derive(Default)]
pub struct Stats {
    /// The chosen period; `None` until the page first draws (then this month).
    pub range: Option<StatsRange>,
    /// The aggregated stats of the chosen period; `None` while (re)computing.
    pub stats: Option<ListeningStats>,
    /// `(period, history revision, local day)`: what `stats` was computed from —
    /// a moved pick, a grown history or a rolled-over day recomputes it.
    pub stats_key: Option<(StatsRange, u64, Civil)>,
    /// The first day anything was played, for the ruler's run of months.
    pub first_day: Option<Civil>,
    /// Which cards stand open (the rest of the page's keys are closed).
    pub expanded: HashMap<&'static str, bool>,
    /// The genre answers iTunes gave, by artist key — kept for the next visit,
    /// the way Mochy's `ArtistGenres` keeps its cache on disk.
    pub genres: HashMap<String, String>,
    /// `(period, artist names)`: the ask out for this period, so it's made
    /// once — the names, not just how many, so a top-twelve that swapped one
    /// artist for another asks again even when the count didn't move.
    pub genres_asked: Option<(StatsRange, Vec<String>)>,
    /// The ask out for this period came back (nothing more is coming this
    /// visit); false again the moment another ask goes out, so an in-flight
    /// answer never reads as a completed failure.
    pub genres_done: bool,
    /// The token of the genre ask out now, named so a late answer for a
    /// superseded one doesn't end the waiting for the ask out now. Retired
    /// (bumped) whenever a visit or a pick starts over, so the old one's late
    /// answer feeds the cache without completing the new one's wait.
    pub genres_token: u64,
    /// The ruler's drag: dragging, its fractional position along the items,
    /// where the drag started, and the settle glide after letting go.
    pub ruler_dragging: bool,
    pub ruler_pos: f32,
    pub ruler_committed: usize,
    pub ruler_settle: Option<(f32, f32, f64)>,
    /// Whether the picker sheet is open.
    pub picking: bool,
    /// The picker's own choice, while its sheet is open.
    pub picking_kind: Kind,
    pub picking_year: i32,
    pub picking_month: u32,
}

/// Today, as the page reads it: the local calendar day, whose month the page
/// opens on (UTC's would name yesterday's month near midnight).
fn today() -> Civil {
    listening_stats::civil_from_epoch_day(listening_stats::local_day(crate::unix_secs()))
}

/// The periods the ruler offers: every month of the chosen year, or a run of
/// years either side of the ones with listening in them (Mochy's own items).
fn ruler_items(range: StatsRange, first: Civil, today: Civil) -> Vec<StatsRange> {
    match range.kind {
        Kind::Month => (1..=12).map(|m| StatsRange::month_of(range.year, m)).collect(),
        Kind::Year => {
            let first = first.y.min(today.y) - 2;
            (first..=today.y + 1).map(StatsRange::year_of).collect()
        }
    }
}

/// The periods with anything played in them, as the ruler's lit ticks — seeded
/// stand-ins aside, which aren't listening that happened.
fn available(app: &App) -> std::collections::HashSet<StatsRange> {
    // A month is available when any event falls in it; whole years likewise.
    let mut months: std::collections::HashSet<(i32, u32)> = Default::default();
    let mut years: std::collections::HashSet<i32> = Default::default();
    for e in app.listening.events.iter().filter(|e| !e.seed) {
        let c = listening_stats::civil_from_epoch_day(listening_stats::local_day(e.at));
        months.insert((c.y, c.m));
        years.insert(c.y);
    }
    months
        .into_iter()
        .map(|(y, m)| StatsRange::month_of(y, m))
        .chain(years.into_iter().map(StatsRange::year_of))
        .collect()
}

/// The page itself, laid out as Mochy's is: the title with the year picker
/// link, the ruler, the expand-all chip, then the cards down the scroll.
pub fn page(app: &mut App, ui: &mut Ui) {
    let now = today();
    let range = *app.stats.range.get_or_insert_with(|| StatsRange::month_of(now.y, now.m));
    // The stats of the chosen period, recomputed when the pick moves, the history
    // grows, or the day rolls over — with the first play day from the same
    // history (a seed isn't a play, so the first day isn't the seeding's).
    let key = (range, app.listening.revision, now);
    if app.stats.stats_key.as_ref().map(|k| k.0) != Some(range) {
        // A new period starts its own ask: the last period's is retired with
        // the reset, so its late answer feeds the cache and nothing else.
        app.stats.genres_asked = None;
        app.stats.genres_done = false;
        app.stats.genres_token = app.stats.genres_token.wrapping_add(1);
    }
    if app.stats.stats_key != Some(key) {
        app.stats.first_day = Some(
            app.listening
                .events
                .iter()
                .find(|e| !e.seed)
                .map(|e| listening_stats::civil_from_epoch_day(listening_stats::local_day(e.at)))
                .unwrap_or(now),
        );
        app.stats.stats = Some(listening_stats::aggregate(&app.listening, range, now));
        app.stats.stats_key = Some(key);
    }
    ask_genres(app);

    ui.add_space(64.0);

    // The page's own left edge: the sidebar and the page's inset sit to the left
    // of it, so everything the page draws starts there, not at the screen's.
    let left = ui.cursor().left() + PAD;

    // Title: "Stats", the year's recap link after it.
    let title = galley(ui, "Stats", bold(44.0), INK);
    let title_at = pos2(left, ui.cursor().top());
    let title_size = title.size();
    ui.painter().galley(title_at, title, INK);
    let link_at = pos2(title_at.x + title_size.x + 8.0, title_at.y + title_size.y - 6.0 - 22.0);
    let link = text(ui, link_at, Align2::LEFT_TOP, &format!("{} Re'cap  >", range.year), bold(22.0), INK_MUTED);
    let link = ui
        .interact(link, egui::Id::new("stats-recap-link"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if link.clicked() {
        app.stats.picking = true;
        (app.stats.picking_kind, app.stats.picking_year, app.stats.picking_month) = (range.kind, range.year, range.month);
    }

    ui.add_space(18.0);
    ruler(app, ui, range, now);
    ui.add_space(4.0);

    // Expand all / collapse all.
    let all_open = CARD_KEYS.iter().all(|k| app.stats.expanded.get(k).copied().unwrap_or(false));
    let label = if all_open { "Collapse all" } else { "Expand all" };
    let g = galley(ui, label, bold(13.0), INK);
    let gs = g.size();
    let chip = Rect::from_min_size(pos2(left, ui.cursor().top() + 4.0), vec2(gs.x + 14.0 + 4.0 + 18.0 + 10.0, gs.y + 14.0));
    let resp = ui
        .interact(chip, egui::Id::new("stats-expand-all"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().rect_filled(chip, chip.height() / 2.0, CHIP);
    ui.painter().galley(pos2(chip.left() + 14.0, chip.center().y - gs.y / 2.0), g, INK);
    chevron(ui, pos2(chip.left() + 14.0 + gs.x + 4.0 + 9.0, chip.center().y), 18.0, all_open, egui::Id::new("stats-expand-all-chev"));
    if resp.clicked() {
        let open = !all_open;
        for k in CARD_KEYS {
            app.stats.expanded.insert(k, open);
        }
    }
    ui.add_space(chip.height() + 4.0 + 14.0 + 14.0);

    let Some(s) = app.stats.stats.clone() else { return };
    if s.is_empty() {
        card(ui, None, &mut app.stats.expanded, None, |ui: &mut Ui| {
            let what = match range.kind {
                Kind::Month => format!("{} {}", listening_stats::month_full(range.month), range.year),
                Kind::Year => range.year.to_string(),
            };
            // Both lines advance the cursor (the card's probe measures what
            // was laid out, not what was painted), so the card grows to hold
            // them and the second sits under the first instead of on it.
            line(ui, &format!("Nothing played in {what} yet."), bold(17.0), INK);
            ui.add_space(4.0);
            line(ui, "Play a few songs and this fills itself in.", medium(13.0), INK_MUTED);
        });
        ui.add_space(10.0);
        privacy_note(ui);
        picker_sheet(app, ui, now);
        return;
    }

    total_card(app, ui, &s);
    genre_card(app, ui, &s);
    if let Some(top) = s.top_artists.first().cloned() {
        artist_card(app, ui, &s, &top);
    }
    if let Some(top) = s.top_songs.first().cloned() {
        song_card(app, ui, &s, &top);
    }
    if let Some(repeat) = s.repeat.clone() {
        repeat_card(app, ui, &repeat);
    }
    // When everything is new (the very first month) there's nothing to tell apart.
    if s.new_song_count >= 1 && s.new_song_count < s.song_count {
        new_finds_card(app, ui, &s);
    }
    text(ui, pos2(ui.cursor().left() + PAD, ui.cursor().top() + 18.0), Align2::LEFT_TOP, "Let's see how often you like to listen to music", bold(16.0), INK);
    ui.add_space(18.0 + 12.0 + 6.0);
    weekday_card(app, ui, &s);
    hour_card(app, ui, &s);
    if let Some(habits) = s.habits.clone() {
        habits_card(app, ui, &s, &habits);
    }
    ui.add_space(10.0);
    privacy_note(ui);
    picker_sheet(app, ui, now);
}

/// The note under the cards, in Mochy's words.
fn privacy_note(ui: &mut Ui) {
    let font = medium(11.0);
    let w = (ui.available_width() - PAD - 4.0 - PAD).max(100.0);
    let h = wrapped(
        ui,
        pos2(ui.cursor().left() + PAD + 4.0, ui.cursor().top() + 10.0),
        "Everything here is collected by your usage on this app and WILL NEVER BE SENT to some random server! (Genres are looked up by artist name only.)",
        font,
        INK_MUTED,
        w,
    );
    ui.add_space(10.0 + h + 10.0);
}

// ------------------------------------------------------------------ ask genres

/// Ask iTunes for the top artists' genres once per period, off the UI thread,
/// the same lookup Home's genre rows make (`Req::GenreLookup`).
fn ask_genres(app: &mut App) {
    let Some(stats) = app.stats.stats.clone() else { return };
    // The period's own artists, at most twelve a visit (iTunes allows about
    // twenty searches a minute; the rest wait for the next). Named by their
    // cache keys, so the ask and the cache agree on who's who.
    let asking: Vec<String> = stats.top_artists.iter().map(|a| a.name.trim().to_lowercase()).take(12).collect();
    // The set, not the count: a top-twelve that replaced one artist asks
    // again even with twelve before and twelve after.
    let mut key = asking.clone();
    key.sort();
    let token = (stats.range, key);
    if asking.is_empty() || app.stats.genres_asked.as_ref() == Some(&token) {
        return;
    }
    app.stats.genres_asked = Some(token);
    if asked_all_known(app, &stats) {
        app.stats.genres_done = true;
    }
    let asked: Vec<String> = asking
        .into_iter()
        .filter(|n| !app.stats.genres.contains_key(n.as_str()))
        .collect();
    if !asked.is_empty() {
        // The ask is out: the wait is on again, so the last ask's answer (or
        // its failure) doesn't read as this one's while it's still in flight.
        app.stats.genres_done = false;
        // The token names this ask, so an earlier one's late answer feeds the
        // cache without ending this one's waiting.
        app.stats.genres_token = app.stats.genres_token.wrapping_add(1);
        app.backend.request(crate::backend::Req::GenreLookup { token: app.stats.genres_token, artists: asked });
    }
}

/// Whether every one of the period's artists already has a genre answer.
fn asked_all_known(app: &App, stats: &ListeningStats) -> bool {
    stats.top_artists.iter().take(12).all(|a| app.stats.genres.contains_key(&a.name.trim().to_lowercase()))
}

// ------------------------------------------------------------------ cards

/// A card: Mochy's `StatsCardBox` — the rounded black box, a chevron at the
/// bottom-right of its content, and a detail that unfolds below when the card
/// opens, easing on Mochy's `Emphasized` (420 ms in, 320 out, like its
/// `AnimatedVisibility`). `key` names the fold when there's a detail; the fold
/// state lives in the page's `expanded` map, as Mochy's does.
fn card(
    ui: &mut Ui,
    key: Option<&'static str>,
    expanded: &mut HashMap<&'static str, bool>,
    detail: Option<Box<dyn Fn(&mut Ui) + 'static>>,
    body: impl Fn(&mut Ui),
) {
    let fold_key = key.filter(|_| detail.is_some());
    let open = fold_key.is_some_and(|k| expanded.get(k).copied().unwrap_or(false));
    let id = fold_key.map(|k| egui::Id::new("stats-fold").with(k));

    ui.add_space(7.0);
    // The card starts at the page's left edge (the sidebar and the page's inset
    // sit to the left of that), not at the screen's.
    let x0 = ui.cursor().left() + PAD;
    let left = x0 + 20.0;
    let right_pad = 16.0;
    let width = (ui.available_width() - PAD - right_pad).max(10.0);

    // Measure the body and the detail by laying each out in an invisible
    // probe child — invisible, so the probe neither paints nor answers input —
    // and take the height from what the probe laid out (`min_rect`), the
    // cursor's advancing edge being no measure of it.
    let body_top = ui.cursor().top() + 18.0;
    let body_h = {
        let probe = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(left, body_top), pos2(left + width - 30.0, body_top + 6000.0))).invisible());
        let mut p = probe;
        body(&mut p);
        (p.min_rect().bottom() - body_top).max(0.0)
    };
    let detail_h = if let (Some(_), Some(detail)) = (id, detail.as_ref()) {
        let dtop = body_top + body_h + 18.0;
        let probe = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(left, dtop), pos2(left + width, dtop + 6000.0))).invisible());
        let mut p = probe;
        detail(&mut p);
        (p.min_rect().bottom() - dtop).max(0.0) + 18.0
    } else {
        0.0
    };

    // The fold's progress 0..1, eased on Emphasized both ways.
    let (fold, fold_raw) = match id {
        Some(id) => {
            let raw = theme::anim_bool_linear(ui.ctx(), id, open, if open { 0.42 } else { 0.32 });
            (emphasized(raw), raw)
        }
        _ => (0.0, 0.0),
    };
    if fold_raw > 0.0 && fold_raw < 1.0 {
        ui.ctx().request_repaint();
    }
    let shown = detail_h * fold;

    // The box itself; clicking the content toggles the fold.
    let rect = Rect::from_min_size(pos2(x0, ui.cursor().top()), vec2(ui.available_width() - PAD, 18.0 + body_h + 14.0 + shown));
    if let Some(key) = fold_key {
        let hit = Rect::from_min_max(rect.left_top(), pos2(rect.right(), rect.top() + 18.0 + body_h + 14.0));
        let resp = ui
            .interact(hit, egui::Id::new("stats-fold-click").with(key), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            let was = expanded.get(key).copied().unwrap_or(false);
            expanded.insert(key, !was);
        }
    }
    ui.painter().rect_filled(rect, CARD_RADIUS, CARD);

    // The body, drawn for real inside the box.
    {
        let pane = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(left, body_top), pos2(rect.right() - right_pad, rect.bottom()))));
        let mut p = pane;
        body(&mut p);
    }
    // The detail, clipped to what the fold has opened of it. The child lays
    // out in the detail's own rectangle, so its rows sit where the card put
    // them however much of it is on screen — the first row scrolls out while
    // the lower ones keep moving — and the intersection with the screen only
    // sets the painter's clip and decides whether anything shows: `max_rect`
    // bounds the layout, the painter's clip what's drawn.
    if detail.is_some() && fold > 0.001 {
        let dtop = body_top + body_h + 18.0;
        let full = Rect::from_min_max(pos2(left, dtop), pos2(rect.right() - 4.0, rect.bottom() - 14.0 * (1.0 - fold)));
        let clip = ui.clip_rect().intersect(full);
        if clip.is_positive() {
            let pane = ui.new_child(egui::UiBuilder::new().max_rect(full));
            let mut p = pane;
            p.set_clip_rect(p.painter().clip_rect().intersect(clip));
            if let Some(detail) = detail {
                detail(&mut p);
            }
        }
    }
    // The chevron, at the content's bottom-right corner (26 pt on the chip grey).
    if let Some(id) = id {
        let at = Rect::from_center_size(pos2(rect.right() - right_pad - 13.0, rect.top() + 18.0 + body_h - 13.0), vec2(26.0, 26.0));
        ui.painter().rect_filled(at, 7.0, CHIP);
        chevron(ui, at.center(), 18.0, open, id);
    }
    ui.advance_cursor_after_rect(rect);
    ui.add_space(7.0);
}

/// Mochy's `Chevron`: an expand_more glyph that rotates 180° on Emphasized.
fn chevron(ui: &Ui, center: Pos2, size: f32, open: bool, id: egui::Id) {
    let turn = theme::anim_bool(ui.ctx(), id.with("turn"), open, 0.32);
    let a = std::f32::consts::PI * turn;
    let r = size / 2.0;
    // Material's expand_more: a thick round-capped V.
    let stroke = Stroke::new(2.4, INK);
    let l = Pos2 { x: -r * 0.62, y: r * 0.22 };
    let m = Pos2 { x: 0.0, y: -r * 0.38 };
    let rr = Pos2 { x: r * 0.62, y: r * 0.22 };
    let rot = |p: Pos2| pos2(p.x * a.cos() - p.y * a.sin(), p.x * a.sin() + p.y * a.cos());
    let (a0, a1, a2) = (rot(l), rot(m), rot(rr));
    ui.painter().line_segment([pos2(center.x + a0.x, center.y + a0.y), pos2(center.x + a1.x, center.y + a1.y)], stroke);
    ui.painter().line_segment([pos2(center.x + a1.x, center.y + a1.y), pos2(center.x + a2.x, center.y + a2.y)], stroke);
}

// ------------------------------------------------------------------ odometer

/// The headline figure as Mochy's `OdometerText` rolls it: each digit rises in
/// on Emphasized, staggered left to right, each rolling a few graceful steps
/// (more on the lower places), the current digit sinking out as the next rises
/// in. Returns the figure's rect, like any laid-out text.
fn odometer(ui: &Ui, at: Pos2, s: &str, size: f32, color: Color32, id: egui::Id) -> Rect {
    let font = bold(size);
    let roll = replay(ui, id.with("roll"), s, 1.4);
    let full = galley(ui, s, font.clone(), color);
    let line_h = full.size().y;
    let mut lefts = Vec::new();
    let mut x = 0.0;
    for g in &full.rows[0].row.glyphs {
        lefts.push(x);
        x += g.advance_width;
    }
    let travel = line_h * 0.56;
    let count = s.chars().count().max(1);
    let chars: Vec<char> = s.chars().collect();
    for (i, ch) in chars.iter().enumerate() {
        let left = *lefts.get(i).unwrap_or(&0.0);
        // Mochy's stagger: each digit starts its share in and runs 0.74 of the roll.
        let start = if count > 1 { i as f32 * (1.0 - 0.74) / (count as f32 - 1.0) } else { 0.0 };
        let local = ((roll - start) / 0.74).clamp(0.0, 1.0);
        if local <= 0.0 {
            continue;
        }
        let p = emphasized(local);
        let mut fade = (local * 3.2).clamp(0.0, 1.0);
        fade = fade * fade * (3.0 - 2.0 * fade);
        let char_at = pos2(at.x + left, at.y);
        if ch.is_ascii_digit() && local < 1.0 {
            let digit = ch.to_digit(10).unwrap() as i32;
            let steps = if i == 0 { digit.max(1).clamp(1, 3) } else { (2 + i as i32).min(5) };
            let value = steps as f32 * p;
            let b = value.floor().min(steps as f32);
            let frac = if b >= steps as f32 { 0.0 } else { value - b };
            let cur = ((digit - steps + b as i32).rem_euclid(10)) as u32;
            let next = ((digit - steps + b as i32 + 1).rem_euclid(10)) as u32;
            let out_a = (1.0 - frac) * (1.0 - frac * 0.25) * fade;
            if out_a > 0.004 {
                let g = galley(ui, &cur.to_string(), font.clone(), alpha(color, out_a));
                ui.painter().galley(pos2(char_at.x, char_at.y - frac * travel), g, alpha(color, out_a));
            }
            let in_a = frac * (0.75 + 0.25 * frac) * fade;
            if in_a > 0.004 && frac > 0.001 {
                let g = galley(ui, &next.to_string(), font.clone(), alpha(color, in_a));
                ui.painter().galley(pos2(char_at.x, char_at.y + (1.0 - frac) * travel), g, alpha(color, in_a));
            }
        } else {
            // Non-digits (and the settled end) rise in like the recap's other glyphs.
            let g = galley(ui, &ch.to_string(), font.clone(), alpha(color, fade));
            ui.painter().galley(pos2(char_at.x, char_at.y + (1.0 - p) * line_h * 0.24), g, alpha(color, fade));
        }
    }
    Rect::from_min_size(at, full.size())
}

// ------------------------------------------------------------------ charts

/// A rounded bar, square where it sits on the baseline (Mochy's weekday bars).
fn bar(ui: &Ui, x: f32, bottom: f32, w: f32, h: f32, color: Color32) {
    if h <= 0.5 {
        return;
    }
    let r = 4.0_f32.min(w / 2.0).min(h);
    let top = Rect::from_min_max(pos2(x, bottom - h), pos2(x + w, bottom - h + 2.0 * r));
    ui.painter().rect_filled(top, r, color);
    let base = Rect::from_min_max(pos2(x, bottom - r), pos2(x + w, bottom));
    ui.painter().rect_filled(base, 0.0, color);
    let mid = Rect::from_min_max(pos2(x, bottom - h + r), pos2(x + w, bottom - r));
    ui.painter().rect_filled(mid, 0.0, color);
}

/// The tooltip above a chart point: a dark pill, the text centred in it, kept
/// within `chart`'s own edges.
fn tooltip(ui: &Ui, s: &str, anchor: Pos2, chart: Rect) {
    let g = galley(ui, s, medium(12.0), INK);
    let pad_h = 8.0;
    let pad_v = 4.0;
    let tw = g.size().x + pad_h * 2.0;
    let th = g.size().y + pad_v * 2.0;
    let x = (anchor.x - tw / 2.0).clamp(chart.left(), (chart.right() - tw).max(chart.left()));
    let y = (anchor.y - th - 8.0).max(0.0);
    let r = Rect::from_min_size(pos2(x, y), vec2(tw, th));
    ui.painter().rect_filled(r, th / 2.0, TOOLTIP_BG);
    ui.painter().galley(pos2(x + pad_h, y + pad_v), g, INK);
}

/// Axis text under a chart, dim; `center` centres it on `at` (clamped within
/// `chart`'s own edges).
fn axis_text(ui: &Ui, s: &str, at: Pos2, chart: Rect, center: bool, color: Color32) {
    let g = galley(ui, s, medium(11.0), color);
    let x = if center {
        (at.x - g.size().x / 2.0).clamp(chart.left(), (chart.right() - g.size().x).max(chart.left()))
    } else {
        at.x
    };
    ui.painter().galley(pos2(x, at.y), g, color);
}

/// Listening over time as a line with a soft area under it (Mochy's
/// `ListeningLine`): gentle cubics through the points, growing in once, the
/// peak dotted with the accent, press-and-drag to read any point.
fn listening_line(ui: &mut Ui, values: &[u64], labels: &[String], names: &[String], id: egui::Id) {
    if values.is_empty() {
        return;
    }
    let w = (ui.available_width() - 16.0).max(10.0);
    let h = 150.0;
    let rect = Rect::from_min_size(pos2(ui.cursor().left(), ui.cursor().top()), vec2(w, h));
    let resp = ui.interact(rect, id.with("scrub"), Sense::click_and_drag());
    let grow = replay(ui, id.with("grow"), values.len(), 0.9);
    ui.painter().rect_filled(rect, 0.0, Color32::TRANSPARENT);

    let top = rect.top() + 22.0;
    let bottom = rect.bottom() - 18.0;
    let max_v = values.iter().copied().max().unwrap_or(0).max(60_000) as f32;
    let step = if values.len() > 1 { w / (values.len() - 1) as f32 } else { w };
    let pt = |i: usize| pos2(rect.left() + i as f32 * step, bottom - (values[i] as f32 / max_v) * (bottom - top));

    // Recessive grid: baseline and half.
    ui.painter().line_segment([pos2(rect.left(), bottom), pos2(rect.right(), bottom)], Stroke::new(1.0, GRID));
    ui.painter().add(egui::Shape::Path(egui::epaint::PathShape::line(
        vec![pos2(rect.left(), (top + bottom) / 2.0), pos2(rect.right(), (top + bottom) / 2.0)],
        egui::epaint::PathStroke::new(1.0, GRID),
    )));
    axis_text(ui, &listening_stats::short_duration(max_v as u64), pos2(rect.left(), top - 16.0), rect, false, INK_MUTED);

    // The line: a gentle cubic per pair of points, horizontal at each of them,
    // sampled — `PathShape` joins its points with straight runs, so the cubics
    // are flattened by hand, and the fill's top edge follows the same samples
    // or it would show a straighter curve than the stroke.
    let bez = |t: f32, p0: Pos2, p1: Pos2, p2: Pos2, p3: Pos2| -> Pos2 {
        let u = 1.0 - t;
        pos2(
            u * u * u * p0.x + 3.0 * u * u * t * p1.x + 3.0 * u * t * t * p2.x + t * t * t * p3.x,
            u * u * u * p0.y + 3.0 * u * u * t * p1.y + 3.0 * u * t * t * p2.y + t * t * t * p3.y,
        )
    };
    let mut curve: Vec<Pos2> = Vec::with_capacity(values.len() * 9);
    for i in 0..values.len() {
        let p = pt(i);
        if i == 0 {
            curve.push(p);
        } else {
            let prev = pt(i - 1);
            let mid = (prev.x + p.x) / 2.0;
            let (c1, c2) = (pos2(mid, prev.y), pos2(mid, p.y));
            for k in 1..=8 {
                curve.push(bez(k as f32 / 8.0, prev, c1, c2, p));
            }
        }
    }

    let shown = (w * grow).max(0.0);
    let clip = Rect::from_min_max(rect.left_top(), pos2(rect.left() + shown, rect.bottom()));
    let painter = ui.painter().with_clip_rect(clip);
    // The soft area under the line: the accent fading to nothing toward the
    // baseline, as a gradient mesh under the curve (Mochy's vertical brush).
    let alpha_at = |y: f32| 0.22 * (1.0 - ((y - top) / (bottom - top)).clamp(0.0, 1.0));
    let mut mesh = egui::epaint::Mesh::default();
    let vert = |p: Pos2, c: Color32| egui::epaint::Vertex { pos: p, uv: egui::epaint::WHITE_UV, color: c };
    let base = mesh.vertices.len() as u32;
    for p in &curve {
        mesh.vertices.push(vert(*p, alpha(ACCENT, alpha_at(p.y))));
    }
    for p in &curve {
        mesh.vertices.push(vert(pos2(p.x, bottom), Color32::TRANSPARENT));
    }
    for i in 0..curve.len().saturating_sub(1) {
        let (c0, c1) = (base + i as u32, base + (i + 1) as u32);
        let (b0, b1) = (base + curve.len() as u32 + i as u32, base + curve.len() as u32 + (i + 1) as u32);
        mesh.indices.extend_from_slice(&[c0, c1, b1, c0, b1, b0]);
    }
    if mesh.vertices.len() >= 3 {
        painter.add(egui::Shape::Mesh(std::sync::Arc::new(mesh)));
    }
    painter.add(egui::Shape::Path(egui::epaint::PathShape::line(curve, egui::epaint::PathStroke::new(2.0, ACCENT))));

    // The axis labels under the line.
    for (i, l) in labels.iter().enumerate() {
        if !l.is_empty() {
            axis_text(ui, l, pos2(rect.left() + i as f32 * step, bottom + 4.0), rect, true, INK_MUTED);
        }
    }

    // The point read out: the touched one while scrubbing, else the peak.
    let peak = values.iter().copied().enumerate().max_by_key(|(_, v)| *v).map(|(i, _)| i).unwrap_or(0);
    let touched = resp
        .hovered()
        .then(|| (((ui.input(|i| i.pointer.hover_pos().map(|p| p.x).unwrap_or(rect.left()) - rect.left()) / step.max(1.0)).round() as usize).min(values.len() - 1)));
    let shown_i = touched.unwrap_or(peak);
    if grow > 0.98 {
        let p = pt(shown_i);
        if touched.is_some() {
            ui.painter().line_segment([pos2(p.x, top), pos2(p.x, bottom)], Stroke::new(1.0, INK_MUTED));
        }
        ui.painter().circle_filled(p, 6.0, CARD);
        ui.painter().circle_filled(p, 4.0, ACCENT);
        tooltip(ui, &format!("{} · {}", names[shown_i], listening_stats::short_duration(values[shown_i])), p, rect);
    }
    ui.advance_cursor_after_rect(rect);
}

/// Seven bars, Monday first; the busiest day in the accent, the rest neutral.
fn weekday_bars(ui: &mut Ui, values: &[u64; 7], labels: &[&str], id: egui::Id) {
    let w = (ui.available_width() - 16.0).max(10.0);
    let h = 150.0;
    let rect = Rect::from_min_size(pos2(ui.cursor().left(), ui.cursor().top()), vec2(w, h));
    let grow = replay(ui, id.with("grow"), values.to_vec(), 0.9);
    let top = rect.top() + 24.0;
    let bottom = rect.bottom() - 18.0;
    let max_v = values.iter().copied().max().unwrap_or(0).max(60_000) as f32;
    let slot = w / 7.0;
    let bar_w = (slot * 0.46).min(22.0);
    ui.painter().line_segment([pos2(rect.left(), bottom), pos2(rect.right(), bottom)], Stroke::new(1.0, GRID));
    let peak = values.iter().copied().enumerate().max_by_key(|(_, v)| *v).map(|(i, _)| i).unwrap_or(0);
    for (i, v) in values.iter().enumerate() {
        let bh = (*v as f32 / max_v) * (bottom - top) * grow;
        let x = rect.left() + slot * i as f32 + (slot - bar_w) / 2.0;
        bar(ui, x, bottom, bar_w, bh, if i == peak { ACCENT } else { BAR_REST });
        axis_text(ui, labels[i], pos2(rect.left() + slot * i as f32 + slot / 2.0, bottom + 4.0), rect, true, INK_MUTED);
    }
    // The peak's read-out, above its bar.
    if grow > 0.98 {
        let bh = (values[peak] as f32 / max_v) * (bottom - top);
        tooltip(ui, &listening_stats::short_duration(values[peak]), pos2(rect.left() + slot * peak as f32 + slot / 2.0, bottom - bh), rect);
    }
    ui.advance_cursor_after_rect(rect);
}

/// The genre ring: top five in categorical order, the rest folded into Other,
/// 2 pt gaps between, growing in once (Mochy's `GenreDonut`).
fn genre_donut(ui: &Ui, shares: &[GenreShare], id: egui::Id, center: Pos2, diameter: f32) {
    let grow = replay(ui, id.with("grow"), shares.len(), 0.9);
    let stroke = 13.0f32;
    let gap = 2.0f32;
    let radius = diameter / 2.0 - stroke / 2.0;
    let gap_deg = gap / radius * 180.0 / std::f32::consts::PI;
    let mut start = -90.0f32;
    let total = 360.0 * grow;
    for (i, share) in shares.iter().take(GENRE_COLORS.len()).enumerate() {
        let sweep = share.fraction * total;
        let color = GENRE_COLORS[i];
        if sweep > gap_deg {
            arc_stroke(ui, center, radius, stroke, start + gap_deg / 2.0, sweep - gap_deg, color);
        }
        start += sweep;
    }
    let rest: f32 = shares.iter().skip(GENRE_COLORS.len()).map(|s| s.fraction).sum();
    if rest > 0.001 {
        let sweep = rest * total;
        if sweep > gap_deg {
            arc_stroke(ui, center, radius, stroke, start + gap_deg / 2.0, sweep - gap_deg, GENRE_OTHER);
        }
    }
}

/// A ring segment as a tessellated polyline (egui has no arc shape).
fn arc_stroke(ui: &Ui, center: Pos2, radius: f32, width: f32, start_deg: f32, sweep_deg: f32, color: Color32) {
    let steps = ((sweep_deg / 4.0).ceil() as usize).clamp(4, 128);
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let a = (start_deg + sweep_deg * i as f32 / steps as f32).to_radians();
            pos2(center.x + radius * a.cos(), center.y + radius * a.sin())
        })
        .collect();
    ui.painter()
        .add(egui::Shape::Path(egui::epaint::PathShape::line(pts, egui::epaint::PathStroke::new(width, color))));
}

/// Mochy's `RankList`: ranked rows — number, picture (round for artists,
/// square for songs), name, detail, and a share bar against the #1.
fn rank_list(ui: &mut Ui, rows: &[RankRow], circle: bool) {
    let best = rows.iter().map(|r| r.value).max().unwrap_or(1).max(1);
    for (i, row) in rows.iter().enumerate() {
        let top = ui.cursor().top();
        let num = format!("{:02}", i + 1);
        let g_num = galley(ui, &num, egui::FontId::monospace(13.0), INK_MUTED);
        let text_x = ui.cursor().left() + 28.0 + 12.0 + 40.0 + 12.0;
        let text_w = (ui.available_width() - 28.0 - 12.0 - 40.0 - 12.0 - 16.0).max(10.0);
        let name = elided(ui, &row.title, bold(15.0), INK, text_w);
        let detail = elided(ui, &row.detail, medium(12.0), INK_MUTED, text_w);
        let g_name = galley(ui, &name, bold(15.0), INK);
        let g_detail = galley(ui, &detail, medium(12.0), INK_MUTED);
        let (name_h, detail_h) = (g_name.size().y, g_detail.size().y);
        let line_h = name_h + detail_h + 6.0 + 3.0 + 4.0;
        let row_h = line_h.max(40.0);
        let cy = top + row_h / 2.0;
        ui.painter().galley(pos2(ui.cursor().left(), cy - g_num.size().y / 2.0), g_num, INK_MUTED);
        // The picture: a cover, or the genre's swatch when there's no image.
        let img = Rect::from_center_size(pos2(ui.cursor().left() + 28.0 + 12.0 + 20.0, cy), vec2(40.0, 40.0));
        match &row.image {
            Some(thumbs) => paint_cover(ui, img, thumbs, if circle { 20.0 } else { 8.0 }, 1.0),
            None => {
                let swatch = row.swatch.unwrap_or(GENRE_OTHER);
                if circle {
                    ui.painter().circle_filled(img.center(), 6.0, swatch);
                } else {
                    ui.painter().rect_filled(Rect::from_center_size(img.center(), vec2(12.0, 12.0)), 6.0, swatch);
                }
            }
        }
        ui.painter().galley(pos2(text_x, top), g_name, INK);
        ui.painter().galley(pos2(text_x, top + name_h), g_detail, INK_MUTED);
        // The share bar, against the #1.
        let bar_top = top + name_h + detail_h + 6.0;
        let track = Rect::from_min_size(pos2(text_x, bar_top), vec2(text_w, 3.0));
        ui.painter().rect_filled(track, 1.5, GRID);
        let share = (row.value as f32 / best as f32).clamp(0.02, 1.0);
        let fill = Rect::from_min_size(track.min, vec2(track.width() * share, 3.0));
        ui.painter().rect_filled(fill, 1.5, if i == 0 { ACCENT } else { alpha(INK_SECONDARY, 0.55) });
        ui.add_space(row_h + 12.0);
    }
}

/// One row of the rank list.
struct RankRow {
    title: String,
    detail: String,
    value: u64,
    image: Option<Vec<crate::model::Thumb>>,
    swatch: Option<Color32>,
}

// ------------------------------------------------------------------ ruler

/// The period ruler, Mochy's `StatsRuler`: every month of the year (or a run
/// of years) as a tick a day, each period's name over its first tick, the
/// chosen one at the left with its name large; dragging lifts the highlight to
/// the middle and slides the ruler under it, letting go settles whatever is
/// under it back at the left — and a period with nothing to show is grey, with
/// landing on one springing back to where the drag started.
fn ruler(app: &mut App, ui: &mut Ui, selected: StatsRange, today: Civil) {
    const ITEM_W: f32 = 160.0;
    const H: f32 = 88.0;
    // The chosen period's first tick, at rest: far enough in that its large
    // name fits centred over it.
    const REST_ANCHOR: f32 = 88.0;
    const LABEL_BOTTOM: f32 = 40.0;
    const TICKS_CENTRE: f32 = 66.0;
    const MAJOR: f32 = 34.0;
    const MINOR: f32 = 22.0;
    const HIGHLIGHT: f32 = 44.0;
    const EDGE_FADE: f32 = 40.0;
    /// The other names are the same text at this share of the size.
    const SMALL: f32 = 0.48;

    let items = ruler_items(selected, app.stats.first_day.unwrap_or(today), today);
    let avail = available(app);
    let w = ui.available_width();
    let rect = Rect::from_min_size(pos2(ui.cursor().left() + PAD, ui.cursor().top()), vec2(w - PAD, H));
    let id = egui::Id::new("stats-ruler");
    let resp = ui
        .interact(rect, id, Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::Grab);

    let committed = items.iter().position(|i| *i == selected).unwrap_or(0) as f32;
    let now = ui.input(|i| i.time);
    if resp.drag_started() {
        app.stats.ruler_dragging = true;
        app.stats.ruler_committed = committed as usize;
        app.stats.ruler_settle = None;
    }
    if resp.dragged() {
        app.stats.ruler_dragging = true;
        app.stats.ruler_settle = None;
        app.stats.ruler_pos = (app.stats.ruler_pos - resp.drag_delta().x / ITEM_W).clamp(-0.45, items.len() as f32 - 1.0 + 0.45);
    } else if app.stats.ruler_dragging && !ui.input(|i| i.pointer.primary_down()) {
        // Letting go: whatever is under the highlight lands — unless there's
        // nothing there, in which case it goes back to where it started.
        app.stats.ruler_dragging = false;
        let projected = app.stats.ruler_pos.round() as usize;
        let target = if items.get(projected).is_some_and(|i| avail.contains(i)) { projected } else { app.stats.ruler_committed.min(items.len() - 1) };
        if let Some(pick) = items.get(target)
            && *pick != selected
        {
            app.stats.range = Some(*pick);
            app.stats.genres_asked = None;
            app.stats.genres_done = false;
        }
        app.stats.ruler_settle = Some((app.stats.ruler_pos, target as f32, now));
    } else if let Some((from, to, t0)) = app.stats.ruler_settle {
        // Mochy settles on a spring (0.82 damping, 260 stiffness); egui has no
        // spring, so the glide eases the remaining way on Emphasized.
        let t = ((now - t0) as f32 / (0.5 * theme::speed())).clamp(0.0, 1.0);
        app.stats.ruler_pos = from + (to - from) * emphasized(t);
        if t >= 1.0 {
            app.stats.ruler_settle = None;
        }
    } else if !app.stats.ruler_dragging && (app.stats.ruler_pos - committed).abs() > 0.5 {
        // Something else (the picker) moved the selection: glide there too.
        app.stats.ruler_settle = Some((app.stats.ruler_pos, committed, now));
    } else if !app.stats.ruler_dragging {
        app.stats.ruler_pos = committed;
    }
    if app.stats.ruler_settle.is_some() {
        ui.ctx().request_repaint();
    }

    // The lift: 1 while dragging (340 ms in), back to rest after (460 ms).
    let lift = theme::anim_bool(ui.ctx(), id.with("lift"), app.stats.ruler_dragging, if app.stats.ruler_dragging { 0.34 } else { 0.46 });
    let p = app.stats.ruler_pos;
    let anchor = REST_ANCHOR + (w / 2.0 - REST_ANCHOR) * lift;
    let fade = EDGE_FADE;
    let cy = rect.top() + TICKS_CENTRE;
    let label_bottom = rect.top() + LABEL_BOTTOM;
    let smooth = |x: f32| {
        let t = x.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let edge = |x: f32| smooth(x / fade) * smooth((rect.right() - x) / fade);

    // A tick a day (a month's 12, for years); the first one taller, the period's own mark.
    for (i, period) in items.iter().enumerate() {
        let x0 = rect.left() + anchor + (i as f32 - p) * ITEM_W;
        if x0 > rect.right() + ITEM_W || x0 + ITEM_W < rect.left() - ITEM_W {
            continue;
        }
        let open = avail.contains(period);
        let ticks = match period.kind {
            Kind::Month => listening_stats::days_in_month(period.year, period.month),
            Kind::Year => 12,
        };
        let step = ITEM_W / ticks as f32;
        for k in 0..ticks {
            let x = x0 + k as f32 * step;
            if x < rect.left() - 2.0 || x > rect.right() + 2.0 {
                continue;
            }
            let major = k == 0;
            let h = if major { MAJOR } else { MINOR };
            let a = if open {
                if major { 0.9 } else { 0.58 }
            } else if major {
                0.3
            } else {
                0.18
            };
            let a = a * edge(x);
            if a <= 0.01 {
                continue;
            }
            ui.painter()
                .line_segment([pos2(x, cy - h / 2.0), pos2(x, cy + h / 2.0)], Stroke::new(if major { 2.0 } else { 1.3 }, alpha(INK, a)));
        }

        // Its name, centred over its first tick; the chosen one grows and, at
        // rest, lines up with the page title (laid out at the scaled size: Inter
        // scales cleanly, so the glyphs match Mochy's scaled cache).
        let near = (1.0 - (i as f32 - p).abs()).clamp(0.0, 1.0);
        let name = period.label();
        let k = SMALL + (1.0 - SMALL) * near;
        let color = if open { theme::lerp_color(INK_MUTED, INK, near) } else { theme::lerp_color(GREY_LABEL, GREY_LABEL_LIT, near) };
        let a = edge(x0).max(near);
        if a > 0.01 {
            let g = galley(ui, &name, bold(30.0 * k), alpha(color, a));
            let gw = g.size().x;
            let gh = g.size().y;
            // the ruler's own left edge is the title's, so the name lines up
            // with it once the anchor is taken back out
            let aligned = x0 - REST_ANCHOR;
            let left = (x0 - gw / 2.0 + (aligned - (x0 - gw / 2.0)) * near * (1.0 - lift)).max(rect.left() + 6.0);
            ui.painter().galley(pos2(left, label_bottom - gh), g, alpha(color, a));
        }
    }

    // The highlight itself: grey when there's nothing under it.
    let under = p.round().clamp(0.0, items.len() as f32 - 1.0) as usize;
    let lit = items.get(under).is_some_and(|i| avail.contains(i));
    ui.painter().line_segment(
        [pos2(rect.left() + anchor, cy - HIGHLIGHT / 2.0), pos2(rect.left() + anchor, cy + HIGHLIGHT / 2.0)],
        Stroke::new(3.0, if lit { INK } else { GREY_LABEL_LIT }),
    );
    ui.advance_cursor_after_rect(rect);
}

// ------------------------------------------------------------------ card bodies

/// Draw `s` at the cursor and advance past it (the card bodies' stacked lines).
fn line(ui: &mut Ui, s: &str, font: egui::FontId, color: Color32) -> f32 {
    let at = ui.cursor().left_top();
    let r = text(ui, at, Align2::LEFT_TOP, s, font, color);
    ui.add_space(r.height());
    r.height()
}

/// "This month, you've been listening for" + the big H:MM odometer + the
/// comparison + the facts; the detail is the line over the period's days.
fn total_card(app: &mut App, ui: &mut Ui, s: &ListeningStats) {
    let detail_s = s.clone();
    card(
        ui,
        Some("total"),
        &mut app.stats.expanded,
        Some(Box::new(move |ui: &mut Ui| {
            let lead = match detail_s.range.kind {
                Kind::Month => format!("Every day of {}", listening_stats::month_full(detail_s.range.month)),
                Kind::Year => format!("Every month of {}", detail_s.range.year),
            };
            line(ui, &lead, medium(13.0), INK_MUTED);
            ui.add_space(8.0);
            let (labels, names): (Vec<String>, Vec<String>) = match detail_s.range.kind {
                Kind::Month => (
                    detail_s
                        .bucket_ms
                        .iter()
                        .enumerate()
                        .map(|(i, _)| if i == 0 || (i + 1) % 7 == 0 { format!("{}", i + 1) } else { String::new() })
                        .collect(),
                    detail_s
                        .bucket_ms
                        .iter()
                        .enumerate()
                        .map(|(i, _)| format!("{} {}", listening_stats::month_short(detail_s.range.month), i + 1))
                        .collect(),
                ),
                Kind::Year => (
                    detail_s
                        .bucket_ms
                        .iter()
                        .enumerate()
                        .map(|(i, _)| if i % 3 == 0 { listening_stats::month_short(i as u32 + 1).to_owned() } else { String::new() })
                        .collect(),
                    detail_s
                        .bucket_ms
                        .iter()
                        .enumerate()
                        .map(|(i, _)| listening_stats::month_full(i as u32 + 1).to_owned())
                        .collect(),
                ),
            };
            listening_line(ui, &detail_s.bucket_ms, &labels, &names, egui::Id::new("stats-days-line"));
        })),
        |ui: &mut Ui| {
            let lead = match s.range.kind {
                Kind::Month => "This month, you've been listening for",
                Kind::Year => "This year, you've been listening for",
            };
            line(ui, lead, bold(15.0), INK);
            ui.add_space(2.0);
            // The figure: H : MM as the odometer rolls it, the units small.
            let minutes = s.total_ms / 60_000;
            let at = ui.cursor().left_top();
            let hrs = format!("{}", minutes / 60);
            let mins = format!("{:02}", minutes % 60);
            let h_r = odometer(ui, at, &hrs, 52.0, INK, egui::Id::new("stats-odometer"));
            let colon = galley(ui, ":", bold(52.0), INK);
            // The minutes start past the colon's own width, so the two never
            // sit on each other.
            let m_r = odometer(ui, pos2(h_r.right() + colon.size().x, at.y), &mins, 52.0, INK, egui::Id::new("stats-odometer").with("m"));
            ui.painter().galley(pos2(h_r.right(), at.y), colon, INK);
            let hh = galley(ui, "h", bold(22.0), INK);
            let mm = galley(ui, "m", bold(22.0), INK);
            ui.painter().galley(pos2(m_r.right(), at.y + 52.0 - 22.0 - 8.0), hh.clone(), INK);
            ui.painter().galley(pos2(m_r.right() + hh.size().x, at.y + 52.0 - 22.0 - 8.0), mm.clone(), INK);
            ui.add_space(62.0);
            let comp = comparison_line(ui, s);
            ui.add_space(comp);
            ui.add_space(10.0);
            let (rule, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().rect_filled(rule, 0.0, RULE);
            ui.add_space(12.0);
            facts_row(ui, s);
        },
    );
}

/// The facts under the rule: songs, artists, albums, plays (Mochy's FlowRow,
/// wrapping at the card's width).
fn facts_row(ui: &mut Ui, s: &ListeningStats) {
    let facts = [
        plural(s.song_count, "Song", "Songs"),
        plural(s.artist_count, "Artist", "Artists"),
        plural(s.album_count, "Album", "Albums"),
        plural(s.plays, "play", "plays"),
    ];
    let start = ui.cursor().left();
    let mut x = start;
    let mut y = ui.cursor().top();
    let mut line_h = 0.0f32;
    let right = ui.max_rect().right() - 30.0;
    for f in facts {
        let g = galley(ui, &f, medium(13.0), INK_SECONDARY);
        let w = 16.0 + g.size().x;
        if x > start && x + w > right {
            x = start;
            y += line_h + 6.0;
            line_h = 0.0;
        }
        line_h = line_h.max(g.size().y);
        ui.painter().rect_filled(Rect::from_min_size(pos2(x, y + (g.size().y - 11.0) / 2.0), vec2(11.0, 11.0)), 3.0, FACT_SQUARE);
        ui.painter().galley(pos2(x + 16.0, y), g, INK_SECONDARY);
        x += w + 12.0;
    }
    ui.add_space(y + line_h - ui.cursor().top());
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// How this period compares with the last one (left out when there's nothing
/// fair to compare with), in Mochy's words and accent. Returns its height.
fn comparison_line(ui: &mut Ui, s: &ListeningStats) -> f32 {
    let Some(previous) = s.previous_total_ms.filter(|p| *p >= 10 * 60_000) else {
        return 0.0;
    };
    let prev = s.range.previous();
    let name = match prev.kind {
        Kind::Month => listening_stats::month_full(prev.month).to_owned(),
        Kind::Year => prev.year.to_string(),
    };
    let percent = ((s.total_ms as i64 - previous as i64) * 100 / previous.max(1) as i64) as i32;
    let partial = if s.previous_is_partial { " at this point" } else { "" };
    let text = if percent >= 3 {
        format!("↑ {percent}% more than {name}{partial}")
    } else if percent <= -3 {
        format!("↓ {}% less than {name}{partial}", -percent)
    } else {
        format!("About the same as {name}{partial}")
    };
    let color = if percent >= 3 { ACCENT } else { INK_SECONDARY };
    line(ui, &text, medium(13.0), color)
}

/// "Dominant Genre": the name, the ring and the share, the top five named
/// under it; the detail ranks every genre. Loading and offline states in
/// Mochy's words.
fn genre_card(app: &mut App, ui: &mut Ui, s: &ListeningStats) {
    let shares = listening_stats::genre_shares(&s.top_artists, &app.stats.genres).unwrap_or_default();
    let has = !shares.is_empty();
    let waiting = !has && !app.stats.genres_done;
    let expanded = &mut app.stats.expanded;
    card(
        ui,
        if has { Some("genre") } else { None },
        expanded,
        has.then(|| {
            let shares = shares.clone();
            Box::new(move |ui: &mut Ui| {
                // The ranking caps at ten rows; the donut above gets every share
                // there is, or its ring wouldn't close.
                let rows: Vec<RankRow> = shares
                    .iter()
                    .take(10)
                    .enumerate()
                    .map(|(i, g)| RankRow {
                        title: g.name.clone(),
                        detail: format!("{}% · {}", (g.fraction * 100.0) as i32, listening_stats::short_duration(g.play_time_ms)),
                        value: g.play_time_ms,
                        image: None,
                        swatch: Some(GENRE_COLORS.get(i).copied().unwrap_or(GENRE_OTHER)),
                    })
                    .collect();
                rank_list(ui, &rows, true);
            }) as Box<dyn Fn(&mut Ui)>
        }),
        |ui: &mut Ui| {
            line(ui, "Dominant Genre", bold(15.0), INK);
            if !has {
                if s.top_artists.is_empty() {
                    line(ui, "No artists in your listening yet, so there are no genres to name.", medium(14.0), INK_MUTED);
                    ui.add_space(18.0);
                } else if waiting {
                    line(ui, "Sorting your genres…", medium(14.0), INK_MUTED);
                    ui.add_space(30.0);
                } else {
                    line(ui, "Couldn't name your genres right now - this needs a connection the first time.", medium(14.0), INK_MUTED);
                    ui.add_space(18.0);
                }
                return;
            }
            let top = &shares[0];
            let name = elided(ui, &top.name, bold(24.0), INK, ui.available_width());
            line(ui, &name, bold(24.0), INK);
            ui.add_space(14.0);
            // The ring, the rule between, and the top share's numbers.
            let at = ui.cursor().left_top();
            genre_donut(ui, &shares, egui::Id::new("stats-genre-donut"), pos2(at.x + 46.0, at.y + 46.0), 92.0);
            ui.painter().rect_filled(Rect::from_min_size(pos2(at.x + 92.0 + 14.0, at.y + 45.5), vec2(34.0, 1.0)), 0.0, INK_SECONDARY);
            let nx = at.x + 92.0 + 14.0 + 34.0 + 14.0;
            text(ui, pos2(nx, at.y + 22.0), Align2::LEFT_TOP, &format!("{}%", (top.fraction * 100.0) as i32), bold(22.0), INK);
            let sub = elided(ui, &top.name, medium(12.0), INK_SECONDARY, 140.0);
            text(ui, pos2(nx, at.y + 48.0), Align2::LEFT_TOP, &sub, medium(12.0), INK_SECONDARY);
            ui.add_space(92.0 + 12.0);
            // Identity never by colour alone: the top five are named under the ring.
            let start = ui.cursor().left();
            let mut x = start;
            let mut y = ui.cursor().top();
            let mut line_h = 0.0f32;
            for (i, share) in shares.iter().take(5).enumerate() {
                let color = GENRE_COLORS.get(i).copied().unwrap_or(GENRE_OTHER);
                let g = galley(ui, &share.name, medium(11.0), INK_MUTED);
                let w = 12.0 + g.size().x;
                if x > start && x + w > ui.max_rect().right() - 30.0 {
                    x = start;
                    y += line_h + 6.0;
                    line_h = 0.0;
                }
                line_h = line_h.max(g.size().y);
                ui.painter().circle_filled(pos2(x + 4.0, y + g.size().y / 2.0), 4.0, color);
                ui.painter().galley(pos2(x + 12.0, y), g, INK_MUTED);
                x += w + 12.0;
            }
            ui.add_space(y + line_h - ui.cursor().top());
        },
    );
}

/// "You really love listening to this artist": the circle portrait and the
/// summary; the detail ranks the top ten.
fn artist_card(app: &mut App, ui: &mut Ui, s: &ListeningStats, top: &StatArtist) {
    let rows: Vec<RankRow> = s
        .top_artists
        .iter()
        .take(10)
        .map(|a| RankRow {
            title: a.name.clone(),
            detail: format!("{} · {}", listening_stats::short_duration(a.played * 1000), plural(a.plays, "play", "plays")),
            value: a.played * 1000,
            image: Some(a.thumbs.clone()),
            swatch: None,
        })
        .collect();
    card(
        ui,
        Some("artist"),
        &mut app.stats.expanded,
        Some(Box::new(move |ui: &mut Ui| {
            rank_list(ui, &rows, true);
        })),
        |ui: &mut Ui| {
            line(ui, "You really love listening to this artist", bold(15.0), INK);
            ui.add_space(12.0);
            let at = ui.cursor().left_top();
            ui.painter().circle_filled(pos2(at.x + 40.0, at.y + 40.0), 40.0, CHIP);
            paint_cover(ui, Rect::from_min_size(at, vec2(80.0, 80.0)), &top.thumbs, 40.0, 1.0);
            let name = elided(ui, &top.name, bold(24.0), INK, ui.available_width() - 96.0);
            text(ui, pos2(at.x + 96.0, at.y + 2.0), Align2::LEFT_TOP, &name, bold(24.0), INK);
            let summary = format!("{} playtime and {} from {}", listening_stats::short_duration(top.played * 1000), plural(top.plays, "play", "plays"), top.name);
            let summary = elided(ui, &summary, medium(12.0), INK_MUTED, ui.available_width() - 96.0);
            text(ui, pos2(at.x + 96.0, at.y + 32.0), Align2::LEFT_TOP, &summary, medium(12.0), INK_MUTED);
            ui.add_space(80.0);
        },
    );
}

/// "And without noticing, this song is your #1": the square cover and the
/// title from its artist; the detail ranks the top ten.
fn song_card(app: &mut App, ui: &mut Ui, s: &ListeningStats, top: &StatSong) {
    let rows: Vec<RankRow> = s
        .top_songs
        .iter()
        .take(10)
        .map(|song| RankRow {
            title: song.track.title.clone(),
            detail: format!("{} · {} · {}", song.track.artist_line(), plural(song.plays, "play", "plays"), listening_stats::short_duration(song.played * 1000)),
            value: song.plays as u64,
            image: Some(song.track.thumbs.clone()),
            swatch: None,
        })
        .collect();
    card(
        ui,
        Some("song"),
        &mut app.stats.expanded,
        Some(Box::new(move |ui: &mut Ui| {
            rank_list(ui, &rows, false);
        })),
        |ui: &mut Ui| {
            line(ui, "And without noticing, this song is your #1", bold(15.0), INK);
            ui.add_space(12.0);
            let at = ui.cursor().left_top();
            paint_cover(ui, Rect::from_min_size(at, vec2(78.0, 78.0)), &top.track.thumbs, 12.0, 1.0);
            let title = elided(ui, &format!("{} from {}", top.track.title, top.track.artist_line()), bold(20.0), INK, ui.available_width() - 94.0);
            text(ui, pos2(at.x + 94.0, at.y + 4.0), Align2::LEFT_TOP, &title, bold(20.0), INK);
            let summary = format!("{} and {}", listening_stats::short_duration(top.played * 1000), plural(top.plays, "play", "plays"));
            text(ui, pos2(at.x + 94.0, at.y + 30.0), Align2::LEFT_TOP, &summary, medium(12.0), INK_MUTED);
            ui.add_space(78.0);
        },
    );
}

/// "You couldn't stop playing this one": the repeat day, no detail.
fn repeat_card(app: &mut App, ui: &mut Ui, repeat: &listening_stats::RepeatDay) {
    card(ui, None, &mut app.stats.expanded, None, |ui: &mut Ui| {
        line(ui, "You couldn't stop playing this one", bold(15.0), INK);
        ui.add_space(12.0);
        let at = ui.cursor().left_top();
        paint_cover(ui, Rect::from_min_size(at, vec2(64.0, 64.0)), &repeat.song.track.thumbs, 10.0, 1.0);
        let title = elided(ui, &repeat.song.track.title, bold(18.0), INK, ui.available_width() - 78.0);
        text(ui, pos2(at.x + 78.0, at.y), Align2::LEFT_TOP, &title, bold(18.0), INK);
        let artist = elided(ui, &repeat.song.track.artist_line(), medium(12.0), INK_MUTED, ui.available_width() - 78.0);
        text(ui, pos2(at.x + 78.0, at.y + 24.0), Align2::LEFT_TOP, &artist, medium(12.0), INK_MUTED);
        let times = format!("{} on {}", plural(repeat.plays, "time", "times"), repeat.when);
        text(ui, pos2(at.x + 78.0, at.y + 42.0), Align2::LEFT_TOP, &times, medium(13.0), ACCENT);
        ui.add_space(64.0);
    });
}

/// "You found new music along the way": the count, the share, the best find;
/// the detail ranks the new songs.
fn new_finds_card(app: &mut App, ui: &mut Ui, s: &ListeningStats) {
    let share = if s.total_ms > 0 { (s.new_ms * 100 / s.total_ms) as i32 } else { 0 };
    let rows: Vec<RankRow> = s
        .new_songs
        .iter()
        .map(|song| RankRow {
            title: song.track.title.clone(),
            detail: format!("{} · {} · {}", song.track.artist_line(), plural(song.plays, "play", "plays"), listening_stats::short_duration(song.played * 1000)),
            value: song.plays as u64,
            image: Some(song.track.thumbs.clone()),
            swatch: None,
        })
        .collect();
    card(
        ui,
        Some("new"),
        &mut app.stats.expanded,
        Some(Box::new(move |ui: &mut Ui| {
            rank_list(ui, &rows, false);
        })),
        |ui: &mut Ui| {
            line(ui, "You found new music along the way", bold(15.0), INK);
            line(ui, &plural(s.new_song_count, "new song", "new songs"), bold(32.0), INK);
            ui.add_space(2.0);
            // The claim is what the kept history says, not the listener's whole
            // life: the store's cap can have dropped a song's earlier plays, so
            // the card says no earlier play survives, not never played.
            line(ui, &format!("{share}% of your listening was music with no earlier play of it kept here"), medium(12.0), INK_SECONDARY);
            if let Some(best) = s.new_songs.first() {
                ui.add_space(14.0);
                let at = ui.cursor().left_top();
                paint_cover(ui, Rect::from_min_size(at, vec2(44.0, 44.0)), &best.track.thumbs, 8.0, 1.0);
                text(ui, pos2(at.x + 56.0, at.y), Align2::LEFT_TOP, "Best new find", medium(11.0), INK_MUTED);
                let found = elided(ui, &format!("{} from {}", best.track.title, best.track.artist_line()), bold(14.0), INK, ui.available_width() - 56.0);
                text(ui, pos2(at.x + 56.0, at.y + 16.0), Align2::LEFT_TOP, &found, bold(14.0), INK);
                ui.add_space(44.0);
            }
        },
    );
}

/// "This month, you like to listen to music every" + the weekday; the detail
/// is the seven bars, Monday first.
fn weekday_card(app: &mut App, ui: &mut Ui, s: &ListeningStats) {
    let best = s.weekday_ms.iter().copied().enumerate().max_by_key(|(_, v)| *v).map(|(i, _)| i).unwrap_or(0);
    let labels = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let values = s.weekday_ms;
    card(
        ui,
        Some("weekday"),
        &mut app.stats.expanded,
        Some(Box::new(move |ui: &mut Ui| {
            weekday_bars(ui, &values, &labels, egui::Id::new("stats-weekday"));
        })),
        |ui: &mut Ui| {
            let lead = match s.range.kind {
                Kind::Month => "This month, you like to listen to music every",
                Kind::Year => "This year, you like to listen to music every",
            };
            line(ui, lead, medium(13.0), INK);
            ui.add_space(2.0);
            line(ui, listening_stats::weekday_full(best), bold(32.0), INK);
            ui.add_space(2.0);
            line(ui, &format!("totaling {} hours", listening_stats::format_hours_decimal(s.weekday_ms[best])), medium(12.0), INK_SECONDARY);
        },
    );
}

/// The hour card: mornings/afternoons/evenings/nights by where the peak falls;
/// the detail is the line over the day's hours.
fn hour_card(app: &mut App, ui: &mut Ui, s: &ListeningStats) {
    let best = s.hour_ms.iter().copied().enumerate().max_by_key(|(_, v)| *v).map(|(i, _)| i).unwrap_or(0);
    let lead = match best {
        5..=11 => "And you love to listen in the mornings exactly around",
        12..=16 => "And you love to listen in the afternoons exactly around",
        17..=21 => "And you love to listen in the evenings exactly around",
        _ => "And you love to listen in the nights exactly around",
    };
    let names: Vec<String> = (0..24).map(listening_stats::hour_label).collect();
    let labels: Vec<String> = (0..24)
        .map(|h| if h % 6 == 0 { listening_stats::hour_label(h) } else { String::new() })
        .collect();
    let values = s.hour_ms.to_vec();
    card(
        ui,
        Some("hour"),
        &mut app.stats.expanded,
        Some(Box::new(move |ui: &mut Ui| {
            listening_line(ui, &values, &labels, &names, egui::Id::new("stats-hour-line"));
        })),
        |ui: &mut Ui| {
            line(ui, lead, medium(13.0), INK);
            ui.add_space(2.0);
            line(ui, &listening_stats::hour_label(best), bold(32.0), INK);
            ui.add_space(2.0);
            line(ui, &format!("totaling {} hours at this time!", listening_stats::format_hours_decimal(s.hour_ms[best])), medium(12.0), INK_SECONDARY);
        },
    );
}

/// "Your listening habits": four tiles — days listened, longest streak,
/// longest sitting, biggest day — two to a row.
fn habits_card(app: &mut App, ui: &mut Ui, s: &ListeningStats, habits: &ListeningHabits) {
    card(ui, None, &mut app.stats.expanded, None, |ui: &mut Ui| {
        line(ui, "Your listening habits", bold(15.0), INK);
        ui.add_space(12.0);
        let per_day = s.total_ms / habits.active_days.max(1) as u64;
        let tiles = [
            ("Days you listened", format!("{} of {}", habits.active_days, habits.elapsed_days), format!("About {} a day", listening_stats::short_duration(per_day))),
            ("Longest streak", plural(habits.longest_streak, "day", "days"), "Days in a row with music".to_owned()),
            ("Longest sitting", listening_stats::short_duration(habits.longest_session_ms), habits.longest_session_start.clone()),
            ("Biggest day", listening_stats::short_duration(habits.biggest_day_ms), habits.biggest_day.clone()),
        ];
        for row in tiles.chunks(2) {
            let top = ui.cursor().top();
            let gap = 10.0;
            let w = (ui.available_width() - gap * (row.len() - 1) as f32) / row.len() as f32;
            for (i, (label, value, hint)) in row.iter().enumerate() {
                let x = ui.cursor().left() + i as f32 * (w + gap);
                let r = Rect::from_min_size(pos2(x, top), vec2(w, 76.0));
                ui.painter().rect_filled(r, 14.0, HABIT_TILE);
                text(ui, pos2(r.left() + 12.0, r.top() + 10.0), Align2::LEFT_TOP, label, medium(12.0), INK_MUTED);
                text(ui, pos2(r.left() + 12.0, r.top() + 28.0), Align2::LEFT_TOP, value, bold(22.0), INK);
                if !hint.is_empty() {
                    let hint = elided(ui, hint, medium(11.0), INK_SECONDARY, w - 24.0);
                    text(ui, pos2(r.left() + 12.0, r.top() + 58.0), Align2::LEFT_TOP, &hint, medium(11.0), INK_SECONDARY);
                }
            }
            ui.add_space(76.0 + 10.0);
        }
    });
}

// ------------------------------------------------------------------ picker

/// The picker sheet, Mochy's bottom sheet: Show by (Month/Year radio rows),
/// What year? and What month? as wheels, Done under them. On the desktop it
/// stands over the page as a centered panel on a scrim.
fn picker_sheet(app: &mut App, ui: &mut Ui, today: Civil) {
    if !app.stats.picking {
        return;
    }
    let layer = egui::Id::new("stats-picker");
    // The viewport the page scrolls in, not the page's scrolling content —
    // the sheet stands over what's visible, whatever the scroll.
    let screen = ui.clip_rect();
    let scrim = screen;
    let w = 440.0f32.min(screen.width() - 60.0);
    let h = (screen.height() - 120.0).min(620.0f32);
    let panel = Rect::from_center_size(screen.center(), vec2(w, h));
    ui.painter().rect_filled(scrim, 0.0, Color32::from_black_alpha(160));
    ui.painter().rect_filled(panel, 22.0, CARD);
    // The scrim closes; the panel itself doesn't.
    if ui.interact(scrim, layer.with("scrim"), Sense::click()).clicked()
        && !panel.contains(ui.input(|i| i.pointer.hover_pos()).unwrap_or(screen.min))
    {
        app.stats.picking = false;
    }
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.stats.picking = false;
    }

    let first = app.stats.first_day.unwrap_or(today);
    let mut sheet = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(panel.min, pos2(panel.right(), panel.bottom() - 22.0 - 54.0 - 10.0))).id_salt(layer));
    let st = &mut app.stats;

    // The body scrolls on its own — Done stays a fixed footer under it, so the
    // wheels stay reachable on a short window and never run past the panel.
    egui::ScrollArea::vertical()
        .id_salt(layer.with("body"))
        .auto_shrink([false, false])
        .show(&mut sheet, |sheet| {
        sheet.add_space(22.0);
        line(sheet, "Show by", bold(36.0), INK);
        sheet.add_space(10.0);
        for (kind, label) in [(Kind::Month, "Month"), (Kind::Year, "Year")] {
            let on = st.picking_kind == kind;
            let g = galley(sheet, label, bold(18.0), INK);
            let row = Rect::from_min_size(sheet.cursor().left_top(), vec2(sheet.available_width(), g.size().y + 24.0));
            let resp = sheet
                .interact(row, layer.with(("kind", kind)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            sheet.painter().rect_filled(row, 14.0, if on { PICK_ON } else { CHIP });
            if on {
                sheet.painter().rect_stroke(row, 14.0, Stroke::new(1.0, alpha(INK, 0.45)), egui::StrokeKind::Inside);
            }
            sheet.painter().circle_filled(pos2(row.left() + 30.0, row.center().y), 14.0, FACT_SQUARE);
            if on {
                sheet.painter().circle_filled(pos2(row.left() + 30.0, row.center().y), 6.0, CHIP);
            }
            sheet.painter().galley(pos2(row.left() + 58.0, row.center().y - g.size().y / 2.0), g, INK);
            if on {
                let s = galley(sheet, "Selected", medium(13.0), INK_MUTED);
                sheet.painter().galley(pos2(row.right() - 16.0 - s.size().x, row.center().y - s.size().y / 2.0), s, INK_MUTED);
            }
            if resp.clicked() {
                st.picking_kind = kind;
            }
            sheet.add_space(row.height() + 10.0);
        }
        sheet.add_space(8.0);
        let (rule, _) = sheet.allocate_exact_size(vec2(sheet.available_width(), 1.0), Sense::hover());
        sheet.painter().rect_filled(rule, 0.0, Color32::from_rgb(0x55, 0x55, 0x55));
        sheet.add_space(18.0);

        line(sheet, "What year?", bold(36.0), INK);
        let years: Vec<i32> = (first.y.min(today.y)..=today.y).collect();
        wheel(sheet, layer.with("year"), |y| y.to_string(), years, &mut st.picking_year);

        if st.picking_kind == Kind::Month {
            sheet.add_space(10.0);
            line(sheet, "What month?", bold(36.0), INK);
            let (from, to) = if st.picking_year == first.y && st.picking_year == today.y {
                (first.m, today.m)
            } else if st.picking_year == first.y {
                (first.m, 12)
            } else if st.picking_year == today.y {
                (1, today.m)
            } else {
                (1, 12)
            };
            let months: Vec<u32> = (from..=to).collect();
            if !months.contains(&st.picking_month) {
                st.picking_month = *months.last().unwrap_or(&1);
            }
            let year = st.picking_year;
            let this = (today.y, today.m);
            wheel(sheet, layer.with("month"), move |m| format!("{}{}", listening_stats::month_full(*m), if (year, *m) == this { " (this month)" } else { "" }), months, &mut st.picking_month);
        }
    });

    // Done, pinned under the sheet's contents.
    let done = Rect::from_min_size(pos2(panel.left() + 22.0, panel.bottom() - 22.0 - 54.0), vec2(panel.width() - 44.0, 54.0));
    let resp = ui
        .interact(done, layer.with("done"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().rect_filled(done, 27.0, DONE_PILL);
    let g = galley(ui, "Done", bold(20.0), INK);
    let gs = g.size();
    ui.painter().galley(pos2(done.center().x - gs.x / 2.0, done.center().y - gs.y / 2.0), g, INK);
    if resp.clicked() {
        app.stats.range = Some(match app.stats.picking_kind {
            Kind::Month => StatsRange::month_of(app.stats.picking_year, app.stats.picking_month),
            Kind::Year => StatsRange::year_of(app.stats.picking_year),
        });
        app.stats.picking = false;
    }
}

/// A wheel, Mochy's snapping `Wheel`: five rows tall, the middle row inside the
/// outlined pill is the choice, the rows fade and shrink away from it, and
/// clicking any row picks it.
fn wheel<T: Copy + PartialEq + 'static + std::hash::Hash>(
    ui: &mut Ui,
    id: egui::Id,
    label: impl Fn(&T) -> String,
    items: Vec<T>,
    picked: &mut T,
) {
    let row_h = 40.0;
    let top = ui.cursor().top();
    let w = ui.available_width();
    let rect = Rect::from_min_size(pos2(ui.cursor().left(), top), vec2(w, row_h * 5.0));
    let centre = items.iter().position(|i| i == picked).unwrap_or(0);
    // The picked row sits in the middle outline whatever the list's length —
    // near either end the rows it doesn't have stand empty, the way a short
    // list's do, rather than the outline sliding off the picked row to keep
    // five real ones under it. Done commits what the outline holds, so the
    // two have to agree.
    let offset = centre as f32 - 2.0;
    for (i, item) in items.iter().enumerate() {
        let dy = i as f32 - offset - 2.0;
        let y = rect.center().y + dy * row_h - row_h / 2.0;
        if dy < -2.0 || dy > 2.0 {
            continue;
        }
        let d = (dy.abs() / 2.5).min(1.0);
        let a = (1.0 - d).clamp(0.25, 1.0);
        let k = 1.0 - 0.12 * d;
        let on = item == picked;
        let font = if on { bold(15.0 * k) } else { medium(15.0 * k) };
        let g = galley(ui, &label(item), font, alpha(INK, a));
        let row = Rect::from_min_size(pos2(rect.left(), y), vec2(w, row_h));
        let hit = ui
            .interact(row, id.with(("row", i)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if hit.clicked() {
            *picked = *item;
        }
        let at = pos2(rect.center().x - g.size().x / 2.0, row.center().y - g.size().y / 2.0);
        ui.painter().galley(at, g, alpha(INK, a));
    }
    ui.painter().rect_stroke(
        Rect::from_min_size(pos2(rect.left(), rect.center().y - row_h / 2.0), vec2(w, row_h)),
        row_h / 2.0,
        Stroke::new(1.0, WHEEL_EDGE),
        egui::StrokeKind::Inside,
    );
    ui.advance_cursor_after_rect(rect);
    ui.add_space(8.0);
}
