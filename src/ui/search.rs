//! The search overlay (Liner's, ported): a field that grows out of the sidebar's Search
//! button as a liquid-glass bar, with the panel under it — recent searches when the box
//! is empty, live results when it isn't — folding out of the bar over the page. The
//! source filter rides the results as a row of chips: where the query looks (all of
//! YouTube Music, your library, your uploads, the addons), not what kind of thing it
//! finds — there is no user search here, that's Liner's own.
//!
//! Their motion, read 1:1 out of the rust branch (`widgets/app_frame/search/`): one
//! reversible spring (520, 41, 0.8 — critically damped, so it never overshoots past the
//! button it came from) drives the bar's geometry, opacity and focus together; the
//! island's two contents (history, results) exchange weight as their own two springs
//! run, so the panel never resizes in a jump; and the field's two lines — the placeholder
//! and what was typed — cross through each other on clear, each fading out under a blur
//! while the other fades in.
//!
//! egui can't hand a rect to another widget's frame, so the morph works the other way
//! from theirs: the bar's glass is painted at the rect the spring says, inside one
//! `Area`, rather than a div animating its own bounds. The blur of their `Frame` has no
//! per-label carrier here — the crossing lines take plain opacity, and the whole
//! surface's blur rides the open spring through `Material::without_blur` on the way in
//! (the film is painted while it travels, and a backdrop grab of a rect still in flight
//! reads as its own content smeared).

use egui::{Align2, Color32, Key, Pos2, Rect, Sense, Ui, Vec2, pos2, vec2};

use crate::model::{Card, Target, Track};
use crate::theme::{self, icon};

use super::{Action, App, Page, glass, widgets};

/// The bar's resting height (their `BAR_HEIGHT`, 54).
const BAR_H: f32 = 54.0;
/// The bar's width cap and the margin it keeps from the window (their 660 and 72).
const BAR_MAX_W: f32 = 660.0;
const BAR_MARGIN: f32 = 72.0;
/// The island's gap under the bar (their 8).
const ISLAND_GAP: f32 = 8.0;
/// The results panel's height cap (their 500) and the history's (their 480).
const RESULTS_H: f32 = 500.0;
const HISTORY_H: f32 = 480.0;
/// Their debounce: 320 ms after the last keystroke before the query goes out, and only
/// from two characters on.
const DEBOUNCE: f64 = 0.32;
const MIN_CHARS: usize = 2;
/// How long a closed overlay keeps its query (their `SEARCH_QUERY_CACHE_TTL_MS`): reopen
/// within a minute and the words are still there.
const QUERY_TTL: f64 = 60.0;
/// Their `TextSwitch`: the two lines travel 31 px and cross at 190 ms, cubic
/// bezier (0.32, 0, 0.32, 1) — read as the fork's `ease_in_out` over the same span,
/// which lands within a point of their curve at the half.
const SWITCH_TRAVEL: f32 = 31.0;
const SWITCH_SECS: f32 = 0.19;
/// Their filter pill's spring (296 ms, damping 0.825), carried as the fork's
/// `anim_bool_timed` pairs on the pill's left and width.
const FILTER_SECS: f32 = 0.296;

// ------------------------------------------------------------------ open state

/// The overlay's own state, on `App`: whether it's up, and the timing its morphs read.
#[derive(Default)]
pub(super) struct Search {
    open: bool,
    /// The sidebar/dock Search button's rect, taken the frame the overlay opens — the
    /// bar flies out of it and back into it.
    from: Option<Rect>,
    /// When it closed, to age the query out after [`QUERY_TTL`].
    closed_at: Option<f64>,
    /// The closed overlay's query aged out: the box starts clear on the next open
    /// (taken by `show` the frame it opens).
    expired: bool,
    /// The query as the results last had it: held on clear so the results stay under
    /// the crossing lines until the history takes their place (their `last_query`).
    last_query: String,
    /// Whether a run of the debounce is pending (their `debounce`): the icon spins.
    /// Read by the response pass, to fail only a search that was actually asked.
    pub(super) waiting: bool,
    /// When the query is next due to go out, as the box's text changed.
    due: Option<f64>,
    /// The last ask failed outright: the panel shows the empty state without
    /// re-asking (cleared by a new ask or an edit).
    failed: bool,
    /// The history panel's own scroll, as its wheel leaves it (their `history_scroll`).
    scroll: f32,
    /// The results panel's own scroll (their results list scrolls too; the fork's
    /// painted rows take it as an offset, as the history's).
    results_scroll: f32,
    /// What kind of thing the results are filtered to (their `Filter`, the type row:
    /// All, Songs, Artists, Albums, Playlists — the fork adds Videos; no Users, that's
    /// Liner's own).
    filter: Filter,
    /// The Search page's results as the overlay's own ask found them, kept apart so an
    /// overlay search over the page never swaps the page's stored answer out from
    /// under its route (the page's placeholder would stand forever after). The
    /// responses route the answers in (`Resp::Search*`).
    pub(super) overlay_search: Option<std::sync::Arc<crate::backend::SearchResults>>,
    /// The same, apart, for the Addons scope's answer.
    pub(super) overlay_addons: Option<super::AddonSearch>,
}

/// Their `Filter` (features/search/mod.rs), the type row's tabs: the fork carries the
/// five theirs has that apply, adds Videos of its own, and drops Users — a liner.fm
/// profile search is theirs alone.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Filter {
    #[default]
    All,
    Songs,
    Artists,
    Albums,
    Playlists,
    Videos,
}

impl Filter {
    /// The row's tabs in their order (FILTER_TABS, Users left out): the label's locale
    /// id and its icon (their 16 px glyphs, at the fork's 14).
    const ROW: &'static [(Self, &'static str, char)] = &[
        (Self::All, "search-filter-all", icon::COMPASS),
        (Self::Songs, "nav-songs", icon::MUSIC),
        (Self::Artists, "nav-artists", icon::USER),
        (Self::Albums, "nav-albums", icon::DISC_3),
        (Self::Playlists, "nav-playlists", icon::LIST_MUSIC),
        (Self::Videos, "nav-videos", icon::PLAY),
    ];

    fn label(self) -> &'static str {
        Self::ROW.iter().find(|(f, _, _)| *f == self).map(|&(_, l, _)| l).unwrap_or("search-filter-all")
    }
}

impl Search {
    /// Whether it's up: the sidebar's Search row stays selected while it is.
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    /// Open the overlay, flying out of `from` — the Search button the click came from.
    /// `None` (the "/" shortcut) opens from the sidebar's own button where it is, or
    /// the top-left of the content where there isn't one on screen.
    pub(super) fn open_at(&mut self, from: Option<Rect>, now: f64) -> bool {
        // Theirs is a toggle (`toggleSearch`): the button's second click closes.
        if self.open {
            self.close(true);
            return false;
        }
        self.open = true;
        self.from = from.or(self.from);
        self.scroll = 0.0;
        self.results_scroll = 0.0;
        if self.closed_at.is_some_and(|t| now - t >= QUERY_TTL) {
            // Their cache aged out: the box starts clear, and the results with it.
            self.last_query.clear();
            self.expired = true;
        }
        self.closed_at = None;
        true
    }

