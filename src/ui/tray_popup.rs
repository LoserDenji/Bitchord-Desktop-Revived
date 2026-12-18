//! The tray's glass popup player — the original's `tray.html` (BitChord-PC
//! `desktop/src/tray.ts`), in the fork's own drawing: a 268 px card in a window of
//! its own, kept above the others, that opens from a right-click on the tray icon
//! (a left-click on macOS, where it stands in for the menu). The artwork, the title
//! and the artist line each open what they name in the main window; the menu rows
//! do what the original's do — Like, Add to playlist (the playlists as a second
//! view), Start radio, Mute, Open, Quit.
//!
//! It goes away on a click outside or a lost focus — after the original's 140 ms
//! guard, so the opening click's own focus change doesn't take it right back down —
//! and on Esc, from the playlists view back to the menu first, the original's own
//! Escape rule.

use std::time::Duration;

use egui::{Align2, Color32, Pos2, Rect, Sense, Ui, Vec2, ViewportBuilder, ViewportId, pos2, vec2};

use super::widgets::{self, icon_at, named};
use super::{Action, App, Repeat};
use crate::model::{Card, Target};
use crate::theme::{self, icon};
use crate::tray::{self, State, POPUP_WIDTH};

/// The card's corners, the original's 16 px on a 268 px card.
const RADIUS: f32 = 16.0;
/// The header's art: 42 px square, its own 8 px corners.
const ART: f32 = 42.0;
const ART_RADIUS: f32 = 8.0;
/// The transport's small buttons and the play one, as the original sizes them.
const BTN: f32 = 30.0;
const PLAY: f32 = 36.0;
/// The menu rows, and the playlists list, which scrolls past seven rows.
const ROW: f32 = 32.0;
const LIST_ROWS: f32 = 7.0;
/// The eq bars' heights at rest, the original's paused 0.38 / 0.74 / 0.5, and the
/// per-bar periods it animates them on (520 / 650 / 780 ms).
const EQ_REST: [f32; 3] = [0.38, 0.74, 0.5];
const EQ_PERIODS: [f64; 3] = [0.52, 0.65, 0.78];
/// The blurred cover's reach under the header, and its share of it (the original's
/// 0.42 opacity glow, masked away over the lower half).
const GLOW_HEIGHT: f32 = 112.0;
const GLOW_OPACITY: f32 = 0.42;
/// Losing focus puts the popup away — but only once the click that opened it has had
/// its moment (the original's 140 ms guard).
const BLUR_GUARD: Duration = Duration::from_millis(140);
/// The menu view's height; the playlist view grows by its list.
const MENU_HEIGHT: f32 = 296.0;

/// What a drawn popup asks the app to do, collected while drawing and applied after —
/// the `actions` idiom, kept local because the popup runs outside the main window's
/// own action pass.
enum Intent {
    TogglePlay,
    Prev,
    Next,
    Shuffle,
    CycleRepeat,
    Like,
    Playlists,
    Radio,
    Mute,
    Open,
    OpenSong,
    OpenArtist,
    /// Add the playing song to a playlist of the app's own library.
    AddToPlaylist(String),
    Quit,
}

/// The popup's session state, living in `App` but drawn in its own viewport, like
/// the recognize card. `tray_popup_open` (on `App` itself) says whether it's up, so
/// the integration pass can read that without borrowing this.
#[derive(Default)]
pub(super) struct Popup {
    /// Where the tray icon sat, physical px as the click carried it: the popup's
    /// anchor while it's up, scaled to points when it's drawn. None once the icon
    /// had no rectangle to give.
    anchor: Option<(Pos2, Vec2)>,
    /// When it was last opened, for the blur guard.
    shown_at: Option<std::time::Instant>,
    /// The playlists view is up (Add to playlist was picked): the menu's own second
    /// view in the original.
    playlists: bool,
    /// The one playlist a click is adding to now, its title (the row it names).
    adding: Option<String>,
}

impl Popup {
    /// The tray icon's right-click (left on macOS): show it, or put it away if it's
    /// already up — the original's `toggleTrayPopup`. `at` is where the icon sits,
    /// physical px, when the click carried a rectangle.
    pub(super) fn toggle(&mut self, at: Option<(Pos2, Vec2)>) {
        self.anchor = at;
        self.shown_at = Some(std::time::Instant::now());
        self.playlists = false;
        self.adding = None;
    }

    /// Back to the menu view: the playlists view's Back button and Esc.
    pub(super) fn show_menu(&mut self) {
        self.playlists = false;
        self.adding = None;
    }
}

/// The popup, once a ui pass, while it's open: its own viewport over the others,
/// reading the state `tray_window` stashed (`App::tray_popup_state`). Drawn here and
/// not in the logic pass because a viewport drawn from the logic pass can reach
/// eframe through its unguarded `new_events` path, where the popup's window is
/// never made and the callback egui expects is silently never called — the panic
/// this once shipped with, on Windows with the window hidden to the tray.
pub(super) fn show(app: &mut App, ctx: &egui::Context) {
    let state = std::mem::take(&mut app.tray_popup_state);
    let ppp = ctx.pixels_per_point();
    let work = crate::fullscreen::work_area()
        .map(|r| Rect::from_min_max((r.min.to_vec2() / ppp).to_pos2(), (r.max.to_vec2() / ppp).to_pos2()))
        .or_else(|| ctx.input(|i| i.viewport().monitor_size).map(|s| Rect::from_min_size(Pos2::ZERO, s)))
        .unwrap_or_else(|| ctx.input(|i| i.viewport().inner_rect.unwrap_or(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0)))));
    // The playlists view is taller than the menu (its list scrolls past seven rows):
    // the original's height follows its content, clamped the way its own resize was.
    let height = if app.tray_popup.playlists { 40.0 + LIST_ROWS * ROW + 64.0 } else { MENU_HEIGHT };
    let size = vec2(POPUP_WIDTH, height);
    // The icon's rectangle arrived in physical px; the work area is in points.
    let anchor = app.tray_popup.anchor.map(|(at, s)| (egui::pos2(at.x / ppp, at.y / ppp), egui::vec2(s.x / ppp, s.y / ppp)));
    let bounds = tray::popup_bounds(anchor, work, size);

    let builder = ViewportBuilder::default()
        .with_resizable(false)
        .with_decorations(false)
        .with_always_on_top()
        .with_taskbar(false)
        // The card's own corners show through.
        .with_transparent(true)
        // Not active: the opening click is the tray icon's, and the popup shouldn't
        // take the keyboard from whatever had it (the original's popup focused itself;
        // here the menu is drawn, not keyboard-driven, and the main window keeps its
        // own shortcuts).
        .with_active(false)
        .with_position(bounds.min)
        .with_inner_size(bounds.size());

    // While the main window sits hidden in the tray, eframe doesn't run its passes
    // on their own: ask for them, the way the recognize card does.
    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);

    if app.tray_popup_open {
        ctx.show_viewport_immediate(ViewportId::from_hash_of("tray-popup"), builder, |ui, _| {
            let mut open = true;
            let mut intents = Vec::new();
            draw(app, ui, &state, bounds, &mut open, &mut intents);
            apply(app, ctx, intents);
            if !open {
                app.tray_popup_open = false;
                app.tray_popup.anchor = None;
                app.tray_popup.shown_at = None;
            }
        });
    }
    // While it plays, the eq bars keep turning.
    if state.playing {
        ctx.request_repaint_after(Duration::from_millis(33));
    }
}

/// The card, and what it asks for, into `open` (false closes it) and `intents`.
fn draw(app: &mut App, ui: &mut Ui, state: &State, bounds: Rect, open: &mut bool, intents: &mut Vec<Intent>) {
    let ctx = ui.ctx().clone();
    let guard_over = app.tray_popup.shown_at.is_some_and(|at| at.elapsed() >= BLUR_GUARD);

    // Esc: back out of the playlists view, or away entirely — the original's rule.
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        if app.tray_popup.playlists {
            app.tray_popup.show_menu();
        } else {
            *open = false;
            return;
        }
    }
    // Losing focus puts it away, once the opening click's own focus change is through
    // (the 140 ms guard); a click somewhere else is the same thing.
    let blurred = ui.input(|i| i.viewport().focused == Some(false));
    let clicked_outside = !ui.rect_contains_pointer(ui.max_rect());
    if (blurred && guard_over) || clicked_outside {
        *open = false;
        return;
    }
    if !guard_over {
        // The guard's own window: the focus change of the opening click may still land.
        ctx.request_repaint_after(BLUR_GUARD);
    }
    // Hidden but still drawn (the main window's pass ran with it away): the viewport
    // itself closes, the way the app's own window does.
    if ui.input(|i| i.viewport().close_requested()) {
        *open = false;
        return;
    }

    let card = Rect::from_min_size(ui.max_rect().min, bounds.size());
    paint_card(app, ui, card, state, intents, open);
}