    /// The aged-out query clears what the box had, once, on the open that follows it.
    pub(super) fn take_expired_clears(&mut self) -> bool {
        std::mem::take(&mut self.expired)
    }

    /// The query's answer landed: the spinner stands down. The pending edit's deadline
    /// is kept — a reply for what was asked must not eat the wait for what's being
    /// typed (a newer query's debounce runs on, and submits when it expires).
    pub(super) fn answered(&mut self) {
        self.waiting = false;
    }

    /// A search failed outright (`Resp::Error`): the spinner stands down, and the
    /// panel shows the query's empty state rather than re-asking forever.
    pub(super) fn failed(&mut self) {
        self.waiting = false;
        self.due = None;
        self.failed = true;
    }

    /// The query's words changed, or a fresh ask went out: whatever failure stood is gone.
    pub(super) fn asking(&mut self) {
        self.failed = false;
    }

    /// Close the overlay, keeping the query when it has words (their cache: reopen
    /// within a minute and the words are still there).
    pub(super) fn close(&mut self, keep_text: bool) {
        if !self.open {
            return;
        }
        self.open = false;
        if !keep_text {
            self.last_query.clear();
        }
    }
}

/// Where the bar opens from when nothing better is known: the sidebar rail's line, the
/// height of a nav row, so the flight reads as out of the sidebar's Search even when
/// the button itself wasn't the trigger.
fn default_origin(screen: Rect) -> Rect {
    Rect::from_min_size(Pos2 { x: screen.left() + 12.0, y: screen.top() + 104.0 }, vec2(44.0, 36.0))
}

// ------------------------------------------------------------------ springs

/// One reversible spring, the fork's `nowplaying` carrier: a value 0–1 that picks up
/// from where it stands when the target flips, never overshooting where it came from by
/// more than the physics says. Liner's progress drives geometry, opacity and focus
/// together off one spring; the same here — `sample` is that one number.
#[derive(Clone, Copy)]
struct Flight {
    on: bool,
    from: f32,
    t0: f64,
}

impl Flight {
    /// Their spring (520, 41, 0.8) is critically damped (ζ = 41/(2√(520·0.8)) ≈ 1.005):
    /// it leaves fast and eases in the last stretch, ~96 % settled at 200 ms and
    /// 99.6 % at 300 ms. As a closed form: ω = √(k/m) = √650 ≈ 25.5 rad/s, and the step
    /// from 0 to 1 is 1 − (1 + ωt)·e^(−ωt).
    const OMEGA: f32 = 25.5;

    fn val(&self, now: f64) -> f32 {
        let t = (now - self.t0).max(0.0) as f32;
        let target = if self.on { 1.0 } else { 0.0 };
        // Far enough along that the exponential underflows: the step is done.
        let step = if t * Self::OMEGA > 20.0 { 1.0 } else { 1.0 - (1.0 + Self::OMEGA * t) * (-Self::OMEGA * t).exp() };
        self.from + (target - self.from) * step
    }
}