/// The card's whole surface: the glow, the header, the transport, and the menu rows
/// (or the playlists view).
fn paint_card(app: &mut App, ui: &mut Ui, card: Rect, state: &State, intents: &mut Vec<Intent>, open: &mut bool) {
    // The card's base under the glass, the original's #18181c — the fork's own dark
    // surface rather than a hex the theme would drift from.
    ui.painter().rect_filled(card, RADIUS, theme::bg());
    if let Some(art) = &state.art {
        glow(ui, card, art);
    }
    // The glass rim and the original's inset top hairline, a light line over it.
    ui.painter().rect_stroke(card, RADIUS, egui::Stroke::new(1.0, theme::glass(0.14)), egui::StrokeKind::Inside);
    ui.painter().rect_stroke(card, RADIUS, egui::Stroke::new(0.5, theme::glass(0.22)), egui::StrokeKind::Inside);

    // Header: art, title/artist, eq bars.
    let pad = 12.0;
    let header_rect = Rect::from_min_size(pos2(card.min.x + pad, card.min.y + pad), vec2(card.width() - 2.0 * pad, ART));
    header(ui, header_rect, state, intents);

    // Transport under the header, then the divider.
    let transport = Rect::from_min_size(pos2(card.min.x + 14.0, header_rect.max.y + 4.0), vec2(card.width() - 28.0, PLAY + 6.0));
    transport_row(ui, transport, state, intents);

    let div = Rect::from_min_size(pos2(card.min.x + 10.0, transport.max.y + 5.0), vec2(card.width() - 20.0, 1.0));
    ui.painter().rect_filled(div, 0.0, theme::glass(0.09));

    let below = Rect::from_min_size(pos2(card.min.x, div.max.y + 1.0), vec2(card.width(), card.max.y - div.max.y - 5.0));
    if app.tray_popup.playlists {
        playlists_view(app, ui, below, intents);
    } else {
        menu_rows(app, ui, below, state, intents, open);
    }
}

/// The blurred cover behind the header — the original's glow: the (already blurred)
/// artwork stretched past the card's top, held to the upper half, fading into the
/// card's own surface below it.
fn glow(ui: &Ui, card: Rect, art: &crate::art::Art) {
    let glow = Rect::from_min_size(card.min, vec2(card.width(), GLOW_HEIGHT.min(card.height() / 2.0)));
    let image = egui::ColorImage::from_rgba_unmultiplied([crate::art::SIZE as usize; 2], &art.rgba);
    // One texture for the art, shared by the glow and the header's square. The popup
    // is short-lived; its viewport's memory goes with it when it closes.
    let tex = ui.ctx().load_texture("tray-art", image, egui::TextureOptions::LINEAR);
    // Stretched 25 % past the card on either side, the original's scale(1.25), and
    // faded toward the surface over the glow's lower half.
    let wide = glow.expand(0.125 * glow.width());
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let mut mesh = egui::Mesh::with_texture(tex.id());
    // The gradient's two rows: full-strength at the top, gone by the glow's bottom.
    mesh.add_rect_with_uv(Rect::from_min_max(wide.min, pos2(wide.max.x, glow.center().y)), uv, Color32::WHITE.gamma_multiply(GLOW_OPACITY));
    mesh.add_rect_with_uv(Rect::from_min_max(pos2(wide.min.x, glow.center().y), pos2(wide.max.x, glow.max.y)), uv, Color32::TRANSPARENT);
    // Only the card's shape shows: the stretch past its sides lands inside the
    // card's own clip rect, which the painter already clips to.
    ui.painter().add(egui::Shape::Mesh(std::sync::Arc::new(mesh)));
}