/// The one flight's progress this frame, 0 at the button, 1 fully open — Reduce motion
/// lands it at once.
fn flight(ctx: &egui::Context, on: bool) -> f32 {
    let now = ctx.input(|i| i.time);
    let id = egui::Id::unique("search-flight");
    if theme::speed() <= 0.0 {
        ctx.data_mut(|d| d.insert_temp(id, Flight { on, from: if on { 1.0 } else { 0.0 }, t0: now }));
        return if on { 1.0 } else { 0.0 };
    }
    let mut a = ctx.data(|d| d.get_temp::<Flight>(id)).unwrap_or(Flight { on: false, from: 0.0, t0: now });
    let val = a.val(now);
    if a.on != on {
        a = Flight { on, from: val, t0: now };
    }
    ctx.data_mut(|d| d.insert_temp(id, a));
    let v = a.val(now);
    if v < 1.0 && on || v > 0.0 && !on {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
    v
}

// ------------------------------------------------------------------ geometry

/// The bar's resting rect: capped at their 660, centred over the content beside the
/// sidebar, on the window's top line (their `bar_bounds`, its 60 px top and the insets).
fn bar_rect(screen: Rect, side_w: f32) -> Rect {
    let content = Rect::from_x_y_ranges(side_w + 6.0..=screen.right() - 6.0, screen.top()..=screen.bottom());
    let w = (content.width() - BAR_MARGIN.min(content.width())).min(BAR_MAX_W).max(180.0);
    let x = content.left() + (content.width() - w) / 2.0;
    Rect::from_min_size(pos2(x, screen.top() + 6.0), vec2(w, BAR_H))
}

/// Their `results_share` and `layer_weight` 1:1: the island's height blends between the
/// two contents' heights by how far each has come in, and the contents cross their
/// opacity at the blend's midpoint — outgoing rows stay under the incoming ones until
/// the exchange is done, so a reversal mid-way shows neither list jump.
fn results_share(list: f32, results: f32) -> f32 {
    if list == 0.0 { 0.0 } else { (results / list).clamp(0.0, 1.0) }
}

fn layer_weight(share: f32) -> f32 {
    let t = ((share - 0.2) / 0.6).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ------------------------------------------------------------------ overlay

/// Draw the search overlay. Called every frame from the app's overlay pass, after the
/// pages and before the suggestions (which stand down while it's up).
pub(super) fn show(app: &mut App, ctx: &egui::Context, side_w: f32) {
    let now = ctx.input(|i| i.time);
    let on = app.search_ui.open;
    let t = flight(ctx, on);
    if !on && t <= 0.001 {
        if app.search_ui.closed_at.is_none() {
            app.search_ui.closed_at = Some(now);
        }
        return;
    }
    if on {
        app.search_ui.closed_at = None;
    }
    let screen = ctx.content_rect();
    let bar_to = bar_rect(screen, side_w);
    let from = app.search_ui.from.unwrap_or_else(|| default_origin(screen));
    // The flight both ways: geometry lerped along it, opacity their `p·(2−p)` and blur
    // their `(1−p)²` (the bar reads as a bead of glass swelling out of the button).
    let mix = |a: f32, b: f32| a + (b - a) * t;
    let bar = Rect::from_min_size(
        pos2(mix(from.left(), bar_to.left()), mix(from.top(), bar_to.top())),
        vec2(mix(from.width(), bar_to.width()), mix(from.height(), bar_to.height())),
    );
    let opacity = t * (2.0 - t);
    let blur = (1.0 - t) * (1.0 - t);

    // The field's text rides a second, inner reveal (the electron branch's content
    // fade: in at 160 ms after a 70 ms hold, out at 80 ms), so the glass arrives
    // before the words do and the close takes the words first.
    let content_in = theme::anim_bool_timed(ctx, "search-field-in", on, 0.16);
    let content_out = theme::anim_bool_timed(ctx, "search-field-out", on, 0.08);
    let content = if on { (content_in - 0.07).clamp(0.0, 1.0) / 0.93 } else { content_out };

    // Esc closes the overlay, taken by the app's shortcut chain before this frame's
    // pages see it (`App::shortcuts`); a click on the dim dismisses here.

    // The dim over the page behind, black at 20 % (their `bg-black/20`), riding the
    // flight's own `p·(2−p)` so it blooms in with the bar rather than on its own
    // clock. Theirs covers the page area alone (`left 62, right 0, top 38, bottom 0`):
    // the sidebar and the title bar stay live — a nav click navigates, the window
    // buttons stay the window's — so clicks there pass through to the app.
    let dim = opacity;
    let dim_id = egui::Id::unique("search-dim-layer");
    let mut dismissed = false;
    if dim > 0.001 {
        let page_area = Rect::from_min_max(
            pos2(screen.left() + side_w, screen.top() + super::titlebar::HEIGHT),
            screen.right_bottom(),
        );
        egui::Area::new(dim_id)
            .order(egui::Order::Middle)
            .fixed_pos(page_area.min)
            .show(ctx, |ui| {
                let painter = ui.painter_at(page_area);
                painter.rect_filled(page_area, 0.0, Color32::from_black_alpha((0.2 * dim * 255.0) as u8));
                let resp = ui.allocate_rect(page_area, Sense::click());
                if resp.clicked() {
                    dismissed = true;
                }
            });
    }

    let query = app.search_text.clone();
    let has_query = !query.trim().is_empty();
    // The history list: what the search landing keeps (the fork's own recents), the
    // panel's first content.
    let history_n = app.recent_searches.len();
    // Their history height, the fork's row size: the header zone, one 64 px row per
    // entry, the 6 px gap between them, the list padding — clamped to the 480 cap.
    let history_h = (44.0 + history_n as f32 * 64.0 + history_n.saturating_sub(1) as f32 * 6.0 + 14.0).min(HISTORY_H);

    // Their two list springs: the panel itself (either content is up) and the results
    // mode. Their `Morph::resize` carries the height blend; the fork's `anim` takes it.
    let list = theme::anim(ctx, "search-list", if has_query || history_n > 0 { 1.0 } else { 0.0 }, 0.3);
    let results = theme::anim(ctx, "search-results", if has_query { 1.0 } else { 0.0 }, 0.3);
    let share = results_share(list, results);
    let mix_w = layer_weight(share);
    let island_h = if has_query { history_h + (RESULTS_H.min(screen.height() - bar_to.bottom() - ISLAND_GAP - 6.0) - history_h) * share } else { history_h };
    let island = Rect::from_min_size(pos2(bar_to.left(), bar_to.bottom() + ISLAND_GAP), vec2(bar_to.width(), island_h.max(0.0)));

    // Their two-stage bounds, 1:1 (`list_bounds` in their mod.rs): the open spring
    // carries the panel from a zero-height line at the *button's* bottom edge — the
    // panel emerges out of the sidebar together with the bar, not from mid-air — while
    // the list spring unfolds the bar's own sliver (22 % in from each side, 12 px down,
    // both off the *resting* bar) into the island's place.
    let anchor_line = Rect::from_min_size(pos2(from.left(), from.bottom()), vec2(from.width(), 0.0));
    let inset = bar_to.width() * 0.22;
    let folded = Rect::from_min_size(
        pos2(bar_to.left() + inset, bar_to.top() + 12.0),
        vec2(bar_to.width() - inset * 2.0, bar_to.height() - 24.0),
    );
    let island_t = list.clamp(0.0, 1.0);
    let lerp_r = |a: Rect, b: Rect, k: f32| Rect::from_min_size(
        pos2(a.left() + (b.left() - a.left()) * k, a.top() + (b.top() - a.top()) * k),
        vec2(a.width() + (b.width() - a.width()) * k, a.height() + (b.height() - a.height()) * k),
    );
    let unfolded = lerp_r(folded, island, island_t);
    let island_rect = lerp_r(anchor_line, unfolded, t);

    let open = on;
    let mut close = dismissed;
    // An aged-out query clears the box on the open that follows it (their 60 s cache).
    if open && app.search_ui.take_expired_clears() {
        app.search_text.clear();
        app.search_ui.last_query.clear();
        app.search_ui.waiting = false;
        app.search_ui.due = None;
    }
    let accent = app.accent_color();

    // The bar and the island, one layer each, above the dim: the field first so the
    // island's glass never paints over its content.
    egui::Area::new(egui::Id::unique("search-bar"))
        .order(egui::Order::Middle)
        .fixed_pos(bar.min)
        .show(ctx, |ui| {
            ui.set_clip_rect(bar);
            field(app, ui, bar, &query, opacity, blur, content, open, &mut close, results <= 0.001);
        });

    if island_rect.height() > 0.5 && island_t > 0.001 {
        let reveal = island_t * (2.0 - island_t);
        egui::Area::new(egui::Id::unique("search-island"))
            .order(egui::Order::Middle)
            .fixed_pos(island_rect.min)
            .show(ctx, |ui| {
                ui.set_clip_rect(island_rect);
                // The island's own film, a dialog's deep frost (it floats over the
                // dimmed page, as the command palette does), its blur off while it
                // travels: a backdrop grab of a rect still in flight reads as its own
                // content smeared, so the film lands before the blur comes on.
                let m = glass::Material::dialog(glass::ambient(ctx)).at_radius(12.0);
                let m = if t < 1.0 { m.without_blur() } else { m };
                glass::paint(ui, island_rect, &m);
                panel(app, ui, island_rect, &query, has_query, share, mix_w, reveal, open);
            });
    }

    if close {
        app.search_ui.open = false;
        app.suggestions = Default::default();
        app.suggest_sel = None;
    }

    // Repaint while any of the morphs still move.
    if t < 1.0 && on || t > 0.0 && !on || list < 1.0 && (has_query || history_n > 0) || share > 0.0 && share < 1.0 {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
}

// ------------------------------------------------------------------ the field

/// The bar: the search icon (a spinner while the query is debounced), the box, and the
/// clear ✕ — laid out inside `bar`, at the opacity and blur the flight has reached.
fn field(app: &mut App, ui: &mut Ui, bar: Rect, query: &str, opacity: f32, blur: f32, content: f32, open: bool, close: &mut bool, results_gone: bool) {
    // The glass bead: a dialog's frost over the dimmed page (the palette's own),
    // its blur off while the bar is still in flight.
    let m = glass::Material::dialog(glass::ambient(ui.ctx())).at_radius(12.0);
    let m = if opacity < 0.999 { m.without_blur() } else { m };
    glass::paint(ui, bar, &m);

    // Content rides its own reveal, and the blur their `Frame` carries while it moves:
    // the fork's labels take plain alpha, the surface's own film is already in flight.
    let a = opacity * content;
    let busy = app.search_ui.waiting;

    let inner = bar.shrink2(vec2(18.0, 0.0));
    let line_y = bar.center().y;

    // The icon slot (19 px, their size), swapped for a spinner while the debounce runs.
    let icon_c = pos2(inner.left() + 10.0, line_y);
    if busy {
        spinner(ui, icon_c, 8.5, theme::text_dim(), a);
    } else {
        widgets::icon_at(ui, icon_c, icon::SEARCH, 17.0, theme::with_alpha(theme::text_dim(), a));
    }

    // The box. Their `TextSwitch` crosses the placeholder and the typed line through
    // each other on clear; egui's hint text is one string, so the crossing is carried
    // by two painted lines while the box itself is transparent to clicks in between.
    let text_x = inner.left() + 32.0;
    let clear_w = if query.is_empty() { 0.0 } else { 30.0 };
    let text_w = inner.right() - clear_w - text_x;
    let switch = theme::anim_bool(ui.ctx(), "search-text-switch", !query.is_empty(), SWITCH_SECS);
    // The line that's leaving keeps the words until the crossing is done.
    let held = app.search_ui.last_query.clone();

    let edit_rect = Rect::from_min_size(pos2(text_x, bar.top()), vec2(text_w.max(0.0), bar.height()));
    let mut edit_resp = None;
    if open {
        let edit = ui.put(
            edit_rect,
            egui::TextEdit::singleline(&mut app.search_text)
                .hint_text(egui::RichText::new(tr!("nav-search-music")).color(Color32::TRANSPARENT))
                .font(theme::regular(16.0))
                .frame(egui::Frame::NONE)
                .text_color(theme::with_alpha(theme::text(), a.max(0.01)))
                .align(Align2::LEFT_CENTER)
                .desired_width(text_w.max(0.0)),
        );
        // Theirs focuses *and selects all* on open (`input.select_all`): a kept query
        // is one ⌫ from gone, not appended to. A modal above (a track row's menu)
        // keeps its own focus; the box takes it back only on an explicit refocus.
        let modal_up = ui.ctx().memory(|m| m.top_modal_layer()).is_some();
        if !edit.has_focus() && !modal_up {
            edit.request_focus();
        }
        if !edit.has_focus() && !modal_up && std::mem::take(&mut app.search_select_all) {
            if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), edit.id) {
                let n = app.search_text.chars().count();
                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(n),
                )));
                st.store(ui.ctx(), edit.id);
            }
        }
        app.search_focused = edit.has_focus();
        edit_resp = Some(edit.clone());
        let q = app.search_text.trim().to_owned();
        if edit.changed() {
            if !q.is_empty() {
                // Held for the crossing on clear (their `last_query`): the words
                // that fall away, and the results that stay under them until the
                // history takes their place.
                app.search_ui.last_query = app.search_text.clone();
            }
            app.suggest_sel = None;
            let now = ui.input(|i| i.time);
            app.search_ui.due = Some(now + DEBOUNCE);
            app.search_ui.waiting = q.chars().count() >= MIN_CHARS;
            app.search_ui.asking();
            if q.is_empty() {
                app.search_ui.waiting = false;
                app.search_ui.due = None;
            }
        }
        // A link pasted in opens (Shift+Enter queues it), exactly as the page's field
        // takes it: the overlay's Enter is a search, and a URL is not one to type.
        if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !q.is_empty() {
            if let Some(link) = crate::link::parse(&q) {
                let shift = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if modifiers.shift)));
                app.search_ui.close(false);
                app.actions.push(Action::OpenLink(link, shift));
                return;
            }
            app.search_ui.due = None;
            app.search_ui.waiting = false;
            ask(app, &q);
            // Their Enter records the query itself in the history (`submitSearchQuery`),
            // ahead of whatever result is clicked later.
            remember_query(app, &q);
        }
    }

    // The painted lines of their `TextSwitch`: the placeholder (upper) and the words
    // (lower) cross, each at its own y offset and alpha; the blur that rides theirs is
    // the surface's own while it travels, so the lines take plain alpha here.
    if switch < 0.999 || query.is_empty() {
        let upper_a = (1.0 - switch) * a;
        if upper_a > 0.01 {
            let g = ui.painter().layout_no_wrap(tr!("nav-search-music").to_owned(), theme::regular(16.0), Color32::PLACEHOLDER);
            let y = line_y - SWITCH_TRAVEL * switch;
            ui.painter().galley(pos2(text_x, y - g.size().y / 2.0), g, theme::with_alpha(theme::text_faint(), upper_a));
        }
    }
    if switch > 0.001 && query.is_empty() && !held.is_empty() {
        // Clearing: the words fall away down through the placeholder's crossing.
        let g = ui.painter().layout_no_wrap(held.clone(), theme::regular(16.0), Color32::PLACEHOLDER);
        let y = line_y + SWITCH_TRAVEL * (1.0 - switch);
        let lower_a = switch * a;
        if lower_a > 0.01 {
            ui.painter().galley(pos2(text_x, y - g.size().y / 2.0), g, theme::with_alpha(theme::text(), lower_a));
        }
    }

    // The clear ✕ (their 19 px, at the box's end while there are words).
    if !query.is_empty() {
        let x_c = pos2(inner.right() - 10.0, line_y);
        let r = Rect::from_center_size(x_c, Vec2::splat(30.0));
        let resp = widgets::named(ui.interact(r, ui.scope_id().with("search-overlay-clear"), Sense::click()), tr!("search-clear"))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
        widgets::icon_at(ui, x_c, icon::X, 16.0, theme::lerp_color(theme::text_dim(), theme::text(), h));
        if resp.clicked() {
            app.search_text.clear();
            // `last_query` is left standing: the words fall away through the crossing
            // under it, and the results under them hold until the history takes their
            // place (retired below once both anims have finished).
            app.search_ui.due = None;
            app.search_ui.waiting = false;
            app.suggestions = Default::default();
            app.suggest_sel = None;
            if let Some(e) = &edit_resp {
                e.request_focus();
            }
        }
    }

    // Their retire condition, 1:1: once the crossing's lower line is gone and the
    // results layer has fully folded away, the held query goes — until then the panel
    // keeps drawing its results under the history coming in.
    if query.is_empty() && switch <= 0.001 && results_gone {
        app.search_ui.last_query.clear();
    }

    // The debounce: as many repaints as the wait needs, and the ask when it's due.
    if let Some(due) = app.search_ui.due {
        let now = ui.input(|i| i.time);
        if now >= due {
            app.search_ui.due = None;
            let q = app.search_text.trim().to_owned();
            if q.chars().count() >= MIN_CHARS {
                ask(app, &q);
            }
        } else {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(due - now));
        }
    }
    if busy {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(66));
    }
    let _ = (blur, content, close);
}

/// Send the query out under the overlay's own ask, dropping older answers as they come.
fn ask(app: &mut App, q: &str) {
    app.search_ui.waiting = true;
    app.search_ui.asking();
    app.search_ui.due = None;
    let req = app.search_request(q);
    app.backend.request(req);
}

/// Their Enter's own history entry (`submitSearchQuery`): the query itself, a plain
/// row that re-runs the search when it's clicked. A result clicked after replaces it,
/// as theirs does (the click's own entry goes to the front).
fn remember_query(app: &mut App, q: &str) {
    let entry = super::RecentSearch {
        query: q.to_owned(),
        target: None,
        title: q.to_owned(),
        subtitle: tr!("search-recent-query").to_owned(),
        thumb: None,
        round: false,
    };
    app.recent_searches.retain(|s| !(s.target.is_none() && s.query.eq_ignore_ascii_case(q)));
    app.recent_searches.insert(0, entry);
    app.recent_searches.truncate(super::RECENT_SEARCHES_MAX);
}

// ------------------------------------------------------------------ the island

/// The panel under the bar: the source filter's chip row, then the history (no query)
/// or the live results (a query), crossing by the two lists' exchange weight.
fn panel(app: &mut App, ui: &mut Ui, island: Rect, query: &str, has_query: bool, share: f32, mix_w: f32, reveal: f32, open: bool) {
    let a = reveal;
    // Their outgoing layer stays under the incoming one until the exchange is done: the
    // history draws at `1 − mix_w`, the results at `mix_w`, whichever is on top by which
    // way the exchange runs.
    let history_a = (1.0 - mix_w) * a;
    let results_a = mix_w * a;

    let head = if has_query { filter_rows_h(app) } else { 0.0 };
    if results_a > 0.01 && has_query {
        // The type row, theirs 1:1 (their `FILTER_TABS`: 30 pt tabs, 6 pt gaps, the
        // glyph before the label, the pill on its own spring), the fork's Videos tab
        // added, Users left out. It filters the answer already on screen — their own
        // row does the same, the query stands.
        let row = Rect::from_min_size(island.left_top(), vec2(island.width(), 48.0));
        type_row(app, ui, row, results_a, open);
        // The source row under it (the fork's search scopes on the same chip geometry):
        // where the query looks — all of YouTube Music, your library, your uploads,
        // the addons (when one can answer).
        if app.has_addon_source() || app.addons_scope() {
            let row = Rect::from_min_size(pos2(island.left(), island.top() + 48.0), vec2(island.width(), 40.0));
            source_row(app, ui, row, results_a, open);
        }
    }

    let body = Rect::from_min_max(
        pos2(island.left(), island.top() + head),
        island.right_bottom(),
    );
    if body.height() <= 0.0 {
        return;
    }

    // The history: the fork's recents list, redrawn as the overlay's own rows (their
    // 64 px card, artwork and title/subtitle, ✕ to remove, Clear on the header).
    if history_a > 0.01 {
        let saved = ui.clip_rect();
        ui.set_clip_rect(saved.intersect(body));
        history(app, ui, body, history_a);
        ui.set_clip_rect(saved);
    }

    // The results: the query's live answer — songs first, then artists, albums and
    // playlists — the same rows the search page draws, one screen of them. On clear
    // the layer is the held query's (their `last_query`): it stays under the crossing
    // lines until the history has fully taken its place, then goes.
    if results_a > 0.01 {
        let held = app.search_ui.last_query.clone();
        let shown = if has_query { query.to_owned() } else { held };
        if !shown.trim().is_empty() {
            let saved = ui.clip_rect();
            ui.set_clip_rect(saved.intersect(body));
            results(app, ui, body, &shown, results_a, share);
            ui.set_clip_rect(saved);
        }
    }
}