/// The header: the art (a click opens the song), the title and the artist line
/// (clicks open the song and its artist), and the eq bars while a song is loaded.
fn header(ui: &mut Ui, rect: Rect, state: &State, intents: &mut Vec<Intent>) {
    let art_rect = Rect::from_min_size(rect.min, vec2(ART, ART));
    if state.art.is_some() {
        let t = state.art.as_ref().unwrap();
        let image = egui::ColorImage::from_rgba_unmultiplied([crate::art::SIZE as usize; 2], &t.rgba);
        let tex = ui.ctx().load_texture("tray-art", image, egui::TextureOptions::LINEAR);
        // The 42 px square of the blurred art, painted to fit.
        egui::Image::from_texture(&tex).fit_to_exact_size(vec2(ART, ART)).paint_at(ui, art_rect);
    } else {
        ui.painter().rect_filled(art_rect, ART_RADIUS, theme::glass(0.08));
        icon_at(ui, art_rect.center(), icon::MUSIC, 18.0, theme::text_faint());
    }
    ui.painter().rect_stroke(art_rect, ART_RADIUS, egui::Stroke::new(0.5, theme::glass(0.18)), egui::StrokeKind::Inside);
    if state.has_track {
        let r = named(ui.interact(art_rect, egui::Id::unique("tray-art"), Sense::click()), "tray-art").on_hover_cursor(egui::CursorIcon::PointingHand);
        if r.clicked() {
            intents.push(Intent::OpenSong);
        }
        r.on_hover_text(tr!("ui-song"));
    }

    // Title and artist, truncated to what fits left of the eq bars.
    let text_x = art_rect.max.x + 10.0;
    let text_w = rect.max.x - text_x - 20.0;
    let title = state.title.clone().unwrap_or_else(|| "BitChord".to_owned());
    let artist = state.artist.clone().unwrap_or_else(|| tr!("player-nothing-playing").to_owned());
    let title_rect = widgets::text_at(ui, pos2(text_x, rect.min.y + 2.0), &title, theme::semibold(13.5), theme::text(), text_w);
    if state.has_track && state.title.is_some() {
        let r = named(ui.interact(title_rect, egui::Id::unique("tray-title"), Sense::click()), "tray-title").on_hover_cursor(egui::CursorIcon::PointingHand);
        if r.clicked() {
            intents.push(Intent::OpenSong);
        }
    }
    let artist_rect = widgets::text_at(ui, pos2(text_x, title_rect.max.y + 1.0), &artist, theme::regular(12.0), theme::text_dim(), text_w);
    if state.has_track && state.artist.is_some() {
        let r = named(ui.interact(artist_rect, egui::Id::unique("tray-artist"), Sense::click()), "tray-artist").on_hover_cursor(egui::CursorIcon::PointingHand);
        if r.clicked() {
            intents.push(Intent::OpenArtist);
        }
    }

    // The eq bars, while a track is loaded: turning while it plays, at rest paused.
    if state.has_track {
        let phase = ui.input(|i| i.time);
        let bar_w = 3.0;
        let gap = 2.0;
        let height = 14.0;
        let base = pos2(rect.max.x - 2.0 * (bar_w + gap) - 2.0, rect.center().y + height / 2.0);
        for (i, period) in EQ_PERIODS.iter().enumerate() {
            let at = base + vec2(i as f32 * (bar_w + gap), 0.0);
            let k = if state.playing {
                // Each bar eases between its rest and its top on its own period, out
                // of phase with the others — the original's eq-bar-1/2/3.
                let a = (phase % period / period) as f32;
                a * a * (3.0 - 2.0 * a)
            } else {
                0.0
            };
            let h = height * (EQ_REST[i] + (1.0 - EQ_REST[i]) * k);
            let color = if state.playing { theme::text() } else { theme::text_dim().gamma_multiply(0.42) };
            let r = Rect::from_min_size(pos2(at.x, base.y - h), vec2(bar_w, h));
            ui.painter().rect_filled(r, bar_w / 2.0, color);
        }
    }
}