/// How much of the two chip rows the results carry above the list (two rows: the type
/// tabs, then the source chips — the source row only where it can change, the Addons
/// chip away without an addon).
fn filter_rows_h(app: &App) -> f32 {
    48.0 + if app.has_addon_source() || app.addons_scope() { 40.0 } else { 0.0 }
}

/// One chip of a filter row: the label (and its glyph, on the type row) centred in
/// `r`; the pill under the selected one is painted by [`pill`], before these.
fn chip(ui: &mut Ui, r: Rect, id: egui::Id, label: &str, glyph: Option<char>, selected: bool, a: f32) -> egui::Response {
    let resp = widgets::named(ui.interact(r, id, Sense::click()), label)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let fg = if selected { theme::text() } else { theme::text_dim() };
    let g = ui.painter().layout_no_wrap(label.to_owned(), theme::semibold(13.5), Color32::PLACEHOLDER);
    let gw = if glyph.is_some() { 20.0 } else { 0.0 };
    let x = r.center().x - (g.size().x + gw) / 2.0;
    if let Some(gl) = glyph {
        widgets::icon_at(ui, pos2(x + 7.0, r.center().y), gl, 14.0, theme::with_alpha(fg, a));
    }
    ui.painter().galley(pos2(x + gw, r.center().y - g.size().y / 2.0), g, theme::with_alpha(fg, a));
    resp
}

/// Where a row's selected chip sits, and its width — the pill interpolates between
/// the last selection and this one on its own spring (their layoutId pill, 296 ms).
fn pill(ui: &Ui, key: &str, x: f32, widths: &[f32], gaps: f32, sel: usize, h: f32, y: f32, a: f32) {
    let mut left = x;
    for (i, w) in widths.iter().enumerate() {
        if i == sel {
            break;
        }
        left += w + gaps;
    }
    let pill_left = theme::anim(ui.ctx(), ui.scope_id().with((key, "left")), left, FILTER_SECS);
    let pill_w = theme::anim(ui.ctx(), ui.scope_id().with((key, "width")), widths.get(sel).copied().unwrap_or(0.0), FILTER_SECS);
    if pill_w > 0.0 && a > 0.01 {
        ui.painter().rect_filled(Rect::from_min_size(pos2(pill_left, y), vec2(pill_w, h)), 12.0, theme::with_alpha(theme::glass(0.12), a));
    }
}

/// Their type row (FILTER_TABS): what kind of thing the results show. All, Songs,
/// Artists, Albums, Playlists — theirs — plus this fork's Videos; no Users, that's
/// Liner's own (a liner.fm profile search) and there are no profiles here. The
/// fork's Recognize song button at the row's end, the search page's own beside-its-
/// filters spot.
fn type_row(app: &mut App, ui: &mut Ui, row: Rect, a: f32, open: bool) {
    let pad = 14.0;
    let x = row.left() + pad;
    let y = row.top() + 7.0;
    let h = 30.0;
    let gap = 6.0;
    // `tr!` takes its id as a literal, so the label is looked up by match here.
    let label = |f: Filter| match f {
        Filter::All => tr!("search-filter-all"),
        Filter::Songs => tr!("nav-songs"),
        Filter::Artists => tr!("nav-artists"),
        Filter::Albums => tr!("nav-albums"),
        Filter::Playlists => tr!("nav-playlists"),
        Filter::Videos => tr!("nav-videos"),
    };
    let tabs: Vec<(Filter, &str, Option<char>)> = Filter::ROW.iter().map(|&(f, _, g)| (f, label(f), Some(g))).collect();
    let widths: Vec<f32> = tabs.iter().map(|(_, l, g)| {
        let galley = ui.painter().layout_no_wrap(l.to_string(), theme::semibold(13.5), Color32::PLACEHOLDER);
        galley.size().x + 28.0 + if g.is_some() { 14.0 } else { 0.0 }
    }).collect();
    let sel = tabs.iter().position(|(f, _, _)| *f == app.search_ui.filter).unwrap_or(0);
    pill(ui, "search-type-pill", x, &widths, gap, sel, h, y, a);
    let mut cx = x;
    for (i, (f, l, g)) in tabs.iter().enumerate() {
        let r = Rect::from_min_size(pos2(cx, y), vec2(widths[i], h));
        let selected = i == sel;
        let resp = chip(ui, r, ui.scope_id().with(("search-type", i)), l, *g, selected, a);
        if resp.clicked() && open && !selected {
            app.search_ui.filter = *f;
            app.search_ui.results_scroll = 0.0;
        }
        cx += widths[i] + gap;
    }
    // Recognize song (the fork's Shazam) at the row's end, the page's own box-corner
    // button as a chip: a click closes the overlay and starts the listen, as the
    // page's button starts it beside the field.
    let rl = tr!("recognize-song");
    let g = ui.painter().layout_no_wrap(rl.to_owned(), theme::semibold(13.5), Color32::PLACEHOLDER);
    let rw = g.size().x + 28.0 + 14.0;
    let r = Rect::from_min_size(pos2(row.right() - pad - rw, y), vec2(rw, h));
    let resp = widgets::named(ui.interact(r, ui.scope_id().with("search-recognize"), Sense::click()), rl)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hov = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    let busy = app.recognize.busy();
    if busy {
        ui.painter().rect_filled(r, 12.0, theme::with_alpha(theme::glass(0.16), a));
    } else if hov > 0.0 {
        ui.painter().rect_filled(r, 12.0, theme::with_alpha(theme::glass(0.07), a * hov));
    }
    let fg = if busy { theme::text() } else { theme::lerp_color(theme::text_dim(), theme::text(), hov) };
    widgets::icon_at(ui, pos2(r.left() + 14.0, r.center().y), icon::HEADPHONES, 14.0, theme::with_alpha(fg, a));
    ui.painter().galley(pos2(r.left() + 28.0, r.center().y - g.size().y / 2.0), g, theme::with_alpha(fg, a));
    if resp.clicked() && open {
        app.search_ui.close(true);
        super::recognize::start(app);
    }
}

/// The fork's source row, on the same chip geometry as theirs: where the query looks —
/// YouTube Music, your library, your uploads, the addons (when one can answer).
fn source_row(app: &mut App, ui: &mut Ui, row: Rect, a: f32, open: bool) {
    let pad = 14.0;
    let x = row.left() + pad;
    let y = row.top() + 3.0;
    let h = 30.0;
    let gap = 6.0;
    let pick = app.xfer.picking.is_some();
    let mut chips: Vec<(Option<crate::ytm::Scope>, String, bool)> = vec![
        (Some(crate::ytm::Scope::Everywhere), "YT Music".to_owned(), app.search_scope == crate::ytm::Scope::Everywhere && !app.addons_scope()),
        (Some(crate::ytm::Scope::Library), tr!("nav-library").to_owned(), app.search_scope == crate::ytm::Scope::Library && !app.addons_scope()),
        (Some(crate::ytm::Scope::Uploads), tr!("nav-uploads").to_owned(), app.search_scope == crate::ytm::Scope::Uploads && !app.addons_scope()),
    ];
    if !pick && app.has_addon_source() {
        chips.push((None, tr!("nav-search-addons").to_owned(), app.addons_scope()));
    }
    let widths: Vec<f32> = chips.iter().map(|(_, label, _)| {
        let g = ui.painter().layout_no_wrap(label.clone(), theme::semibold(13.5), Color32::PLACEHOLDER);
        g.size().x + 28.0
    }).collect();
    let sel = chips.iter().position(|c| c.2).unwrap_or(0);
    pill(ui, "search-source-pill", x, &widths, gap, sel, h, y, a);
    let mut cx = x;
    for (i, (scope, label, selected)) in chips.iter().enumerate() {
        let r = Rect::from_min_size(pos2(cx, y), vec2(widths[i], h));
        let resp = chip(ui, r, ui.scope_id().with(("search-source", i)), label, None, *selected, a);
        if resp.clicked() && open && !*selected {
            if let Some(scope) = scope {
                app.search_scope = *scope;
                app.search_addons = false;
            } else {
                app.search_addons = true;
            }
            app.search = None;
            app.addon_search = None;
            app.search_ui.overlay_search = None;
            app.search_ui.overlay_addons = None;
            app.search_ui.results_scroll = 0.0;
            let q = app.search_text.trim().to_owned();
            if q.chars().count() >= MIN_CHARS {
                ask(app, &q);
            }
        }
        cx += widths[i] + gap;
    }
}