/// The transport: shuffle, previous, play, next, repeat — the original's row, with
/// the toggles wearing the accent while they're on.
fn transport_row(ui: &mut Ui, rect: Rect, state: &State, intents: &mut Vec<Intent>) {
    let centres = [
        pos2(rect.min.x + BTN / 2.0 + 4.0, rect.center().y),
        pos2(rect.min.x + rect.width() * 0.28, rect.center().y),
        rect.center(),
        pos2(rect.max.x - rect.width() * 0.28, rect.center().y),
        pos2(rect.max.x - BTN / 2.0 - 4.0, rect.center().y),
    ];
    // Shuffle.
    icon_button(ui, centres[0], icon::SHUFFLE, BTN, state.shuffle, state.has_track, tr!("ui-shuffle"), intents, Intent::Shuffle);
    // Previous.
    icon_button(ui, centres[1], icon::SKIP_BACK, BTN, false, state.has_track, tr!("ui-previous"), intents, Intent::Prev);
    // Play or pause, the bigger one.
    let glyph = if state.playing { icon::PAUSE } else { icon::PLAY };
    let label = if state.playing { tr!("ui-pause") } else { tr!("ui-play") };
    icon_button(ui, centres[2], glyph, PLAY, false, state.has_track, label, intents, Intent::TogglePlay);
    // Next.
    icon_button(ui, centres[3], icon::SKIP_FORWARD, BTN, false, state.has_next, tr!("ui-next"), intents, Intent::Next);
    // Repeat: the glyph itself says which mode, the original swapping in the "1".
    let on = state.repeat != tray::Repeat::Off;
    let glyph = if state.repeat == tray::Repeat::One { icon::REPEAT_1 } else { icon::REPEAT };
    icon_button(ui, centres[4], glyph, BTN, on, state.has_track, tr!("ui-repeat"), intents, Intent::CycleRepeat);
}

/// The menu rows: Like, Add to playlist, Start radio, Mute, Open, Quit.
fn menu_rows(app: &mut App, ui: &mut Ui, rect: Rect, state: &State, intents: &mut Vec<Intent>, open: &mut bool) {
    let accent = app.accent_color();
    let mut at = rect.min;

    // Like (Unlike once it is), enabled while the song can be rated.
    let liked = state.liked;
    let label = if liked { tr!("ui-unlike") } else { tr!("ui-like") };
    menu_row(ui, at, rect.width(), icon::HEART, if liked { accent } else { theme::text_dim() }, label, state.can_rate, intents, Intent::Like);

    at.y += ROW;
    // Add to playlist: the second view, as in the original.
    menu_row(ui, at, rect.width(), icon::LIST_MUSIC, theme::text_dim(), tr!("ui-add-playlist"), state.can_rate, intents, Intent::Playlists);

    at.y += ROW;
    // Start radio: its glyph wears the accent while a radio is playing.
    let radio_color = if state.radio_active { accent } else { theme::text_dim() };
    menu_row(ui, at, rect.width(), icon::RADIO, radio_color, tr!("player-start-radio"), state.can_radio, intents, Intent::Radio);

    at.y += ROW;
    // Mute (Unmute while it is).
    let muted = state.muted;
    let label = if muted { tr!("ui-unmute") } else { tr!("ui-mute") };
    let glyph = if muted { icon::VOLUME_X } else { icon::VOLUME_2 };
    menu_row(ui, at, rect.width(), glyph, if muted { accent } else { theme::text_dim() }, label, true, intents, Intent::Mute);

    at.y += ROW;
    // Open BitChord — Minimize to tray while it's up, the original's either/or.
    menu_row(ui, at, rect.width(), icon::HOUSE, theme::text_dim(), tr!("window-tray-show"), true, intents, Intent::Open);

    // The separator, then Quit.
    let sep = Rect::from_min_size(pos2(at.x + 4.0, at.y + 3.0), vec2(rect.width() - 8.0, 1.0));
    ui.painter().rect_filled(sep, 0.0, theme::glass(0.09));
    at.y += 9.0;
    let quit_rect = Rect::from_min_size(at, vec2(rect.width(), ROW));
    let r = named(ui.interact(quit_rect, egui::Id::unique("tray-quit"), Sense::click()), "tray-quit").on_hover_cursor(egui::CursorIcon::PointingHand);
    if r.hovered() {
        ui.painter().rect_filled(quit_rect.shrink2(vec2(6.0, 0.0)), 8.0, Color32::from_rgba_premultiplied(41, 16, 16, 41));
    }
    icon_at(ui, pos2(quit_rect.min.x + 16.0, quit_rect.center().y), icon::TRASH_2, 15.0, if r.hovered() { Color32::from_rgb(255, 105, 97) } else { theme::text_dim() });
    ui.painter().text(pos2(quit_rect.min.x + 38.0, quit_rect.center().y), Align2::LEFT_CENTER, tr!("window-quit"), theme::semibold(13.0), theme::text());
    if r.clicked() {
        intents.push(Intent::Quit);
        *open = false;
    }
}