/// The history panel: the fork's recent searches, their rows.
fn history(app: &mut App, ui: &mut Ui, body: Rect, a: f32) {
    let pad = 14.0;
    if app.recent_searches.is_empty() {
        widgets::text_at(ui, pos2(body.left() + pad + 6.0, body.top() + 26.0), tr!("search-landing"), theme::regular(15.0), theme::with_alpha(theme::text_dim(), a), body.width() - pad * 2.0);
        return;
    }
    // The header: their "Recent searches" and Clear.
    widgets::text_at(ui, pos2(body.left() + pad + 6.0, body.top() + 26.0), tr!("search-recent"), theme::semibold(13.0), theme::with_alpha(theme::text_dim(), a), 200.0);
    let clear_r = Rect::from_min_size(pos2(body.right() - pad - 60.0, body.top() + 8.0), vec2(60.0, 28.0));
    let clear = widgets::named(ui.interact(clear_r, ui.scope_id().with("search-history-clear"), Sense::click()), tr!("search-clear-history"))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let g = ui.painter().layout_no_wrap(tr!("search-clear-history").to_owned(), theme::regular(12.0), Color32::PLACEHOLDER);
    let clear_w = g.size().x;
    ui.painter().galley(pos2(body.right() - pad - 6.0 - clear_w, body.top() + 20.0), g, theme::with_alpha(theme::text_faint(), a));
    if clear.clicked() {
        app.recent_searches.clear();
    }
    // The rows, clipped to the body; the wheel scrolls them (their `history_scroll`),
    // clamped to what there is.
    let recents = app.recent_searches.clone();
    let top = body.top() + 44.0;
    let row_h = 70.0;
    let full = top + recents.len() as f32 * row_h;
    let over = (full - body.bottom()).max(0.0);
    let dy = ui.input(|i| i.smooth_scroll_delta.y);
    if over > 0.0 && dy != 0.0 && ui.rect_contains_pointer(body) {
        app.search_ui.scroll = (app.search_ui.scroll - dy).clamp(0.0, over);
        ui.ctx().request_repaint();
    }
    let scroll = app.search_ui.scroll;
    let top = top - scroll;
    let clip = ui.clip_rect();
    let visible = clip.intersect(Rect::from_min_max(pos2(body.left(), top), body.right_bottom()));
    let mut remove = None;
    for (i, r) in recents.iter().enumerate() {
        let row = Rect::from_min_size(pos2(body.left() + pad, top + i as f32 * row_h), vec2(body.width() - pad * 2.0, 64.0));
        if row.bottom() < visible.top() - 70.0 || row.top() > visible.bottom() {
            continue;
        }
        let resp = widgets::named(ui.interact(row, ui.scope_id().with(("search-history", i)), Sense::click()), &r.title)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
        if h > 0.0 {
            ui.painter().rect_filled(row, 12.0, theme::with_alpha(theme::glass(0.07), a * (0.4 + 0.6 * h)));
        }
        let art = Rect::from_min_size(row.left_top() + vec2(8.0, 8.0), Vec2::splat(48.0));
        let radius = if r.round { 24.0 } else { 8.0 };
        match r.thumb.as_deref().filter(|u| !u.is_empty()) {
            Some(url) => {
                let thumbs = [crate::model::Thumb { url: url.to_owned(), width: 300, height: 300 }];
                widgets::paint_cover(ui, art, &thumbs, radius, 1.0);
            }
            None => {
                ui.painter().rect_filled(art, radius, theme::with_alpha(theme::glass(0.1), a));
            }
        }
        let tx = art.right() + 14.0;
        widgets::text_at(ui, pos2(tx, row.center().y - 17.0), &r.title, theme::semibold(15.0), theme::with_alpha(theme::text(), a), row.right() - tx - 44.0);
        widgets::text_at(ui, pos2(tx, row.center().y + 4.0), &r.subtitle, theme::regular(13.0), theme::with_alpha(theme::text_dim(), a), row.right() - tx - 44.0);
        // The ✕, their remove.
        let x_r = Rect::from_center_size(pos2(row.right() - 18.0, row.center().y), Vec2::splat(28.0));
        let x_resp = widgets::named(ui.interact(x_r, ui.scope_id().with(("search-history-remove", i)), Sense::click()), tr!("search-remove"))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        widgets::icon_at(ui, x_r.center(), icon::X, 15.0, theme::with_alpha(theme::text_dim(), a));
        if x_resp.clicked() {
            remove = Some(i);
        }
        if resp.clicked() {
            // A song plays with the overlay up, as a results row does; anything else
            // opens its page, and the overlay stands down for the destination.
            match &r.target {
                Some(crate::model::Target::Song(t)) => app.actions.push(Action::Open(Target::Song(t.clone()))),
                Some(t) => {
                    app.search_ui.close(true);
                    app.actions.push(Action::Open(t.clone()));
                }
                // A plain query row (their `type: "query"`): it re-runs the search,
                // the box taking the words back.
                None => {
                    app.search_text = r.query.clone();
                    app.search_ui.last_query = r.query.clone();
                    let q = r.query.trim().to_owned();
                    if q.chars().count() >= MIN_CHARS {
                        ask(app, &q);
                    }
                }
            }
        }
    }
    if let Some(i) = remove {
        app.recent_searches.remove(i);
    }
}

/// The results panel: the query's live answer as the search page's own rows — songs
/// (playable), then artists, albums and playlists as cards' rows.
fn results(app: &mut App, ui: &mut Ui, body: Rect, query: &str, a: f32, share: f32) {
    let pad = 14.0;
    let q = query.trim();
    // The overlay's own answers, kept apart from the page's: an overlay search over
    // the Search page must never swap the page's stored results out from under its
    // route. While the debounce is still running nothing but the filter rows: their
    // empty state waits for the answer, and the spinner is in the bar's icon slot.
    let addons = app.addons_scope();
    let answered = if addons {
        app.search_ui.overlay_addons.as_ref().map(|s| s.query == q).unwrap_or(false)
    } else {
        app.search_ui.overlay_search.as_ref().map(|r| r.query == q).unwrap_or(false)
    };
    if !answered {
// Below two characters there is nothing to ask and nothing to show (their
// `isSearchEmpty`); a pending debounce wins over re-asking (a reply for the
// old words must not send the new ones out early); a failed ask shows the
// empty state rather than re-asking forever; a lost one (a scope switch,
// say) asks again rather than sit blank.
        if q.chars().count() < MIN_CHARS || app.search_ui.waiting || app.search_ui.failed || app.search_ui.due.is_some() {
            return;
        }
        app.search_ui.waiting = true;
        ask(app, q);
        return;
    }
    let now = ui.input(|i| i.time);
    let rows = super::pages::Rows::new(app, now);
    let liked = app.liked.clone();
    let filter = app.search_ui.filter;

    // The rows the panel has: the type tabs pick the list, as theirs do (their
    // `filteredItems`), each list capped at what the panel can hold.
    let current = app.playing_song();
    let songs: Vec<Track> = if addons {
        app.search_ui.overlay_addons.as_ref().map(|s| s.tracks.iter().filter(|t| rows.shows(t)).cloned().collect()).unwrap_or_default()
    } else {
        app.search_ui.overlay_search.as_ref()
            .map(|r| match filter {
                Filter::Videos => r.videos.iter().filter(|t| rows.shows(t)).cloned().collect(),
                Filter::Songs | Filter::All => r.tracks.iter().filter(|t| rows.shows(t)).cloned().collect(),
                _ => Vec::new(),
            }).unwrap_or_default()
    };
    // Artists, albums, playlists: one row each, their card's artwork and a click that
    // opens the thing (their `onNavigateItem`).
    let cards: Vec<Card> = if addons {
        Vec::new()
    } else {
        app.search_ui.overlay_search.as_ref().map(|r| {
            match filter {
                Filter::Artists => r.artists.iter().cloned().collect::<Vec<_>>(),
                Filter::Albums => r.albums.iter().cloned().collect::<Vec<_>>(),
                Filter::Playlists => r.playlists.iter().cloned().collect::<Vec<_>>(),
                Filter::All => r.artists.iter().take(3).chain(r.albums.iter().take(3)).chain(r.playlists.iter().take(3)).cloned().collect(),
                _ => Vec::new(),
            }
        }).unwrap_or_default()
    };
    let empty = songs.is_empty() && cards.is_empty();
    if empty {
        widgets::text_at(ui, pos2(body.center().x, body.top() + body.height() / 2.0 - 12.0), tr!("nav-no-results"), theme::semibold(14.0), theme::with_alpha(theme::text(), a), body.width() - 40.0);
        widgets::text_at(ui, pos2(body.center().x, body.top() + body.height() / 2.0 + 10.0), tr!("search-try-another"), theme::regular(12.0), theme::with_alpha(theme::text_faint(), a), body.width() - 40.0);
        return;
    }

    // The list scrolls (their results list does): the wheel moves it, clamped.
    let row_h = 64.0 + 6.0;
    let all_rows = songs.len() + cards.len();
    let full = body.top() + 8.0 + all_rows as f32 * row_h;
    let over = (full - body.bottom() - 42.0).max(0.0);
    let dy = ui.input(|i| i.smooth_scroll_delta.y);
    if over > 0.0 && dy != 0.0 && ui.rect_contains_pointer(body) {
        app.search_ui.results_scroll = (app.search_ui.results_scroll - dy).clamp(0.0, over);
        ui.ctx().request_repaint();
    }
    let scroll = app.search_ui.results_scroll;
    let mut y = body.top() + 8.0 - scroll;
    let clip = ui.clip_rect();
    let max_bottom = clip.bottom() + 70.0;

    let mut clicked: Option<Action> = None;
    {
        let acts = &mut app.actions;
        for (i, t) in songs.iter().enumerate() {
            if y > max_bottom {
                break;
            }
            let row = Rect::from_min_size(pos2(body.left() + pad, y), vec2(body.width() - pad * 2.0, 64.0));
            let o = widgets::RowOpts { dur_w: widgets::list_dur_w(songs.iter()), ..rows.opts(&liked, t, None, true) };
            let mut sub = ui.new_child(egui::UiBuilder::new().max_rect(row));
            let resp = widgets::track_row(&mut sub, t, &o, acts);
            if widgets::row_activated(ui, &resp, false) {
                let pick = rows.transfer_pick;
                acts.push(if pick {
                    Action::TransferPick(t.clone())
                } else if current.is(&t.id) {
                    Action::TogglePlay
                } else if addons {
                    Action::Play(songs.clone(), i)
                } else {
                    Action::Radio(t.clone())
                });
                // What a result opened is what "Recent searches" remembers — from the
                // overlay as from the page, whatever page it flew over, every click.
                app.search_pending = true;
                app.overlay_click = true;
            }
            y += row_h;
        }
        for (i, c) in cards.iter().enumerate() {
            if y > max_bottom {
                break;
            }
            let row = Rect::from_min_size(pos2(body.left() + pad, y), vec2(body.width() - pad * 2.0, 64.0));
            card_row(ui, row, i, c, a, acts, &mut clicked);
            y += row_h;
        }
    }
    if let Some(a) = clicked.take() {
        // The destination opens on its own: the overlay stands down for it, as it
        // does for a history row's click.
        app.search_ui.close(true);
        app.search_pending = true;
        app.overlay_click = true;
        app.actions.push(a);
    }

    // The results the panel can't hold reach the Search page: their Show all, on the
    // fork's pill, closing the overlay onto the full view with the source kept.
    if full > body.bottom() - 42.0 {
        let w = 96.0;
        let r = Rect::from_min_size(pos2(body.right() - pad - w, body.bottom() - 38.0), vec2(w, 30.0));
        if widgets::pill_at(ui, r, "search-overlay", tr!("nav-show-all"), None, false).clicked() {
            let q = q.to_owned();
            app.search_ui.close(true);
            app.actions.push(Action::Go(Page::Search(q)));
        }
    }
    let _ = share;
}

/// A found artist, album or playlist: their 64 px result row — artwork, title, subtitle.
/// A click queues the open; the overlay stands down for it in the caller.
fn card_row(ui: &mut Ui, row: Rect, i: usize, c: &Card, a: f32, acts: &mut Vec<Action>, clicked: &mut Option<Action>) {
    let resp = widgets::named(ui.interact(row, ui.scope_id().with(("search-found", i)), Sense::click()), &c.title)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    if h > 0.0 {
        ui.painter().rect_filled(row, 12.0, theme::with_alpha(theme::glass(0.07), a * (0.4 + 0.6 * h)));
    }
    let art = Rect::from_min_size(row.left_top() + vec2(8.0, 8.0), Vec2::splat(48.0));
    let radius = if c.round { 24.0 } else { 8.0 };
    widgets::paint_cover(ui, art, &c.thumbs, radius, 1.0);
    let tx = art.right() + 14.0;
    widgets::text_at(ui, pos2(tx, row.center().y - 17.0), &c.title, theme::semibold(15.0), theme::with_alpha(theme::text(), a), row.right() - tx - 12.0);
    widgets::text_at(ui, pos2(tx, row.center().y + 4.0), &c.subtitle, theme::regular(13.0), theme::with_alpha(theme::text_dim(), a), row.right() - tx - 12.0);
    let _ = acts;
    if resp.clicked() {
        *clicked = Some(Action::Open(c.target.clone()));
    }
}

/// Their spinner: a stroked circle, its gap turning (the bar's own 17 px one, at the
/// icon's size while the debounce runs).
fn spinner(ui: &Ui, center: Pos2, radius: f32, color: Color32, a: f32) {
    let t = ui.input(|i| i.time) as f32 * 6.0;
    let points: Vec<Pos2> = (0..13).map(|i| {
        let ang = t + i as f32 * 0.42;
        center + vec2(ang.cos(), ang.sin()) * radius
    }).collect();
    ui.painter().add(egui::Shape::line(points, egui::Stroke::new(1.5, theme::with_alpha(color, a))));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(66));
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    /// Their own test, 1:1: the exchange keeps the outgoing rows under the incoming
    /// ones until the history has fully taken their place.
    #[test]
    fn list_reveal_preserves_content_until_history_takes_its_place() {
        for expansion in [0.05, 0.5, 1.0] {
            assert_eq!(results_share(expansion, expansion), 1.0);
            assert_eq!(results_share(expansion, 0.0), 0.0);
            assert_eq!(results_share(expansion, expansion * 0.5), 0.5);
        }
        assert_eq!(results_share(0.0, 0.0), 0.0);
        for share in [0.0, 0.2, 0.4, 0.5, 0.75, 1.0] {
            assert!((layer_weight(share) + layer_weight(1.0 - share) - 1.0).abs() < 0.00001);
        }
    }

    /// Their bar geometry: the 660 cap and the window's insets.
    #[test]
    fn search_matches_the_desktop_insets_and_width_cap() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0));
        let bar = bar_rect(screen, 64.0);
        assert_eq!(bar.height(), BAR_H);
        assert_eq!(bar.width(), BAR_MAX_W);
        // Narrow: the 72 px margin wins over the cap.
        let narrow = Rect::from_min_size(Pos2::ZERO, vec2(640.0, 800.0));
        assert!(bar_rect(narrow, 64.0).width() < BAR_MAX_W);
        assert!(bar_rect(narrow, 64.0).width() > 180.0);
    }

    /// The flight's spring lands at 1 without overshoot (theirs is critically damped:
    /// the bar never swells past the button it came from), leaves fast and settles —
    /// ~96 % at 200 ms, 99.6 % at 300 ms, as theirs does.
    #[test]
    fn the_flight_lands_without_overshooting() {
        let at = |ms: f64| Flight { on: true, from: 0.0, t0: 0.0 }.val(ms / 1000.0);
        assert_eq!(at(0.0), 0.0);
        assert!((at(10_000.0) - 1.0).abs() < 0.0001);
        for ms in [50.0, 100.0, 200.0, 400.0, 700.0] {
            let v = at(ms);
            assert!((0.0..=1.0001).contains(&v), "spring at {ms}ms: {v}");
        }
        assert!(at(200.0) > 0.9, "200 ms: {}", at(200.0));
        assert!(at(300.0) > 0.99, "300 ms: {}", at(300.0));
    }
}