/// A menu row: the glyph on the left, the label, disabled when `enabled` is false.
fn menu_row(ui: &mut Ui, at: Pos2, width: f32, glyph: char, glyph_color: Color32, label: &str, enabled: bool, intents: &mut Vec<Intent>, intent: Intent) {
    let rect = Rect::from_min_size(at, vec2(width, ROW));
    let r = named(ui.interact(rect, egui::Id::unique(("tray-row", glyph, at.y as i32)), Sense::click()), "tray-row").on_hover_cursor(egui::CursorIcon::PointingHand);
    if r.hovered() && enabled {
        ui.painter().rect_filled(rect.shrink2(vec2(6.0, 0.0)), 8.0, theme::glass(0.10));
    }
    icon_at(ui, pos2(rect.min.x + 16.0, rect.center().y), glyph, 15.0, if enabled { glyph_color } else { theme::text_faint() });
    ui.painter().text(pos2(rect.min.x + 38.0, rect.center().y), Align2::LEFT_CENTER, label, theme::semibold(13.0), if enabled { theme::text() } else { theme::text_faint() });
    if r.clicked() && enabled {
        intents.push(intent);
    }
}

/// The playlists view: the header with its Back button, and the app's own playlists
/// as rows (the original's second view, fed by its page RPC — here the library is
/// already in the app, the sidebar's own list).
fn playlists_view(app: &mut App, ui: &mut Ui, rect: Rect, intents: &mut Vec<Intent>) {
    // The header: Back, and the view's title.
    let header = Rect::from_min_size(rect.min, vec2(rect.width(), 40.0));
    let back = Rect::from_min_size(pos2(header.min.x + 8.0, header.center().y - 13.0), vec2(26.0, 26.0));
    let r = named(ui.interact(back, egui::Id::unique("tray-pl-back"), Sense::click()), "tray-pl-back").on_hover_cursor(egui::CursorIcon::PointingHand);
    if r.hovered() {
        ui.painter().rect_filled(back, 13.0, theme::glass(0.10));
    }
    icon_at(ui, back.center(), icon::CHEVRON_LEFT, 16.0, if r.hovered() { theme::text() } else { theme::text_dim() });
    if r.clicked() {
        app.tray_popup.show_menu();
    }
    ui.painter().text(pos2(back.max.x + 6.0, header.center().y), Align2::LEFT_CENTER, tr!("ui-add-playlist"), theme::semibold(13.5), theme::text());
    let line = Rect::from_min_size(pos2(header.min.x, header.max.y - 1.0), vec2(header.width(), 1.0));
    ui.painter().rect_filled(line, 0.0, theme::glass(0.09));

    // The library's own playlists (the sidebar's), in the sidebar's own order.
    let cards = app.library.as_ref().map(|l| l.playlists.clone()).unwrap_or_default();
    let order = super::collections::pinned_first(&app.pinned, &cards, 0..cards.len());
    let mine: Vec<Card> = order.into_iter().map(|i| cards[i].clone()).into_iter().filter(|c| matches!(&c.target, Target::Playlist(id) if id.starts_with("PL"))).collect();
    let list = Rect::from_min_size(pos2(rect.min.x, header.max.y), vec2(rect.width(), rect.max.y - header.max.y));
    if mine.is_empty() {
        ui.painter().text(list.center(), Align2::CENTER_CENTER, tr!("nav-no-results"), theme::regular(12.0), theme::text_dim());
    }
    let mut y = 5.0;
    for c in &mine {
        let row = Rect::from_min_size(pos2(list.min.x + 6.0, list.min.y + y), vec2(list.width() - 12.0, ROW));
        let r = named(ui.interact(row, egui::Id::unique(("tray-pl", c.title.as_str())), Sense::click()), "tray-pl-row").on_hover_cursor(egui::CursorIcon::PointingHand);
        if r.hovered() {
            ui.painter().rect_filled(row, 8.0, theme::glass(0.10));
        }
        icon_at(ui, pos2(row.min.x + 12.0, row.center().y), icon::LIST_MUSIC, 15.0, theme::text_dim());
        widgets::text_at(ui, pos2(row.min.x + 34.0, row.center().y), &c.title, theme::regular(13.0), theme::text(), row.width() - 56.0);
        // The row being added to says so, the original's "Adding…" status.
        if app.tray_popup.adding.as_deref() == Some(c.title.as_str()) {
            ui.painter().text(pos2(row.max.x - 14.0, row.center().y), Align2::RIGHT_CENTER, tr!("ui-loading"), theme::semibold(11.0), app.accent_color());
        }
        if r.clicked() {
            if let Target::Playlist(id) = &c.target {
                app.tray_popup.adding = Some(c.title.clone());
                intents.push(Intent::AddToPlaylist(id.clone()));
            }
        }
        y += ROW + 1.0;
    }
}

/// A small round button: the glyph centred, the hover fill, the disabled dim, the
/// accent while the toggle it stands for is on.
fn icon_button(ui: &mut Ui, centre: Pos2, glyph: char, size: f32, on: bool, enabled: bool, label: &str, intents: &mut Vec<Intent>, intent: Intent) {
    let rect = Rect::from_center_size(centre, vec2(size, size));
    let r = named(ui.interact(rect, egui::Id::unique(("tray-btn", glyph, centre.x as i32)), Sense::click()), label)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if r.hovered() && enabled {
        ui.painter().rect_filled(rect, size / 2.0, theme::glass(0.10));
    }
    let color = if !enabled {
        theme::text_faint().gamma_multiply(0.32 / 0.55)
    } else if on {
        theme::text()
    } else {
        theme::text_dim()
    };
    icon_at(ui, centre, glyph, size * 0.6, color);
    if r.clicked() && enabled {
        intents.push(intent);
    }
}

/// What the drawn popup asked for, run against the app. Kept in `apply` (not in the
/// row's own closure) so the drawing never holds the borrow the running needs.
fn apply(app: &mut App, ctx: &egui::Context, intents: Vec<Intent>) {
    for intent in intents {
        match intent {
            Intent::TogglePlay => {
                let playing = app.playing();
                let _ = app.toggle_from(playing);
            }
            Intent::Prev => app.prev(),
            Intent::Next => app.next(),
            Intent::Shuffle => app.shuffle_toggle(),
            Intent::CycleRepeat => app.queue.repeat = match app.queue.repeat {
                Repeat::Off => Repeat::All,
                Repeat::All => Repeat::One,
                Repeat::One => Repeat::Off,
            },
            Intent::Like => {
                let Some(t) = app.playing_track().cloned() else { continue };
                let like = !app.song_is_liked(&t.id);
                app.actions.push(Action::Like(t, like));
            }
            Intent::Playlists => {
                app.tray_popup.playlists = true;
            }
            Intent::Radio => {
                let Some(t) = app.playing_track().cloned() else { continue };
                app.actions.push(Action::Radio(t));
            }
            Intent::Mute => super::shell::toggle_mute(app, ctx),
            Intent::Open => app.bring_back(ctx, false),
            Intent::OpenSong => open_song(app, ctx),
            Intent::OpenArtist => open_artist(app, ctx),
            Intent::AddToPlaylist(id) => {
                let Some(t) = app.playing_track().cloned() else { continue };
                app.backend.request(crate::backend::Req::AddToPlaylist { playlist_id: id, tracks: vec![t], duplicates: crate::ytm::Duplicates::Ask });
            }
            Intent::Quit => app.quit(ctx),
        }
    }
}

/// The song's own place: the queue's row for it opens its album (the original's
/// `openSong` resolves the song's album; the fork's song rows open the song's album
/// when there is one, and Now playing over it when there isn't).
fn open_song(app: &mut App, ctx: &egui::Context) {
    let Some(t) = app.playing_track().cloned() else { return };
    if let Some(album) = t.album.clone().filter(|a| a.id.is_some()) {
        app.go(super::Page::Album(album.id.unwrap_or_default()));
    } else {
        app.np_open = true;
    }
    app.bring_back(ctx, false);
}

/// The artist's page, the song's first artist.
fn open_artist(app: &mut App, ctx: &egui::Context) {
    let Some(t) = app.playing_track().cloned() else { return };
    let Some(first) = t.artists.first().cloned() else { return };
    let Some(id) = first.id.clone() else { return };
    app.go(super::Page::Artist(id));
    app.bring_back(ctx, false);
}
