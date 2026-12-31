//! BitChord's dock as the app's sidebar: the Android app's GlassNavBar — the
//! FloatingTabBar it vendors, and the glass selection pill that travels between
//! its tabs — stood on its side. The bar's line becomes the window's left
//! edge: the tabs stack vertically in one floating pill that holds Search,
//! Home and the page being looked at, and every other destination stays
//! folded away until the pointer is over it, where the pill unfolds down its
//! own line — never sideways, and with no labels; a docked item is its glyph
//! or its cover, and says itself in its tooltip — and the hidden items come
//! in as theirs do, fading in through a blur (the 12 pt radius their tab
//! glyphs enter under, emulated here as a smear: egui cannot re-filter what
//! it has painted). Settings and the update's badge answer from the dock's
//! own notch at the window's bottom left — the window buttons' notch at the
//! top left, where the page history rides, mirrored — while the selection
//! pill lifts, squashes with its acceleration and sheds its glass into a flat
//! fill on landing, on the exact springs liquid_glass_easy tuned for them
//! (4.3.4).
//!
//! Said here rather than hidden in the code, the divergences their bar doesn't
//! have: the fold is a hover, not a scroll (a desktop dock is pointed at, not
//! scrolled over); the always-visible set is Search and Home beside the active
//! page, where theirs is the selected tab alone with Search a circle of its
//! own; and the pinned playlists join as covers, with the active artist's,
//! album's or playlist's cover beside them when the page isn't already pinned
//! there — theirs docks no covers at all. The lifted pill's lens, which
//! refracts the bar's own glass there, is the nearest read here: a lighter
//! fill, a rim and a contact shadow, all shed on landing exactly as theirs
//! are. Their cover's own play button (the sidebar's rows carry it, #633) is
//! a double click here instead: a docked cover is a destination first, and a
//! 36 pt cover has no middle clear of its rim to spare for it. And the foot
//! notch, like the history's, is the fork's own — their bar carries no
//! settings of its own.

use egui::{Color32, Rect, Sense, Ui, Vec2, pos2, vec2};

use super::glass;
use super::glyphs;
use super::row_drag;
use super::titlebar;
use super::widgets::{self, named, paint_cover};
use super::{Action, App, LibTab, Page};
use crate::model::Target;
use crate::theme::{self, icon};
use super::shell::{self, NavLook};

// ------------------------------------------------------------------ metrics

/// One item's cell, the 48 dp row their bar carries its 28 dp glyph in (dp read
/// as points, 1:1). The pill's width is the same: a cell stood on end, folded
/// and unfolded alike — the dock grows down its own line only, never sideways,
/// and what an item is says its tooltip.
const ROW: f32 = 48.0;
/// The pill's content padding, their `tabBarContentPadding`.
const INSET: f32 = 4.0;
/// Their `componentSpacing`: the clearance between the pages, the covers and
/// the foot — the standalone's own.
const GAP: f32 = 8.0;
/// Outer dock pill width (concentric inside the 76 pt gutter: 10 pt margin each side).
const PILL_W: f32 = ROW + 2.0 * INSET;
/// Inner selection/hover circle size (44 pt inside 56 pt pill = 6 pt uniform margin all around).
const ITEM_PILL: f32 = 44.0;
/// Subtle lift expansion while the selection pill travels — stays strictly inside the dock.
const GROW: f32 = 2.0;
/// The radius their tab glyphs' enter runs at: the smear's reach, in points.
const ENTER_BLUR: f32 = 12.0;
/// A cover's size, cleanly nested inside the 44 pt selection circle.
const COVER: f32 = 34.0;
/// The fold's spring: critically damped for a silky-smooth unfold without snapping.
const FOLD_STIFF: f32 = 380.0;
const FOLD_DAMP: f32 = 39.0;
/// The selected glyph's subtle swell.
const SWELL: f32 = 1.06;
const SWELL_STIFF: f32 = 320.0;
const SWELL_DAMP: f32 = 26.0;

// ------------------------------------------------------------------ springs

/// One damped spring, stepped a frame at a time in their 1/240 s substeps, so
/// a long frame cannot blow it up.
#[derive(Clone, Copy)]
struct Spring {
    pos: f32,
    vel: f32,
    last: Option<f64>,
}

impl Spring {
    const SETTLED: Self = Self { pos: 0.0, vel: 0.0, last: None };

    /// One frame towards `target`. Returns whether anything still has travel
    /// in it, so the caller knows to ask for another. A long absence between
    /// calls — a spring resting while nothing steps it — is clamped away, so
    /// the next move doesn't pay the whole gap in one frame.
    fn step(&mut self, target: f32, now: f64, stiffness: f32, damping: f32) -> bool {
        let dt = (now - self.last.unwrap_or(now)).clamp(0.0, 0.05);
        self.last = Some(now);
        let (mut x, mut v) = (f64::from(self.pos), f64::from(self.vel));
        let mut t = dt;
        while t > 0.0 {
            let h = if t > 1.0 / 240.0 { 1.0 / 240.0 } else { t };
            let accel = -f64::from(stiffness) * (x - f64::from(target)) - f64::from(damping) * v;
            v += accel * h;
            x += v * h;
            t -= h;
        }
        self.pos = x as f32;
        self.vel = v as f32;
        let active = (self.pos - target).abs() > 0.001 || self.vel.abs() > 0.01;
        if !active {
            self.pos = target;
            self.vel = 0.0;
            self.last = None;
        }
        active
    }

    /// Advance by an explicit display-locked `dt` (seconds, e.g. `stable_dt`),
    /// eliminating frame-to-frame vblank timestamp jitter and first-frame hitch.
    fn step_dt(&mut self, target: f32, dt: f32, stiffness: f32, damping: f32) -> bool {
        let (mut x, mut v) = (f64::from(self.pos), f64::from(self.vel));
        let mut t = f64::from(dt.clamp(0.0, 1.0 / 30.0));
        while t > 0.0 {
            let h = if t > 1.0 / 240.0 { 1.0 / 240.0 } else { t };
            let accel = -f64::from(stiffness) * (x - f64::from(target)) - f64::from(damping) * v;
            v += accel * h;
            x += v * h;
            t -= h;
        }
        self.pos = x as f32;
        self.vel = v as f32;
        let active = (self.pos - target).abs() > 0.0005 || self.vel.abs() > 0.004;
        if !active {
            self.pos = target;
            self.vel = 0.0;
            self.last = None;
        }
        active
    }
}

/// Acceleration to deformation: the pill's position over a short window,
/// differentiated twice and averaged, scaled and clamped, then eased so a
/// single noisy frame cannot flick it — theirs, tuned in dp/s², read in points.
#[derive(Clone, Default)]
struct Squash {
    history: Vec<(f64, f64)>,
    tracking: bool,
    value: f32,
}

impl Squash {
    const WINDOW: f64 = 0.3;
    const SENSITIVITY: f32 = 0.00007;
    /// ±12%: their pill travels inside its bar, and more would climb out of it.
    const MAX: f32 = 0.12;
    const RESPONSE: f32 = 0.18;

    fn start(&mut self) {
        self.tracking = true;
        self.history.clear();
        self.value = 0.0;
    }

    fn stop(&mut self) {
        self.tracking = false;
        self.history.clear();
        self.value = 0.0;
    }

    fn track(&mut self, x: f64, now: f64, dt: f64) -> f32 {
        self.history.push((x, now));
        let cutoff = now - Self::WINDOW;
        self.history.retain(|&(_, at)| at >= cutoff);
        let raw = (self.acceleration() * f64::from(Self::SENSITIVITY)).clamp(f64::from(-Self::MAX), f64::from(Self::MAX)) as f32;
        let ease = (dt as f32 / Self::RESPONSE).clamp(0.0, 1.0);
        self.value += (raw - self.value) * ease;
        self.value
    }

    /// The average second derivative over the window.
    fn acceleration(&self) -> f64 {
        if self.history.len() < 3 {
            return 0.0;
        }
        let v: Vec<(f64, f64)> = self
            .history
            .windows(2)
            .filter_map(|w| {
                let dt = w[1].1 - w[0].1;
                (dt > 0.0).then(|| ((w[1].0 - w[0].0) / dt, (w[1].1 + w[0].1) / 2.0))
            })
            .collect();
        if v.len() < 2 {
            return 0.0;
        }
        let (mut total, mut count) = (0.0, 0);
        for pair in v.windows(2) {
            let dt = pair[1].1 - pair[0].1;
            if dt > 0.0 {
                total += (pair[1].0 - pair[0].0) / dt;
                count += 1;
            }
        }
        if count == 0 { 0.0 } else { total / count as f64 }
    }
}

/// The selection pill's physics, their `GlassPillMotion` stood on its side.
///
/// A tap lifts the pill at once — it inflates past the dock's sides on two
/// under-damped springs, one per axis, so it overshoots its raised size and
/// rebounds — and it stays up for the whole journey. The travel is its own
/// spring. Only once the pill has landed (92% of the way there) is the lift
/// released, so it deflates where it stands, dipping a little under its resting
/// size and coming back. A press-and-drag is the same lift held open by the
/// pointer. Along the way the pill's drawn position is sampled every frame and
/// differentiated twice: it stretches along its travel as it launches and
/// squashes across it as it brakes. The lift's material is a third, much faster
/// spring, so the pill reads as lifted almost as soon as it is touched, and
/// sheds it from the landing while the size is still settling; once nothing is
/// left to see, [`Self::flat`] flips and the plain pill takes over — two
/// identical pictures, so there is nothing to cross-fade.
///
/// Positions are in item ordinals: `0` is the first clickable item.
#[derive(Clone)]
struct PillMotion {
    /// Where the pill is drawn, in item ordinals.
    position: f32,
    /// The width lift (across the travel), `0` at rest, `1` raised; overshoots both.
    lift_across: f32,
    /// The height lift (along the travel).
    lift_travel: f32,
    /// How much of the lifted material is on, `0`..`1`.
    material: f32,
    /// Acceleration squash: the height scales by `1 + this`, the width by
    /// `1 - this` — stretched along the travel, as theirs is along theirs.
    deviation: f32,
    /// How much of the pill still reads as lifted, `1` up to `0` handed over.
    glass: f32,
    /// True when there is nothing left but a flat fill at rest size.
    flat: bool,
    dragging: bool,
    /// The item the pill belongs to; `None` while the page has no dock item,
    /// where theirs hides the pill rather than park it.
    index: Option<usize>,
    /// Their `reduceMotion`: every move lands at once, with no lift.
    reduce: bool,

    pos: f64,
    vel: f64,
    target: f64,
    from: f64,
    active: bool,
    lifted: bool,
    lift_a: (f64, f64),
    lift_t: (f64, f64),
    mat: (f64, f64),
    drag_follow: f64,
    drag_target: f64,
    sign: f64,
    sign_eased: f64,
    handover: f64,
    squash: Squash,
    last: Option<f64>,
}

impl PillMotion {
    fn new() -> Self {
        Self {
            position: 0.0,
            lift_across: 0.0,
            lift_travel: 0.0,
            material: 0.0,
            deviation: 0.0,
            glass: 0.0,
            flat: true,
            dragging: false,
            index: None,
            reduce: false,
            pos: 0.0,
            vel: 0.0,
            target: 0.0,
            from: 0.0,
            active: false,
            lifted: false,
            lift_a: (0.0, 0.0),
            lift_t: (0.0, 0.0),
            mat: (0.0, 0.0),
            drag_follow: 0.0,
            drag_target: 0.0,
            sign: 0.0,
            sign_eased: 0.0,
            handover: 1.0,
            squash: Squash::default(),
            last: None,
        }
    }

    /// A new page was docked: travel there, lifted. Arriving from a page the
    /// dock doesn't dock, there was no pill to travel from, so it snaps —
    /// theirs, back from the standalone's circle.
    fn retarget(&mut self, next: usize) {
        if self.index == Some(next) {
            return;
        }
        let fresh = self.index.is_none();
        self.index = Some(next);
        if self.reduce || fresh {
            self.snap_to(next);
        } else {
            self.animate_to(next);
        }
    }

    /// A tap: travel there, lifted. [`Self::retarget`] has already decided this
    /// is a move; this is the motion itself, retargeting from wherever the pill
    /// is — the spring keeps its velocity.
    fn animate_to(&mut self, next: usize) {
        self.squash.start();
        self.active = true;
        self.lifted = !self.reduce;
        self.from = self.pos;
        self.target = next as f64;
        self.sign = self.sign_of(self.target - self.from);
        self.flat = false;
    }

    /// Place the pill on `target` at rest, with no travel and no lift.
    fn snap_to(&mut self, target: usize) {
        let target = target as f64;
        self.pos = target;
        self.target = target;
        self.from = target;
        self.vel = 0.0;
        self.active = false;
        self.dragging = false;
        self.lifted = false;
        self.lift_a = (0.0, 0.0);
        self.lift_t = (0.0, 0.0);
        self.mat = (0.0, 0.0);
        self.handover = 1.0;
        self.squash.stop();
        self.sign = 0.0;
        self.sign_eased = 0.0;
        self.deviation = 0.0;
        self.lift_across = 0.0;
        self.lift_travel = 0.0;
        self.material = 0.0;
        self.glass = 0.0;
        self.position = target as f32;
        self.flat = true;
    }

    /// The pointer has picked the pill up where it stands.
    fn start_drag(&mut self) {
        self.squash.start();
        self.dragging = true;
        self.active = false;
        self.lifted = !self.reduce;
        // The hand takes the deformation back off the travel.
        self.sign = 0.0;
        self.drag_follow = self.pos;
        self.drag_target = self.pos;
        self.vel = 0.0;
        self.flat = false;
    }

    /// The pointer is over `position` item ordinals.
    fn drag_to(&mut self, position: f32) {
        if self.dragging {
            self.drag_target = f64::from(position);
        }
    }

    /// The pointer let go and the pill is to settle on `next`. It stays lifted
    /// through the snap and comes down on landing, exactly as a tap's does.
    fn release(&mut self, next: usize) {
        if !self.dragging {
            return;
        }
        let from = self.drag_follow;
        self.dragging = false;
        self.index = Some(next);
        if self.reduce {
            self.snap_to(next);
            return;
        }
        self.active = true;
        self.pos = from;
        self.vel = 0.0;
        self.from = from;
        self.target = next as f64;
        self.sign = self.sign_of(self.target - self.from);
    }

    /// One frame of everything. `step` is one item's pitch in points, which
    /// the squash model samples the pill's travel in. Returns whether the
    /// motion still has anything left in it.
    fn tick(&mut self, now: f64, step: f32) -> bool {
        let dt = (now - self.last.unwrap_or(now)).clamp(0.0, 0.1);
        self.last = Some(now);

        // 1) The travel.
        let mut travel_settled = true;
        if self.active {
            let (x, v) = spring_step(self.pos, self.vel, self.target, dt, TRAVEL_STIFFNESS, TRAVEL_DAMPING);
            self.pos = x;
            self.vel = v;
            travel_settled = (self.pos - self.target).abs() < 0.003 && self.vel.abs() < 0.05;
            if travel_settled {
                self.pos = self.target;
                self.vel = 0.0;
            }
        }

        // 2) Under the pointer, chase it smoothly — or at once, under reduce
        //    motion, as theirs does.
        if self.dragging {
            self.drag_follow += if self.reduce {
                self.drag_target - self.drag_follow
            } else {
                (self.drag_target - self.drag_follow) * (1.0 - (-dt / FOLLOW_TAU).exp())
            };
        }

        // 3) The lift, held for the journey and released on landing.
        if !self.dragging && (travel_settled || self.progress() >= HANDOVER_START) {
            self.lifted = false;
        }
        let lift = if self.lifted { 1.0 } else { 0.0 };
        self.lift_a = lift_step(self.lift_a, lift, dt, LIFT_STIFFNESS, LIFT_ACROSS);
        self.lift_t = lift_step(self.lift_t, lift, dt, LIFT_STIFFNESS, LIFT_TRAVEL);
        self.mat = lift_step(self.mat, lift, dt, MATERIAL_STIFFNESS, MATERIAL_DAMPING);
        let lift_settled = !self.lifted && self.lift_a.0 == 0.0 && self.lift_t.0 == 0.0 && self.mat.0 == 0.0;

        // 4) The deflation outlives the spring that carried the pill there.
        if self.active && travel_settled && lift_settled && !self.dragging {
            self.active = false;
        }

        // 5) Sample the pill where it is drawn this frame — only while it is
        //    in motion: standing still there is nothing left to deform from,
        //    and the sample is cleared so a settled pill settles flat.
        let at = if self.dragging { self.drag_follow } else { self.pos };
        if self.squash.tracking && !self.active && !self.dragging {
            self.squash.stop();
            self.deviation = 0.0;
        } else if step > 0.0 {
            let mut d = self.squash.track(at * f64::from(step), now, dt);
            if self.sign_eased == 0.0 {
                self.sign_eased = self.sign;
            } else if self.sign_eased != self.sign {
                self.sign_eased += (self.sign - self.sign_eased) * (1.0 - (-dt / SIGN_TAU).exp());
                if (self.sign - self.sign_eased).abs() < 0.01 {
                    self.sign_eased = self.sign;
                }
            }
            // Keep the force's magnitude and take its sign from the direction
            // of travel, so a trip deforms one way the whole way.
            let key = self.sign_eased as f32;
            if key != 0.0 {
                d = d * (1.0 - key.abs()) - key * d.abs();
            }
            self.deviation = d;
        }

        // 6) The hand-off rides the same landing as the deflation.
        let handover_target = if self.lifted { 0.0 } else { 1.0 };
        let tau = if handover_target > self.handover { HANDOVER_TAU } else { GLASS_RETURN_TAU };
        self.handover += (handover_target - self.handover) * (1.0 - (-dt / tau).exp());
        if (handover_target - self.handover).abs() < 0.002 {
            self.handover = handover_target;
        }

        let settled = !self.active && !self.dragging && lift_settled && self.deviation.abs() < 0.0005 && self.handover >= 1.0;
        if settled {
            self.squash.stop();
            self.deviation = 0.0;
            self.sign = 0.0;
            self.sign_eased = 0.0;
            self.flat = true;
        } else {
            self.flat = false;
        }
        self.position = (if self.dragging { self.drag_follow } else { self.pos }) as f32;
        self.lift_across = self.lift_a.0 as f32;
        self.lift_travel = self.lift_t.0 as f32;
        self.material = self.mat.0.clamp(0.0, 1.0) as f32;
        self.glass = (1.0 - self.handover).clamp(0.0, 1.0) as f32;
        !settled
    }

    fn progress(&self) -> f64 {
        let span = (self.target - self.from).abs();
        if span < 1e-6 {
            return 1.0;
        }
        (1.0 - (self.target - self.pos).abs() / span).clamp(0.0, 1.0)
    }

    fn sign_of(&self, span: f64) -> f64 {
        if span.abs() < 1e-6 { 0.0 } else { span.signum() }
    }

    /// The size the pill is drawn at this frame, between `rest` and `lifted`.
    fn live_size(&self, rest: Vec2, lifted: Vec2) -> Vec2 {
        let w = rest.x + (lifted.x - rest.x) * self.lift_across;
        let h = rest.y + (lifted.y - rest.y) * self.lift_travel;
        vec2(w * (1.0 - self.deviation), h * (1.0 + self.deviation))
    }

    /// The rim and its shadow are gone by the time the hand-off is 55% through.
    fn rim(&self) -> f32 {
        ((self.glass - 0.45) / 0.55).clamp(0.0, 1.0)
    }
}

/// Their constants, read as points. The travel spring (280, 31.4); the lift's
/// two (250, the across-axis at ratio 0.7 and the travel-axis at 0.6, so the
/// travel axis overshoots a shade further); the material's critically damped
/// and four times as stiff, so the lift is on long before the size settles;
/// the hand-off starts 92% of the way there.
const TRAVEL_STIFFNESS: f64 = 320.0;
const TRAVEL_DAMPING: f64 = 32.0;
const LIFT_STIFFNESS: f64 = 250.0;
const LIFT_ACROSS: f64 = 22.1;
const LIFT_TRAVEL: f64 = 19.0;
const MATERIAL_STIFFNESS: f64 = 1000.0;
const MATERIAL_DAMPING: f64 = 63.3;
const HANDOVER_START: f64 = 0.92;
const HANDOVER_TAU: f64 = 0.09;
const GLASS_RETURN_TAU: f64 = 0.05;
const FOLLOW_TAU: f64 = 0.05;
const SIGN_TAU: f64 = 0.25;

/// Semi-implicit Euler in 1/240 s substeps.
fn spring_step(x: f64, vel: f64, target: f64, dt: f64, stiffness: f64, damping: f64) -> (f64, f64) {
    let (mut px, mut pv, mut t) = (x, vel, dt);
    while t > 0.0 {
        let h = if t > 1.0 / 240.0 { 1.0 / 240.0 } else { t };
        let accel = -stiffness * (px - target) - damping * pv;
        pv += accel * h;
        px += pv * h;
        t -= h;
    }
    (px, pv)
}

/// A lift spring, snapped to its target once it has nothing left to say.
fn lift_step((x, v): (f64, f64), target: f64, dt: f64, stiffness: f64, damping: f64) -> (f64, f64) {
    let (px, pv) = spring_step(x, v, target, dt, stiffness, damping);
    if (px - target).abs() < 0.0008 && pv.abs() < 0.01 { (target, 0.0) } else { (px, pv) }
}

// ------------------------------------------------------------------ items

/// One dock item: a page, or a playlist's cover. Settings and the update live
/// in the foot notch, out of the pill.
enum Item {
    Nav {
        glyph: &'static [u8],
        size: f32,
        label: String,
        page: Page,
        selected: bool,
    },
    Cover {
        id: String,
        title: String,
        thumbs: Vec<crate::model::Thumb>,
        target: Target,
        round: bool,
        pinned: bool,
        selected: bool,
    },
    /// The standalone's clearance before the covers, a gap that folds with them.
    Gap,
}

impl Item {
    fn is_gap(&self) -> bool {
        matches!(self, Self::Gap)
    }

    fn selected(&self) -> bool {
        match self { Self::Nav { selected, .. } | Self::Cover { selected, .. } => *selected, Self::Gap => false }
    }
}

/// The cover the page itself wears, if it is one that wears art and it isn't
/// already docked by a pin: an artist's, an album's or a playlist's.
fn active_cover(app: &App, pinned: &[String]) -> Option<(String, String, Vec<crate::model::Thumb>, bool)> {
    let id = match &app.page {
        Page::Playlist(id) => {
            if pinned.iter().any(|p| p == id) {
                return None;
            }
            id.clone()
        }
        Page::Album(id) | Page::Artist(id) => id.clone(),
        _ => return None,
    };
    match &app.page {
        // A playlist: its card from the library, or the page's own copy — also
        // when there is no library at all (signed out, cache still on its way).
        Page::Playlist(_) => {
            let card = app
                .library
                .as_ref()
                .map(|l| &l.playlists)
                .or(app.sidebar_cache.as_ref())
                .and_then(|playlists| {
                    playlists.iter().find(|c| matches!(&c.target, Target::Playlist(p) if p == &id)).map(|c| (c.title.clone(), c.thumbs.clone()))
                });
            let (title, thumbs) = card.or_else(|| app.lists.get(&id).map(|o| (o.c.title.clone(), o.c.thumbs.clone())))?;
            Some((id, title, thumbs, false))
        }
        Page::Album(_) => {
            let c = &app.lists.get(&id)?.c;
            Some((id, c.title.clone(), c.thumbs.clone(), false))
        }
        _ => {
            let a = app.artist.as_ref().filter(|a| a.id == id)?;
            // An artist docks their circle avatar, falling back to the banner
            // the page wears when there is no square one.
            let thumbs = if a.avatar.is_empty() { &a.banner } else { &a.avatar };
            Some((id.clone(), a.name.clone(), thumbs.clone(), true))
        }
    }
}

/// The dock's items: Search, then the pages, then the pinned playlists' covers
/// with the active page's own beside them, over the standalone's clearance.
/// Settings and the update answer from the foot notch instead.
fn items(app: &App) -> Vec<Item> {
    let p = app.page.clone();
    let nav = |glyph: &'static [u8], size: f32, label: String, page: Page| Item::Nav { glyph, size, label, page, selected: false };
    let mut v = vec![
        nav(glyphs::SEARCH, glyphs::APPLE_GLYPH, "Search".into(), Page::Search(String::new())),
        nav(glyphs::HOME, glyphs::APPLE_GLYPH, "Home".into(), Page::Home),
        nav(glyphs::EXPLORE, glyphs::APPLE_GLYPH, "New".into(), Page::New),
        nav(glyphs::LIBRARY, glyphs::APPLE_GLYPH, tr!("nav-library").to_owned(), Page::Library(LibTab::Playlists)),
        nav(glyphs::DOWNLOAD, glyphs::APPLE_GLYPH, "Downloads".into(), Page::Downloads),
    ];
    let page_is = |it: &Item| match it {
        Item::Nav { page, .. } => match page {
            Page::Home => p == Page::Home,
            Page::Search(_) => matches!(p, Page::Search(_)),
            Page::New => matches!(p, Page::New | Page::NewReleases | Page::Mood(_)),
            Page::Library(_) => matches!(p, Page::Library(_)),
            Page::Downloads => p == Page::Downloads,
            // The sign-in row opens Settings but is never the page.
            Page::Settings => false,
            _ => false,
        },
        Item::Cover { target, .. } => match target {
            Target::Playlist(id) => p == Page::Playlist(id.clone()),
            Target::Album(id) => p == Page::Album(id.clone()),
            Target::Artist(id) => p == Page::Artist(id.clone()),
            Target::Song(_) => false,
        },
        Item::Gap => false,
    };
    for it in &mut v {
        let sel = page_is(it);
        if let Item::Nav { selected, .. } = it {
            *selected = sel;
        }
    }
    if !app.logged_in {
        v.push(nav(glyphs::PERSON_CIRCLE, glyphs::LUCIDE_GLYPH, tr!("nav-sign-in").to_owned(), Page::Settings));
    }
    // The covers, newest pin first, as the sidebar's rows order them, with the
    // active page's own beside them.
    let lib = app.library.as_ref().map(|l| &l.playlists).or(app.sidebar_cache.as_ref());
    let mut covers = Vec::new();
    if let Some(playlists) = lib {
        for id in &app.pinned {
            // Hidden from the sidebar, hidden from the dock's covers too.
            if app.hidden_playlists.contains(id) {
                continue;
            }
            if let Some(c) = playlists.iter().find(|c| matches!(&c.target, Target::Playlist(p) if p == id)) {
                let selected = p == Page::Playlist(id.clone());
                covers.push(Item::Cover { id: id.clone(), title: c.title.clone(), thumbs: c.thumbs.clone(), target: c.target.clone(), round: c.round, pinned: true, selected });
            }
        }
    }
    if let Some((id, title, thumbs, round)) = active_cover(app, &app.pinned) {
        let target = match &app.page {
            Page::Album(_) => Target::Album(id.clone()),
            Page::Playlist(_) => Target::Playlist(id.clone()),
            _ => Target::Artist(id.clone()),
        };
        covers.push(Item::Cover { id, title, thumbs, target, round, pinned: false, selected: true });
    }
    if !covers.is_empty() {
        v.push(Item::Gap);
        v.extend(covers);
    }
    v
}

// ------------------------------------------------------------------ layout

/// One item's height at a fold: the always-visible set keeps its row, the
/// rest grows out of nothing as the pill unfolds.
fn item_h(it: &Item, fold: f32, always: &[usize], ordinal: usize) -> f32 {
    match it {
        Item::Gap => GAP * fold,
        _ if always.contains(&ordinal) => ROW,
        _ => ROW * fold,
    }
}

/// The fold's enter, their tab glyphs' keyframes: nothing at half the fold,
/// everything by 80% of it, on FastOutSlowIn.
fn enter_alpha(fold: f32) -> f32 {
    let t = ((fold - 0.5) / 0.3).clamp(0.0, 1.0);
    super::nowplaying::cubic_bezier(0.4, 0.0, 0.2, 1.0, t)
}

/// Clean single-pass fade-in for unfolding dock items (replaces the 5-sample
/// cross offset, which ghosted icons/covers and caused heavy overdraw).
fn smear(ui: &mut Ui, alpha: f32, paint: impl Fn(&mut Ui, Vec2)) {
    if alpha <= 0.005 {
        return;
    }
    let o = ui.opacity();
    ui.multiply_opacity(alpha.clamp(0.0, 1.0));
    paint(ui, Vec2::ZERO);
    ui.set_opacity(o);
}

/// Where a continuous position sits among the item centers.
fn lattice_y(centers: &[f32], p: f32) -> f32 {
    if centers.is_empty() {
        return 0.0;
    }
    let last = (centers.len() - 1) as f32;
    let p = p.clamp(0.0, last);
    let i = p.floor() as usize;
    let j = (i + 1).min(centers.len() - 1);
    centers[i] + (centers[j] - centers[i]) * (p - i as f32)
}

/// Where the pointer's height sits among the item centers, in ordinals.
fn lattice_at(centers: &[f32], y: f32) -> f32 {
    match centers.len() {
        0 => 0.0,
        1 => 0.0,
        n => {
            if y <= centers[0] {
                return 0.0;
            }
            if y >= centers[n - 1] {
                return (n - 1) as f32;
            }
            for w in 0..n - 1 {
                if y <= centers[w + 1] {
                    let span = centers[w + 1] - centers[w];
                    let f = if span <= 0.0 { 0.5 } else { (y - centers[w]) / span };
                    return w as f32 + f;
                }
            }
            (n - 1) as f32
        }
    }
}

/// The nearest item to a continuous position.
fn lattice_snap(centers: &[f32], p: f32) -> usize {
    let y = lattice_y(centers, p);
    centers
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - y).abs().partial_cmp(&(b.1 - y).abs()).expect("centers are finite"))
        .map(|(i, _)| i)
        .unwrap_or(0)
}

// ------------------------------------------------------------------ the dock

/// Smoothstep interpolation on `[edge0, edge1]`.
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Staggered wave fade for dock rows as the capsule slides out (`0.0` hidden → `1.0` visible).
fn stagger_alpha(vis: f32, idx: usize, total: usize) -> f32 {
    let delay = (idx as f32 / (total.max(1) as f32)) * 0.28;
    smoothstep(delay, 1.0, vis)
}

/// Asymmetric critically damped spring constants for silky hide/peek motion:
/// responsive on entry, velvety cushion glide on exit (zero overshoot).
fn dock_spring_params(opening: bool) -> (f32, f32) {
    if opening { (300.0, 34.6) } else { (230.0, 30.3) }
}

/// Display-locked frame delta so springs stay buttery across vblank jitter.
fn stable_dt(ctx: &egui::Context) -> f32 {
    ctx.input(|i| i.stable_dt).clamp(1.0 / 240.0, 1.0 / 30.0)
}

/// Eased left gutter width kept clear for the pinned dock (`76 pt` when pinned, smoothly `0 pt`
/// when tucked away so pages reclaim the full window width; peeking floats above as an overlay).
/// Driven by the same spring curve and `stable_dt` as the dock capsule so page edge and rail
/// move in exact lockstep with zero phase stutter.
pub fn gutter_w(app: &App, ctx: &egui::Context) -> f32 {
    let want = if app.dock_hidden { 0.0 } else { 1.0 };
    let id = egui::Id::unique("dock-gutter-spring");
    let speed = theme::speed();
    let mut sp = ctx.data(|d| d.get_temp::<Spring>(id)).unwrap_or(Spring { pos: want, vel: 0.0, last: None });
    let live = if speed <= 0.0 {
        let was = sp.pos;
        sp.pos = want;
        sp.vel = 0.0;
        sp.last = None;
        (was - want).abs() > 0.0005
    } else {
        let (k, c) = dock_spring_params(want > 0.5);
        sp.step_dt(want, stable_dt(ctx) / speed.max(0.25), k, c)
    };
    if live {
        ctx.request_repaint();
    }
    let w = shell::rail_w() * sp.pos.clamp(0.0, 1.0);
    ctx.data_mut(|d| {
        d.insert_temp(id, sp);
        d.insert_temp(egui::Id::unique("dock-gutter-w"), w);
    });
    w
}

/// Last eased left gutter width computed this frame for full-bleed page headers.
pub fn current_gutter_w(ctx: &egui::Context) -> f32 {
    ctx.data(|d| d.get_temp::<f32>(egui::Id::unique("dock-gutter-w"))).unwrap_or_else(shell::rail_w)
}

/// Subtle frosted glass edge handle pill shown on the left edge when the dock is tucked away.
/// Brightens and gently swells as the pointer approaches, inviting hover-to-peek or click.
fn edge_handle(ctx: &egui::Context, top: f32, bottom: f32, alpha: f32, hover_pos: Option<egui::Pos2>, accent: Color32) -> bool {
    if alpha <= 0.01 {
        return false;
    }
    let band_cy = (top + bottom) * 0.5;
    let dist_x = hover_pos.map_or(f32::INFINITY, |p| {
        if p.y >= top - 48.0 && p.y <= bottom + 24.0 {
            p.x.max(0.0)
        } else {
            f32::INFINITY
        }
    });
    let near = (1.0 - (dist_x - 4.0) / 52.0).clamp(0.0, 1.0);
    let near_t = theme::anim_bool(ctx, egui::Id::unique("dock-handle-near"), near > 0.08, 0.16);
    let w = 4.0 + 2.5 * near_t;
    let h = 56.0 + 24.0 * near_t;
    let rect = Rect::from_center_size(pos2(4.0 + w * 0.5, band_cy), vec2(w, h));
    let hit = Rect::from_center_size(pos2(10.0, band_cy), vec2(20.0, (h + 36.0).min((bottom - top).max(h))));
    let mut clicked = false;
    egui::Area::new(egui::Id::unique("dock-edge-handle"))
        .order(egui::Order::Middle)
        .fixed_pos(hit.min)
        .show(ctx, |ui| {
            let (_, resp) = ui.allocate_exact_size(hit.size(), Sense::click());
            let resp = named(resp, "Show sidebar").on_hover_cursor(egui::CursorIcon::PointingHand);
            clicked = resp.clicked();
            let rad = rect.width() / 2.0;
            if near_t > 0.02 {
                ui.painter().rect_filled(
                    rect.expand(4.0 * near_t),
                    rad + 4.0 * near_t,
                    theme::with_alpha(accent, 0.16 * near_t * alpha),
                );
            }
            let base = if theme::light() {
                Color32::from_black_alpha(72)
            } else {
                Color32::from_white_alpha(86)
            };
            let fill = theme::lerp_color(base, theme::lerp_color(Color32::WHITE, accent, 0.35), near_t);
            ui.painter().rect_filled(rect, rad, fill.gamma_multiply(alpha));
            let rim = if theme::light() {
                Color32::from_white_alpha(140)
            } else {
                Color32::from_white_alpha(110)
            };
            ui.painter().rect_stroke(rect, rad, egui::Stroke::new(0.75, rim.gamma_multiply(alpha * (0.65 + 0.35 * near_t))), egui::StrokeKind::Inside);
        });
    clicked
}

/// One frame of the unified floating sidebar dock: the circular logo badge at top,
/// the page history in the top notch, and **one continuous Liquid Glass capsule**
/// running cleanly from just below the logo down flush with the floating player bar
/// island — top nav pinned at top, scrollable pinned/active covers in the middle,
/// and Recap / Listen together / Settings pinned at the bottom with custom right-side
/// Liquid Glass tooltips (zero hover-hunting, zero split gap, zero spoke artifacts).
///
/// Clicking the top-left Logo badge (or pressing `Ctrl+B`) smoothly hides the dock
/// off the left edge so pages run full width; hovering the left edge (or the slim
/// frosted glass handle pill) springs the dock right back out as a translucent
/// Liquid Glass overlay with staggered wave fade-in animations.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let screen = ctx.content_rect();
    let now = ctx.input(|i| i.time);
    let speed = theme::speed();
    let transferring = super::transfer::sidebar_visible(app, now);
    let notch = titlebar::notch_shown(ctx);
    let top_y = shell::top_row_y(ctx);
    const LOGO_D: f32 = PILL_W;
    let axis_x = shell::rail_w() / 2.0;
    let dock_top = top_y + LOGO_D + 12.0;
    let dock_bottom = (screen.bottom() - shell::BAR_FOOT).max(dock_top + 160.0);

    // Auto-hide + hover-to-peek state machine with 0.30s leave grace timer.
    let peek_id = egui::Id::unique("dock-peek-active");
    let leave_id = egui::Id::unique("dock-peek-leave-at");
    let just_hid_id = egui::Id::unique("dock-just-hid");
    let vis_id = egui::Id::unique("dock-vis-spring");

    let hover_pos = ctx.input(|i| i.pointer.hover_pos());
    let drag_active = app.row_drag.is_some();
    let col_right = axis_x + PILL_W / 2.0 + 18.0;
    let in_dock_col = hover_pos.is_some_and(|p| p.x >= 0.0 && p.x <= col_right && p.y >= top_y - 12.0 && p.y <= dock_bottom + 12.0);
    let on_edge_strip = hover_pos.is_some_and(|p| p.x >= 0.0 && p.x <= 18.0 && p.y >= top_y - 8.0 && p.y <= dock_bottom + 12.0);
    let drag_near_edge = drag_active && hover_pos.is_some_and(|p| p.x <= 140.0);

    let mut peeking = ctx.data(|d| d.get_temp::<bool>(peek_id)).unwrap_or(false);
    let mut leave_at = ctx.data(|d| d.get_temp::<f64>(leave_id));
    let mut just_hid = ctx.data(|d| d.get_temp::<bool>(just_hid_id)).unwrap_or(false);

    if !app.dock_hidden {
        peeking = false;
        leave_at = None;
        just_hid = false;
    } else {
        if just_hid && !in_dock_col {
            just_hid = false;
        }
        if !just_hid && (on_edge_strip || drag_near_edge) {
            peeking = true;
            leave_at = None;
        } else if peeking && (in_dock_col || drag_near_edge) {
            leave_at = None;
        } else if peeking {
            let started = *leave_at.get_or_insert(now);
            if now - started >= 0.30 {
                peeking = false;
                leave_at = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
            }
        }
    }

    let want_vis = if !app.dock_hidden || peeking { 1.0 } else { 0.0 };
    let mut vis_spring = ctx.data(|d| d.get_temp::<Spring>(vis_id)).unwrap_or(Spring { pos: want_vis, vel: 0.0, last: None });
    let vis_live = if speed <= 0.0 {
        let was = vis_spring.pos;
        vis_spring.pos = want_vis;
        vis_spring.vel = 0.0;
        vis_spring.last = None;
        (was - want_vis).abs() > 0.0005
    } else {
        let (k, c) = dock_spring_params(want_vis > 0.5);
        vis_spring.step_dt(want_vis, stable_dt(ctx) / speed.max(0.25), k, c)
    };
    if vis_live {
        ctx.request_repaint();
    }
    let vis = vis_spring.pos.clamp(0.0, 1.0);
    let surf_alpha = smoothstep(0.0, 0.72, vis);
    let slide_x = (1.0 - vis) * -(PILL_W + 14.0);
    let pill = Rect::from_min_size(pos2(axis_x - LOGO_D / 2.0 + slide_x, top_y), vec2(LOGO_D, LOGO_D));

    // Keep handle subtle when dock is resting hidden; fades away cleanly as dock glides out.
    let handle_alpha = 1.0 - smoothstep(0.0, 0.45, vis);
    if edge_handle(ctx, dock_top, dock_bottom, handle_alpha, hover_pos, app.accent_color()) {
        just_hid = false;
        peeking = true;
        leave_at = None;
        ctx.request_repaint();
    }

    // History stays reachable in the titlebar notch even while hidden; without a notch,
    // tuck smoothly toward the left edge alongside the dock.
    let hist_anchor = if app.dock_hidden && !peeking && vis < 0.02 {
        Rect::from_min_size(pos2(2.0, top_y), vec2(0.0, LOGO_D))
    } else {
        pill
    };
    history(app, ctx, notch, hist_anchor);

    let mut tip: Option<(f32, String)> = None;
    if vis > 0.005 {
        let (logo_clicked, logo_tip) = logo_pill(app, ctx, pill, surf_alpha, vis > 0.85);
        if logo_clicked {
            app.dock_hidden = !app.dock_hidden;
            if app.dock_hidden {
                just_hid = true;
                peeking = false;
                leave_at = None;
            } else {
                just_hid = false;
                peeking = false;
                leave_at = None;
            }
            ctx.request_repaint();
        }
        if logo_tip.is_some() {
            tip = logo_tip;
        }
        let dock_tip = unified_dock(app, ctx, dock_top, dock_bottom, slide_x, vis, surf_alpha);
        if dock_tip.is_some() && vis > 0.85 {
            tip = dock_tip;
        }
    }
    if vis < 0.35 {
        // Clear cover hit-targets when tucked away or fading out so drags never ghost-drop.
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("dock-covers"), Vec::<(String, Rect)>::new()));
    }

    if let Some((y, text)) = tip {
        side_tooltip(ctx, pos2(pill.right() + 12.0, y), &text);
    }

    ctx.data_mut(|d| {
        d.insert_temp(peek_id, peeking);
        if let Some(t) = leave_at {
            d.insert_temp(leave_id, t);
        } else {
            d.remove::<f64>(leave_id);
        }
        d.insert_temp(just_hid_id, just_hid);
        d.insert_temp(vis_id, vis_spring);
    });

    if transferring {
        cards(app, ctx, dock_bottom);
    }
}

/// Custom floating Liquid Glass pill tooltip drawn cleanly to the right of the dock
/// icon — never covers the icon below it and never triggers epaint's shadow spokes.
fn side_tooltip(ctx: &egui::Context, anchor_left_center: egui::Pos2, text: &str) {
    egui::Area::new(egui::Id::unique("dock-side-tip"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(anchor_left_center + vec2(0.0, -15.0))
        .show(ctx, |ui| {
            let font = theme::semibold(12.5);
            let galley = ui.painter().layout_no_wrap(text.to_owned(), font, theme::text());
            let size = vec2(galley.size().x + 22.0, 30.0);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let rad = rect.height() / 2.0;
            let ambient = glass::ambient(ctx);
            glass::paint(ui, rect, &glass::Material::card(ambient).at_radius(rad).flat_rim());
            let rim = if theme::light() { Color32::from_white_alpha(160) } else { Color32::from_white_alpha(52) };
            ui.painter().rect_stroke(rect, rad, egui::Stroke::new(1.0, rim), egui::StrokeKind::Inside);
            ui.painter().galley(rect.center() - galley.size() / 2.0, galley, theme::text());
        });
}

/// One unified full-height Liquid Glass navigation capsule.
/// Slides smoothly off the left edge with staggered icon wave fade when auto-hidden.
/// Returns `(center_y, label)` if an item is hovered so [`side_tooltip`] draws it right beside the rail.
fn unified_dock(app: &mut App, ctx: &egui::Context, top: f32, bottom: f32, slide_x: f32, vis: f32, surf_alpha: f32) -> Option<(f32, String)> {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("dock-covers"), Vec::<(String, Rect)>::new()));
    let look = NavLook::of(app);
    let speed = theme::speed();
    let p = app.page.clone();
    let axis_x = shell::rail_w() / 2.0 + slide_x;
    let pill_rect = Rect::from_min_max(pos2(axis_x - PILL_W / 2.0, top), pos2(axis_x + PILL_W / 2.0, bottom));

    // Update indicator state (optional glowing sparkle pill above Recap)
    let update = app.updater.as_ref().map(|u| u.state());
    let (upd_ver, upd_avail) = match &update {
        Some(crate::update::State::Ready { version, .. } | crate::update::State::Available { version, .. }) => {
            (Some(version.clone()), matches!(update, Some(crate::update::State::Available { .. })))
        }
        _ => (None, false),
    };

    // Row pitch tuned so 5 top + 3 bottom + dividers + ~6 covers fit effortlessly even at 720–800px height.
    const NAV_PITCH: f32 = 44.0;
    const FOOT_PITCH: f32 = 44.0;
    const DIV_BAND: f32 = 13.0;
    const PAD_V: f32 = 6.0;

    // 1. Top navigation entries
    let mut top_nav: Vec<(&'static [u8], f32, String, Page, bool)> = vec![
        (glyphs::SEARCH, 21.0, "Search".into(), Page::Search(String::new()), matches!(p, Page::Search(_))),
        (glyphs::HOME, 22.0, "Home".into(), Page::Home, p == Page::Home),
        (glyphs::EXPLORE, 21.0, "New".into(), Page::New, matches!(p, Page::New | Page::NewReleases | Page::Mood(_))),
        (glyphs::LIBRARY, 21.0, tr!("nav-library").to_owned(), Page::Library(LibTab::Playlists), matches!(p, Page::Library(_))),
        (glyphs::DOWNLOAD, 21.0, "Downloads".into(), Page::Downloads, p == Page::Downloads),
    ];
    if !app.logged_in {
        top_nav.push((glyphs::PERSON_CIRCLE, glyphs::LUCIDE_GLYPH, tr!("nav-sign-in").to_owned(), Page::Settings, false));
    }

    // 2. Bottom utility entries (Settings centered dead-level on player bar midline)
    let jam_live = app.jam.active();
    let jam_tip = if jam_live {
        format!("{} · {} listening", tr!("nav-listen-together"), app.jam.member_count().max(1))
    } else {
        tr!("nav-listen-together").to_owned()
    };
    let settings_sel = app.settings_open || matches!(p, Page::Settings);
    let foot_nav: Vec<(&'static [u8], f32, String, Page, bool, bool)> = vec![
        (glyphs::CHART, 18.0, tr!("nav-recap").to_owned(), Page::Recap, p == Page::Recap, false),
        (glyphs::USERS, 19.0, jam_tip, Page::Jam, p == Page::Jam, true),
        (glyphs::SETTINGS, 18.0, tr!("settings-title").to_owned(), Page::Settings, settings_sel, false),
    ];

    // 3. Pinned & active covers
    let lib = app.library.as_ref().map(|l| &l.playlists).or(app.sidebar_cache.as_ref());
    let mut covers: Vec<Item> = Vec::new();
    if let Some(playlists) = lib {
        for id in &app.pinned {
            if app.hidden_playlists.contains(id) {
                continue;
            }
            if let Some(c) = playlists.iter().find(|c| matches!(&c.target, Target::Playlist(pid) if pid == id)) {
                let selected = p == Page::Playlist(id.clone());
                covers.push(Item::Cover {
                    id: id.clone(),
                    title: c.title.clone(),
                    thumbs: c.thumbs.clone(),
                    target: c.target.clone(),
                    round: c.round,
                    pinned: true,
                    selected,
                });
            }
        }
    }
    if let Some((id, title, thumbs, round)) = active_cover(app, &app.pinned) {
        let target = match &app.page {
            Page::Album(_) => Target::Album(id.clone()),
            Page::Playlist(_) => Target::Playlist(id.clone()),
            _ => Target::Artist(id.clone()),
        };
        covers.push(Item::Cover { id, title, thumbs, target, round, pinned: false, selected: true });
    }

    // Vertical layout bands inside the unified capsule
    let top_h = top_nav.len() as f32 * NAV_PITCH;
    let upd_h = if upd_ver.is_some() { 40.0 } else { 0.0 };
    let foot_h = foot_nav.len() as f32 * FOOT_PITCH;
    let settings_center_y = pill_rect.bottom() - shell::BAR_H / 2.0;
    let foot_start_y = settings_center_y - (foot_nav.len() as f32 - 0.5) * FOOT_PITCH;
    let foot_div_y = foot_start_y - upd_h - DIV_BAND / 2.0;
    let top_div_y = pill_rect.top() + PAD_V + top_h + DIV_BAND / 2.0;
    let covers_clip_top = top_div_y + DIV_BAND / 2.0;
    let covers_clip_bot = (foot_div_y - DIV_BAND / 2.0).max(covers_clip_top);
    let covers_band = (covers_clip_bot - covers_clip_top).max(0.0);
    let covers_content = covers.len() as f32 * NAV_PITCH;

    let scroll_id = egui::Id::unique("dock-covers-scroll");
    let mut scroll = if covers_content > covers_band {
        ctx.data(|d| d.get_temp::<f32>(scroll_id)).unwrap_or(0.0)
    } else {
        0.0
    };
    let hovered_rail = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|pt| pill_rect.contains(pt));
    if covers_content > covers_band && hovered_rail {
        scroll -= ctx.input(|i| i.smooth_scroll_delta.y);
    }
    scroll = scroll.clamp(0.0, (covers_content - covers_band).max(0.0));
    ctx.data_mut(|d| d.insert_temp(scroll_id, scroll));

    let mut hovered_tip: Option<(f32, String)> = None;
    let mut hide: Option<String> = None;
    let total_wave = top_nav.len() + foot_nav.len() + covers.len().min(6) + usize::from(upd_ver.is_some());

    egui::Area::new(egui::Id::unique("dock"))
        .order(egui::Order::Middle)
        .fixed_pos(pill_rect.min)
        .show(ctx, |ui| {
            ui.set_clip_rect(ctx.content_rect());
            ui.multiply_opacity(surf_alpha);
            let dock_r = pill_rect.width() / 2.0;
            glass::paint(ui, pill_rect, &glass::Material::card(glass::ambient(ctx)).at_radius(dock_r).flat_rim());
            let rim = if theme::light() { Color32::from_white_alpha(155) } else { Color32::from_white_alpha(48) };
            ui.painter().rect_stroke(pill_rect, dock_r, egui::Stroke::new(1.0, rim), egui::StrokeKind::Inside);

            let clip = ui.clip_rect();
            ui.set_clip_rect(pill_rect.shrink(1.0).intersect(clip));

            let div_col = if theme::light() { Color32::from_black_alpha(20) } else { Color32::from_white_alpha(24) };
            let draw_div = |ui: &Ui, y: f32| {
                ui.painter().line_segment(
                    [pos2(pill_rect.center().x - 13.0, y), pos2(pill_rect.center().x + 13.0, y)],
                    egui::Stroke::new(1.0, div_col),
                );
            };

            // Selection pill spring (continuous across top nav, bottom utilities — display-locked)
            let sel_ord: Option<usize> = top_nav
                .iter()
                .position(|x| x.4)
                .or_else(|| foot_nav.iter().position(|x| x.4).map(|i| top_nav.len() + i));
            let pill_y_id = egui::Id::unique("dock-sel-y");
            let target_y = sel_ord.map(|ord| {
                if ord < top_nav.len() {
                    pill_rect.top() + PAD_V + (ord as f32 + 0.5) * NAV_PITCH
                } else {
                    let fi = ord - top_nav.len();
                    foot_start_y + (fi as f32 + 0.5) * FOOT_PITCH
                }
            });
            let mut sel_spring = ctx.data(|d| d.get_temp::<Spring>(pill_y_id)).unwrap_or(Spring::SETTLED);
            if let Some(ty) = target_y {
                if sel_spring.pos == 0.0 || speed <= 0.0 {
                    sel_spring.pos = ty;
                    sel_spring.vel = 0.0;
                    sel_spring.last = None;
                } else if sel_spring.step_dt(ty, stable_dt(ctx) / speed.max(0.25), 340.0, 36.0) {
                    ui.ctx().request_repaint();
                }
                let at = Rect::from_center_size(pos2(pill_rect.center().x, sel_spring.pos), Vec2::splat(40.0));
                flat_pill(ui, look, at, 1.0);
            }
            ctx.data_mut(|d| d.insert_temp(pill_y_id, sel_spring));

            // 1. Top nav icons with staggered slide + fade wave
            let top_count = top_nav.len();
            for (i, (glyph, size, label, page, is_sel)) in top_nav.into_iter().enumerate() {
                let row_a = stagger_alpha(vis, i, total_wave);
                let row_dx = -(1.0 - row_a) * 8.0;
                let cy = pill_rect.top() + PAD_V + (i as f32 + 0.5) * NAV_PITCH;
                let r = Rect::from_center_size(pos2(pill_rect.center().x, cy), vec2(ROW, NAV_PITCH));
                let resp = ui.interact(r, egui::Id::unique("dock-top").with(i), Sense::click());
                let resp = named(resp, &label).on_hover_cursor(egui::CursorIcon::PointingHand);
                let hov = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.14);
                if hov > 0.005 && !is_sel {
                    ui.painter().circle_filled(r.center() + vec2(row_dx, 0.0), 20.0, theme::glass(0.08 * hov * row_a));
                }
                let fg = if is_sel && matches!(look.style, crate::preset::NavStyle::Accent) {
                    look.accent
                } else {
                    theme::lerp_color(theme::text_dim(), theme::text(), (hov + f32::from(is_sel)).min(1.0))
                };
                if row_a > 0.005 {
                    glyphs::draw(ui, r.center() + vec2(row_dx, 0.0), size, glyph, fg.gamma_multiply(row_a));
                }
                if resp.hovered() {
                    hovered_tip = Some((cy, label));
                }
                if resp.clicked() {
                    open_page(app, page);
                }
            }

            if !covers.is_empty() {
                draw_div(ui, top_div_y);
                let covers_rect = Rect::from_min_max(pos2(pill_rect.left(), covers_clip_top), pos2(pill_rect.right(), covers_clip_bot));
                let prev_clip = ui.clip_rect();
                ui.set_clip_rect(covers_rect.intersect(prev_clip));
                for (i, it) in covers.iter().enumerate() {
                    let cy = covers_clip_top + (i as f32 + 0.5) * NAV_PITCH - scroll;
                    let r = Rect::from_center_size(pos2(pill_rect.center().x, cy), vec2(ROW, NAV_PITCH));
                    if r.bottom() < covers_clip_top || r.top() > covers_clip_bot {
                        continue;
                    }
                    let row_a = stagger_alpha(vis, top_count + i.min(5), total_wave);
                    let row_dx = -(1.0 - row_a) * 8.0;
                    cover_row(app, ui, it, r.translate(vec2(row_dx, 0.0)), row_a, &mut hide);
                    if let Item::Cover { title, .. } = it
                        && ui.input(|inp| inp.pointer.hover_pos()).is_some_and(|pt| r.intersect(covers_rect).contains(pt))
                    {
                        hovered_tip = Some((cy, title.clone()));
                    }
                }
                ui.set_clip_rect(prev_clip);
            }

            draw_div(ui, foot_div_y);

            // Optional update sparkle badge neatly above Recap inside the bottom section
            let foot_base_wave = total_wave.saturating_sub(foot_nav.len());
            if let Some(v) = upd_ver {
                let row_a = stagger_alpha(vis, foot_base_wave.saturating_sub(1), total_wave);
                let row_dx = -(1.0 - row_a) * 8.0;
                let accent = app.accent_color();
                let ucenter = pos2(pill_rect.center().x + row_dx, foot_start_y - 20.0);
                let urect = Rect::from_center_size(ucenter, Vec2::splat(34.0));
                let title = if upd_avail { format!("BitChord {v} is out") } else { format!("Restart to update to BitChord {v}") };
                let uresp = ui.interact(urect, egui::Id::unique("dock-foot-update"), Sense::click());
                let uresp = named(uresp, &title).on_hover_cursor(egui::CursorIcon::PointingHand);
                let uh = theme::anim_bool(ui.ctx(), uresp.id.with("h"), uresp.hovered(), 0.14);
                ui.painter().circle_filled(ucenter, 16.0, theme::with_alpha(accent, (0.22 + 0.12 * uh) * row_a));
                ui.painter().circle_stroke(ucenter, 16.0, egui::Stroke::new(1.0, theme::with_alpha(accent, 0.48 * row_a)));
                glyphs::draw(ui, ucenter, 16.0, glyphs::SPARKLES, theme::text().gamma_multiply(row_a));
                if uresp.hovered() {
                    hovered_tip = Some((ucenter.y, title));
                }
                if uresp.clicked() {
                    if upd_avail {
                        app.notes_dialog = Some(super::notes::NotesDialog { version: v, ready: true });
                    } else {
                        app.restart_to_update(ui.ctx());
                    }
                }
            }

            // 3. Bottom utility icons (Recap · Listen together · Settings) with staggered wave
            for (i, (glyph, size, label, page, is_sel, is_jam)) in foot_nav.into_iter().enumerate() {
                let row_a = stagger_alpha(vis, foot_base_wave + i, total_wave);
                let row_dx = -(1.0 - row_a) * 8.0;
                let cy = foot_start_y + (i as f32 + 0.5) * FOOT_PITCH;
                let r = Rect::from_center_size(pos2(pill_rect.center().x, cy), vec2(ROW, FOOT_PITCH));
                let resp = ui.interact(r, egui::Id::unique("dock-bot").with(i), Sense::click());
                let resp = named(resp, &label).on_hover_cursor(egui::CursorIcon::PointingHand);
                let hov = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.14);
                if hov > 0.005 && !is_sel {
                    ui.painter().circle_filled(r.center() + vec2(row_dx, 0.0), 20.0, theme::glass(0.08 * hov * row_a));
                }
                let fg = if is_jam && jam_live {
                    theme::GREEN
                } else if is_sel && matches!(look.style, crate::preset::NavStyle::Accent) {
                    look.accent
                } else {
                    theme::lerp_color(theme::text_dim(), theme::text(), (hov + f32::from(is_sel)).min(1.0))
                };
                if row_a > 0.005 {
                    glyphs::draw(ui, r.center() + vec2(row_dx, 0.0), size, glyph, fg.gamma_multiply(row_a));
                    if is_jam && jam_live {
                        let dot = r.center() + vec2(9.5 + row_dx, -8.0);
                        let pulse = (0.5 + 0.5 * (now as f32 * 3.2).sin()).clamp(0.0, 1.0);
                        ui.painter().circle_filled(dot, 4.5 + 1.2 * pulse, theme::with_alpha(theme::GREEN, 0.28 * (1.0 - 0.35 * pulse) * row_a));
                        ui.painter().circle_filled(dot, 2.8, theme::GREEN.gamma_multiply(row_a));
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
                    }
                }
                if resp.hovered() {
                    hovered_tip = Some((cy, label));
                }
                if resp.clicked() {
                    open_page(app, page);
                }
            }

            if let Some(id) = hide {
                app.hidden_playlists.insert(id);
            }
            ui.set_clip_rect(clip);
        });

    let _ = foot_h;
    hovered_tip
}

/// The fork's logomark in a quiet circular glass badge matching the upper-right
/// pill's exact horizon, glass weight, and uniform 1 px rim. Clicking toggles
/// auto-hide for the unified dock (Mochy-inspired `mark_toggles`), crossfading
/// into a subtle chevron on hover with a right-side Liquid Glass tooltip.
fn logo_pill(app: &App, ctx: &egui::Context, rect: Rect, alpha: f32, show_tip: bool) -> (bool, Option<(f32, String)>) {
    let radius = rect.height() / 2.0;
    let ambient = glass::ambient(ctx);
    let rim_col = if theme::light() { Color32::from_white_alpha(155) } else { Color32::from_white_alpha(48) };
    let mut clicked = false;
    let mut tip = None;
    egui::Area::new(egui::Id::unique("dock-chrome"))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            ui.set_clip_rect(ctx.content_rect());
            ui.multiply_opacity(alpha);
            let (_, resp) = ui.allocate_exact_size(rect.size(), Sense::click());
            let label = if app.dock_hidden { "Pin sidebar · Ctrl+B" } else { "Hide sidebar · Ctrl+B" };
            let resp = named(resp, label).on_hover_cursor(egui::CursorIcon::PointingHand);
            let hov = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.16);
            glass::paint(ui, rect, &glass::Material::card(ambient).at_radius(radius).flat_rim());
            if hov > 0.005 {
                ui.painter().circle_filled(rect.center(), radius - 1.0, theme::glass(0.10 * hov));
            }
            let rim = if hov > 0.05 && app.dock_hidden {
                theme::lerp_color(rim_col, theme::with_alpha(app.accent_color(), 0.72), hov * 0.7)
            } else {
                rim_col
            };
            ui.painter().rect_stroke(rect, radius, egui::Stroke::new(1.0, rim), egui::StrokeKind::Inside);
            let at = Rect::from_center_size(rect.center(), Vec2::splat(32.0));
            let logo_a = 1.0 - hov * 0.85;
            if logo_a > 0.01 {
                shell::app_logo(ui, at, theme::with_alpha(Color32::WHITE, logo_a), "bitchord-logomark", shell::LOGOMARK);
            }
            if hov > 0.02 {
                let glyph = if app.dock_hidden { icon::CHEVRON_RIGHT } else { icon::CHEVRON_LEFT };
                widgets::icon_at(ui, rect.center(), glyph, 20.0, theme::text().gamma_multiply(hov));
            }
            clicked = resp.clicked();
            if show_tip && resp.hovered() {
                tip = Some((rect.center().y, label.to_owned()));
            }
        });
    (clicked, tip)
}

/// The page history, as the window buttons' own notch pair at the top left.
/// Where there is no notch of the app's own — macOS, whose traffic lights hold
/// that corner, or a system title bar — the pair floats there in the same
/// shape, beside the lights when they are drawn and beside the pill otherwise.
fn history(app: &mut App, ctx: &egui::Context, notch: bool, pill: Rect) {
    // While now playing is up the left notch is its own (its close chevron).
    if app.np_open {
        return;
    }
    let (can_back, can_forward) = (app.np_open || !app.back.is_empty(), !app.forward.is_empty());
    let w = 2.0 * titlebar::NOTCH_BUTTON.x;
    let floating = titlebar::lights_rect(ctx).map_or_else(
        || Rect::from_min_size(pos2(pill.right() + 10.0, pill.center().y - titlebar::NOTCH_BUTTON.y / 2.0), vec2(w, titlebar::NOTCH_BUTTON.y)),
        |l| Rect::from_min_size(pos2(l.right() + 10.0, l.center().y - titlebar::NOTCH_BUTTON.y / 2.0), vec2(w, titlebar::NOTCH_BUTTON.y)),
    );
    let host = if notch { Rect::from_min_size(ctx.content_rect().left_top(), vec2(w, titlebar::NOTCH_BUTTON.y)) } else { floating };
    egui::Area::new(egui::Id::unique("dock-history"))
        .order(egui::Order::Middle)
        .fixed_pos(host.min)
        .show(ctx, |ui| {
            if notch {
                if let Some(mut n) = titlebar::notch_ui(ui, titlebar::Side::Start, w) {
                    if titlebar::notch_button(&mut n, icon::CHEVRON_LEFT, 16.0, tr!("nav-back"), can_back).clicked() {
                        app.nav_back(ui.ctx());
                    }
                    if titlebar::notch_button(&mut n, icon::CHEVRON_RIGHT, 16.0, tr!("nav-forward"), can_forward).clicked() {
                        app.nav_forward();
                    }
                    return;
                }
            }
            let mut strip = ui.new_child(egui::UiBuilder::new().max_rect(floating).layout(egui::Layout::left_to_right(egui::Align::Center)));
            // Exactly `w` wide: the caller spaces its buttons itself.
            strip.spacing_mut().item_spacing.x = 0.0;
            if titlebar::notch_button(&mut strip, icon::CHEVRON_LEFT, 16.0, tr!("nav-back"), can_back).clicked() {
                app.nav_back(ui.ctx());
            }
            if titlebar::notch_button(&mut strip, icon::CHEVRON_RIGHT, 16.0, tr!("nav-forward"), can_forward).clicked() {
                app.nav_forward();
            }
        });
}

/// The transfer, as a floating card in the gutter's foot. Settings and the
/// update answer from the foot notch under it; this is the transient one, and
/// it stands on the foot's own bottom, the dock kept clear of it above.
fn cards(app: &mut App, ctx: &egui::Context, bottom: f32) {
    let rect = Rect::from_min_size(pos2(shell::rail_w() + 4.0, (bottom - 70.0).max(10.0)), vec2(210.0, 70.0));
    egui::Area::new(egui::Id::unique("dock-cards"))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            ui.allocate_ui(rect.size(), |ui| {
                let clip = ui.clip_rect();
                ui.set_clip_rect(rect.intersect(clip));
                super::transfer::sidebar_card(app, ui, false, 1.0, 24.0);
            })
        });
}

/// The dock's covers as places a dragged song can land, taken a frame ahead of
/// the page: the page's own lists end a drag the moment the pointer lets go,
/// and they draw first, so the dock reads its drops here — from the rects its
/// covers had the frame before — before the page can end one. Held ones stay
/// for the cover's own pass to show.
pub fn drops(app: &mut App, ui: &Ui) {
    let Some(covers) = ui.ctx().data(|d| d.get_temp::<Vec<(String, Rect)>>(egui::Id::unique("dock-covers"))) else { return };
    for (id, rect) in covers {
        // Only a playlist or liked music takes a drop, as the sidebar's own
        // rows; the rest let it fall through to the page.
        if !(id.starts_with("PL") || id == super::lists::LIKED_MUSIC) {
            continue;
        }
        if let Some(row_drag::Over::Dropped(t)) = row_drag::target(ui, &mut app.row_drag, rect) {
            // An Addons row's key isn't a video id: the catalog's playlists and
            // likes have nothing to act on behind it.
            if t.id.starts_with("src:") {
                continue;
            }
            if id.starts_with("PL") {
                app.backend.request(crate::backend::Req::AddToPlaylist { playlist_id: id, tracks: vec![t], duplicates: crate::ytm::Duplicates::Ask, done: false });
            } else {
                app.actions.push(Action::Like(t, true));
                app.toast(tr!("status-added-liked"));
            }
        }
    }
}

/// The dock itself: one floating pill that folds to the always-visible three
/// (Home, Search, the page being looked at) and unfolds on hover into every
/// destination, with the covers docked beneath.
fn dock(app: &mut App, ctx: &egui::Context, top: f32, bottom: f32) {
    let now = ctx.input(|i| i.time);
    // The covers' drop places refill as they draw below (see [`drops`]).
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("dock-covers"), Vec::<(String, Rect)>::new()));
    let speed = theme::speed();
    let look = NavLook::of(app);
    let items = items(app);

    // Always-visible ordinals: Search, Home and the active page — hovering unfolds
    // the remaining destinations and pinned covers strictly downward on a spring.
    let selected: Option<usize> = items.iter().filter(|it| !it.is_gap()).position(|it| it.selected());
    let mut always: Vec<usize> = vec![0, 1];
    if let Some(s) = selected
        && !always.contains(&s)
    {
        always.push(s);
    }
    // An item's ordinal among the clickable ones (gaps don't count).
    let ordinal = |i: usize| items[..i].iter().filter(|it| !it.is_gap()).count();

    // The pill's motion. A page the dock doesn't dock leaves it where it was
    // and undrawn, as theirs is while the standalone's circle is the page.
    let pill_id = egui::Id::unique("dock-pill");
    let mut pill = ctx.data(|d| d.get_temp::<PillMotion>(pill_id)).unwrap_or_else(PillMotion::new);
    pill.reduce = speed <= 0.0;
    if let Some(s) = selected {
        pill.retarget(s);
    }

    // The fold: a spring, unfolded wherever the pill is hovered.
    let fold_id = egui::Id::unique("dock-fold");
    let mut fold = ctx.data(|d| d.get_temp::<Spring>(fold_id)).unwrap_or(Spring::SETTLED);
    let swell_id = egui::Id::unique("dock-swell");
    let mut swell = ctx.data(|d| d.get_temp::<Spring>(swell_id)).unwrap_or(Spring::SETTLED);

    let open_h: f32 = items.iter().enumerate().map(|(i, it)| item_h(it, 1.0, &always, ordinal(i))).sum::<f32>() + 2.0 * INSET;
    let band = (bottom - top).max(0.0);
    // Too many covers for the band: they scroll, the pages and Settings always
    // in reach above them.
    let capped = open_h > band;
    let covers_scroll_id = egui::Id::unique("dock-covers-scroll");
    let mut scroll = if capped { ctx.data(|d| d.get_temp::<f32>(covers_scroll_id)).unwrap_or(0.0) } else { 0.0 };

    // Every item's slot at a fold and a scroll — the unclipped lattice, laid
    // out from the pill's top. What the pill actually shows is culled out of
    // it below; the pill's own motion and the pointer's read the whole of it,
    // so their positions agree wherever the scroll has taken the rows.
    let walk = |fold: f32, scroll: f32| -> (Rect, Vec<(Rect, usize, f32)>, f32) {
        let content: f32 = items.iter().enumerate().map(|(i, it)| item_h(it, fold, &always, ordinal(i))).sum::<f32>() + 2.0 * INSET;
        let h = content.min(band);
        // Centered horizontally in the 76 pt left gutter and anchored at its top edge so
        // hovering expands strictly downward — Search and top icons never shift away from the cursor.
        let left = (shell::rail_w() - PILL_W) / 2.0;
        let rect = Rect::from_min_size(pos2(left, top), vec2(PILL_W, h));
        let mut rows = Vec::with_capacity(items.len());
        let mut y = rect.top() + INSET;
        let mut covers_top = f32::INFINITY;
        for (i, it) in items.iter().enumerate() {
            let h = item_h(it, fold, &always, ordinal(i));
            let is_cover = matches!(it, Item::Cover { .. });
            if is_cover && covers_top.is_infinite() {
                covers_top = y;
            }
            let at = y - if is_cover { scroll } else { 0.0 };
            rows.push((Rect::from_min_size(pos2(rect.left() + INSET, at), vec2(ROW, ROW)), i, h));
            y += h;
        }
        (rect, rows, covers_top)
    };

    let hover_rect_id = egui::Id::unique("dock-hover-rect");
    let hover_open_id = egui::Id::unique("dock-hover-open");
    let prev_rect = ctx.data(|d| d.get_temp::<Rect>(hover_rect_id));
    let was_open = ctx.data(|d| d.get_temp::<bool>(hover_open_id)).unwrap_or(false);
    // Test hover against the previous frame's pill rect (with a small grace band while
    // open so edges don't flicker), and step the fold *before* laying out this frame's
    // pill and rows so everything stays in lockstep with zero 1-frame lag.
    let probe = prev_rect.unwrap_or_else(|| walk(fold.pos, 0.0).0);
    let hit = if was_open { probe.expand(6.0) } else { probe };
    let hovered = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| hit.contains(p));
    let want = if hovered { 1.0 } else { 0.0 };
    let fold_live = if speed <= 0.0 {
        let was = fold.pos;
        fold.pos = want;
        fold.vel = 0.0;
        fold.last = None;
        was != want
    } else {
        fold.step(want, now, FOLD_STIFF, FOLD_DAMP)
    };

    let pill_rect = walk(fold.pos, 0.0).0;
    if capped {
        // The wheel over the pill scrolls the covers, and the pill's own item
        // is always scrolled into view — read from the unscrolled lattice, so
        // the clamp is against where the row is, not where the scroll has put
        // it so far.
        if hovered {
            scroll += ctx.input(|i| i.smooth_scroll_delta.y);
        }
        let content = (open_h - band).max(0.0);
        if let Some(s) = selected {
            if matches!(items.iter().filter(|it| !it.is_gap()).nth(s), Some(Item::Cover { .. })) {
                if let Some((r, ..)) = walk(fold.pos, 0.0).1.iter().find(|(_, i, _)| !items[*i].is_gap() && ordinal(*i) == s) {
                    // The centers a cover can sit at while still fully visible.
                    let hi = (r.center().y - pill_rect.top() - INSET - ROW / 2.0).min(content);
                    let lo = (r.center().y - pill_rect.bottom() + INSET + ROW / 2.0).max(0.0);
                    scroll = scroll.clamp(lo, hi.max(lo));
                }
            }
        }
        scroll = scroll.clamp(0.0, content);
    }
    let (pill_rect, all_rows, covers_top) = walk(fold.pos, scroll);
    ctx.data_mut(|d| {
        d.insert_temp(hover_rect_id, pill_rect);
        d.insert_temp(hover_open_id, hovered);
    });
    // What the pill shows: the rows inside it, and the covers never above
    // their own section — the pages, the badge and Settings keep their rows
    // clear of the scroll.
    let rows: Vec<&(Rect, usize, f32)> = all_rows
        .iter()
        .filter(|(r, i, h)| {
            let inside = r.bottom() > pill_rect.top() && r.top() < pill_rect.bottom();
            inside && *h > 0.5 && (!matches!(&items[*i], Item::Cover { .. }) || r.bottom() > covers_top)
        })
        .collect();

    let canvas = pill_rect.expand(GROW + 2.0 * INSET);
    egui::Area::new(egui::Id::unique("dock"))
        .order(egui::Order::Middle)
        .fixed_pos(canvas.min)
        .show(ctx, |ui| {
            // A canvas the lifted pill can stand past the dock's edges on; hover
            // only, so the page beneath keeps its clicks wherever the pill isn't.
            ui.allocate_exact_size(canvas.size(), Sense::hover());

            // Unified quiet glass matching the top logo badge and upper-right pill.
            let dock_r = pill_rect.width() / 2.0;
            ui.painter().add(egui::epaint::Shadow {
                offset: [0, 4],
                blur: 14,
                spread: 0,
                color: Color32::from_black_alpha(if theme::light() { 18 } else { 48 }),
            }.as_shape(pill_rect, dock_r));
            let m = glass::Material::card(glass::ambient(ctx)).at_radius(dock_r);
            glass::paint(ui, pill_rect, &m);
            let outer_rim = if theme::light() { Color32::from_white_alpha(120) } else { Color32::from_white_alpha(38) };
            ui.painter().rect_stroke(pill_rect, dock_r, egui::Stroke::new(1.0, outer_rim), egui::StrokeKind::Inside);

            // The drag: a press anywhere on the pill picks the selection up and
            // the pointer walks it between items, as theirs does along its row.
            let drag = ui.interact(pill_rect, egui::Id::unique("dock-drag"), Sense::click_and_drag());
            // The drag: the lattice the pointer walks the pill along is the
            // unclipped one, so the pill's place and the drop agree wherever
            // the scroll has taken the rows.
            let centers: Vec<f32> = all_rows.iter().filter(|(_, i, _)| !items[*i].is_gap()).map(|(r, _, _)| r.center().y).collect();
            if selected.is_some() && !pill.dragging && drag.drag_started() {
                pill.start_drag();
            }
            if pill.dragging {
                if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                    pill.drag_to(lattice_at(&centers, p.y));
                }
                // The pointer may come up over a frame the dock isn't drawn in
                // (now playing took it): end the drag where it stands instead
                // of chasing a stop that never arrives.
                let stopped = drag.drag_stopped() || !ui.input(|i| i.pointer.primary_down());
                if stopped {
                    // The release lands on a row the pill can show: the
                    // lattice walks the whole list, but a cover scrolled out
                    // of the capped pill takes no drop.
                    let at = lattice_y(&centers, pill.position);
                    let landed = rows
                        .iter()
                        .filter(|(r, i, _)| !items[*i].is_gap())
                        .min_by(|a, b| (a.0.center().y - at).abs().total_cmp(&(b.0.center().y - at).abs()))
                        .map(|(_, i, _)| ordinal(*i));
                    if let Some(landed) = landed {
                        pill.release(landed);
                        if Some(landed) != selected {
                            if let Some(it) = items.iter().filter(|it| !it.is_gap()).nth(landed) {
                                open(app, it);
                            }
                        }
                    }
                }
            }

            // Clip the selection pill and items inside the dock's inner capsule padding so
            // nothing can ever protrude past the rounded ends during animations.
            let clip = ui.clip_rect();
            ui.set_clip_rect(pill_rect.shrink(1.0).intersect(clip));

            // The selection pill always travels smoothly *behind* the icons and stays
            // strictly concentric inside the dock pill (44x44 circle at rest, gentle
            // liquid stretch while moving).
            if selected.is_some() {
                let cy = lattice_y(&centers, pill.position);
                let rest = Vec2::splat(ITEM_PILL);
                let raw = if pill.flat {
                    rest
                } else {
                    pill.live_size(rest, Vec2::splat(ITEM_PILL + GROW))
                };
                // Clamp so even at peak spring overshoot the outline keeps breathing room inside the dock.
                let size = vec2(raw.x.clamp(ITEM_PILL - 4.0, PILL_W - 8.0), raw.y.clamp(ITEM_PILL - 4.0, ITEM_PILL + 6.0));
                let at = Rect::from_center_size(pos2(pill_rect.center().x, cy), size);
                if !pill.flat {
                    let rim = pill.material * pill.rim();
                    if rim > 0.0 {
                        let r = at.width().min(at.height()) / 2.0;
                        ui.painter().rect_filled(at.translate(vec2(0.0, 1.5)), r, theme::with_alpha(Color32::BLACK, 0.16 * rim));
                        ui.painter().rect_filled(at, r, theme::with_alpha(Color32::WHITE, 0.10 * rim));
                        ui.painter().rect_stroke(at, r, egui::Stroke::new(1.0, theme::with_alpha(Color32::WHITE, 0.30 * rim)), egui::StrokeKind::Inside);
                    }
                    flat_pill(ui, look, at, (1.0 - pill.material * 0.45).max(0.55));
                } else {
                    flat_pill(ui, look, at, 1.0);
                }
            }

            // The rows. Hidden items fade in smoothly as the fold passes halfway.
            let swell_on = selected.is_some() && speed > 0.0;
            let swell_live = swell.step(f32::from(swell_on), now, SWELL_STIFF, SWELL_DAMP);
            let enter = enter_alpha(fold.pos);

            let mut hide: Option<String> = None;
            for &(rect, i, h) in rows {
                let it = &items[i];
                if it.is_gap() || h < 1.0 {
                    continue;
                }
                let ord = ordinal(i);
                let is_sel = selected == Some(ord);
                let alpha = if always.contains(&ord) { 1.0 } else { enter };
                match it {
                    Item::Nav { glyph, size, label, page, .. } => {
                        let id = egui::Id::unique("dock-item").with(i);
                        let resp = ui.interact(rect, id, Sense::click());
                        let resp = named(resp, label).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(label.as_str());
                        let hov = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
                        if hov > 0.005 && !is_sel {
                            let hrect = Rect::from_center_size(rect.center(), Vec2::splat(ITEM_PILL));
                            ui.painter().rect_filled(hrect, ITEM_PILL / 2.0, theme::glass(0.065 * hov * alpha));
                        }
                        let icon_fg = if is_sel && matches!(look.style, crate::preset::NavStyle::Accent) {
                            look.accent
                        } else {
                            theme::lerp_color(theme::text_dim(), theme::text(), (hov + f32::from(is_sel)).min(1.0))
                        };
                        let scale = if is_sel { SWELL + (1.0 - SWELL) * swell.pos } else { 1.0 };
                        smear(ui, alpha, |ui, off| {
                            glyphs::draw(ui, rect.center() + off, *size * scale, glyph, icon_fg);
                        });
                        if resp.clicked() {
                            open_page(app, page.clone());
                        }
                    }
                    Item::Cover { .. } => {
                        cover_row(app, ui, it, rect, alpha, &mut hide);
                    }
                    Item::Gap => {}
                }
            }
            if let Some(id) = hide {
                app.hidden_playlists.insert(id);
            }
            ui.set_clip_rect(clip);

            // While the pill rests its clock is cleared, so an idle stretch
            // between moves never lands as one long frame of the next one.
            let pill_live = if pill.dragging || !pill.flat { pill.tick(now, ROW) } else {
                pill.last = None;
                false
            };
            if pill_live || fold_live || swell_live {
                ui.ctx().request_repaint();
            }
        });

    ctx.data_mut(|d| {
        d.insert_temp(fold_id, fold);
        d.insert_temp(pill_id, pill);
        d.insert_temp(swell_id, swell);
        if capped {
            d.insert_temp(covers_scroll_id, scroll);
        }
    });
}

/// Open whatever an item stands for.
fn open(app: &mut App, it: &Item) {
    match it {
        Item::Nav { page, .. } => open_page(app, page.clone()),
        Item::Cover { target, .. } => app.actions.push(Action::Open(target.clone())),
        Item::Gap => {}
    }
}

/// A page's own opening, the sidebar's: Search lands with the caret in the box.
fn open_page(app: &mut App, page: Page) {
    if matches!(page, Page::Search(_)) {
        app.search_refocus = true;
        if !matches!(app.page, Page::Search(_)) {
            app.actions.push(Action::Go(Page::Search(String::new())));
        }
    } else {
        app.actions.push(Action::Go(page));
    }
}

/// The concentric selection pill inside the dock, styled to match the theme's nav look.
fn flat_pill(ui: &Ui, look: NavLook, rect: Rect, k: f32) {
    use crate::preset::NavStyle;
    let r = rect.width().min(rect.height()) / 2.0;
    let accent = look.accent;
    match look.style {
        NavStyle::Pill => {
            let fill = if theme::light() { Color32::from_black_alpha((22.0 * k) as u8) } else { theme::glass(0.14 * k) };
            ui.painter().rect_filled(rect, r, fill);
            let rim = if theme::light() { Color32::from_white_alpha((120.0 * k) as u8) } else { theme::with_alpha(Color32::WHITE, 0.16 * k) };
            ui.painter().rect_stroke(rect, r, egui::Stroke::new(1.0, rim), egui::StrokeKind::Inside);
        }
        NavStyle::Accent => {
            ui.painter().rect_filled(rect, r, theme::with_alpha(accent, 0.24 * k));
            ui.painter().rect_stroke(rect, r, egui::Stroke::new(1.0, theme::with_alpha(accent, 0.36 * k)), egui::StrokeKind::Inside);
        }
        NavStyle::Bar => {
            let fill = theme::glass(0.08 * k);
            ui.painter().rect_filled(rect, r, fill);
            let bar = Rect::from_center_size(pos2(rect.left() - 2.0, rect.center().y), vec2(3.0, 18.0));
            ui.painter().rect_filled(bar, 1.5, theme::with_alpha(accent, k));
        }
    }
}

/// One cover row: the cover, its pin badge, and the menu both of them open.
/// A song dragged onto it goes into the playlist, as the sidebar's rows take
/// one.
fn cover_row(app: &mut App, ui: &mut Ui, it: &Item, rect: Rect, alpha: f32, hide: &mut Option<String>) {
    let Item::Cover { id, title, thumbs, target, round, pinned, .. } = it else { return };
    let img = Rect::from_center_size(pos2(rect.center().x, rect.center().y), Vec2::splat(COVER));
    let radius = if *round { COVER / 2.0 } else { theme::thumb_radius() };
    let resp = ui.interact(rect, egui::Id::unique("dock-cover").with(id), Sense::click());
    let resp = named(resp, title).on_hover_cursor(egui::CursorIcon::PointingHand);
    // Where this cover sits, for the frame-ahead drop pass (see [`drops`]): a
    // dragged song is let go over it after the page has drawn, and the page's
    // own lists end a drag the moment the pointer lets go. Only the part the
    // pill shows takes one — a cover straddling its edge keeps no claim on the
    // space beyond it.
    ui.data_mut(|d| {
        d.get_temp_mut_or_default::<Vec<(String, Rect)>>(egui::Id::unique("dock-covers")).push((id.clone(), rect.intersect(ui.clip_rect())));
    });
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    if h > 0.005 {
        let hrect = Rect::from_center_size(rect.center(), Vec2::splat(ITEM_PILL));
        ui.painter().rect_filled(hrect, ITEM_PILL / 2.0, theme::glass(0.065 * h * alpha));
    }
    smear(ui, alpha, |ui, off| {
        paint_cover(ui, img.translate(off), thumbs, radius, 1.0);
    });
    if alpha > 0.005 {
        if let Target::Album(_) | Target::Playlist(_) = target {
            widgets::download_veil(ui, img, radius, id);
        }
        // Pinned: a badge on the cover's corner, scaled with fade alpha.
        if *pinned {
            let at = img.right_bottom() - vec2(1.0, 1.0);
            ui.painter().circle_filled(at, 7.5, theme::shade(0.85).gamma_multiply(alpha));
            widgets::icon_turned(ui, at, icon::PIN, 9.5, Color32::WHITE.gamma_multiply(alpha), shell::PIN_TILT);
        }
    }
    // Only a playlist carries the sidebar's pin-and-hide menu: an album's or an
    // artist's pin has no list to come back to, so there is nothing to pin.
    if matches!(target, Target::Playlist(_)) {
        shell::playlist_row_menu(&resp, id, *pinned, &mut app.actions, hide);
    }
    // The first click opens it; a double click plays it too, as its menu does.
    let first = egui::Id::unique("dock-first-click");
    let already = ui.data(|d| d.get_temp::<Target>(first)).as_ref() == Some(target);
    if resp.double_clicked() && already {
        match widgets::active_state(ui, target) {
            Some(true) => {}
            Some(false) => app.actions.push(Action::TogglePlay),
            None => app.actions.push(Action::PlayCollection(target.clone(), false)),
        }
    } else if resp.clicked() {
        ui.data_mut(|d| d.insert_temp(first, target.clone()));
        app.actions.push(Action::Open(target.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    /// The pill travels on its spring and lands flat, exactly where it was
    /// headed, whatever it passed through on the way.
    #[test]
    fn the_pill_travels_and_lands_flat() {
        let mut p = PillMotion::new();
        p.retarget(0);
        assert!(p.flat);
        p.retarget(3);
        assert!(!p.flat);
        let mut now = 1.0;
        for _ in 0..600 {
            now += 1.0 / 60.0;
            if !p.tick(now, ROW) {
                break;
            }
        }
        assert!(p.flat, "the pill never settled");
        assert!((p.position - 3.0).abs() < 0.01, "landed at {}", p.position);
        assert_eq!(p.index, Some(3));
    }

    /// Under reduce motion every move lands at once, with no lift: theirs.
    #[test]
    fn under_reduce_motion_the_pill_lands_at_once() {
        let mut p = PillMotion::new();
        p.reduce = true;
        p.retarget(2);
        assert!(p.flat);
        assert_eq!(p.position, 2.0);
        p.start_drag();
        p.drag_to(0.0);
        let _ = p.tick(1.0, ROW);
        assert_eq!(p.drag_follow, 0.0);
        p.release(1);
        assert!(p.flat);
        assert_eq!(p.position, 1.0);
    }

    /// The fold's lattice keeps Search and Home where they are and slides the
    /// selected item from the collapsed third row into its own place as the
    /// pill unfolds — their inline pill, become the expanded bar. Settings and
    /// the update are the foot notch's; the pill holds pages and covers only.
    #[test]
    fn the_fold_holds_search_and_home_and_slides_the_selection_into_place() {
        let items = vec![
            Item::Nav { glyph: glyphs::SEARCH, size: 24.0, label: "Search".into(), page: Page::Search(String::new()), selected: false },
            Item::Nav { glyph: glyphs::HOME, size: 24.0, label: "Home".into(), page: Page::Home, selected: false },
            Item::Nav { glyph: glyphs::EXPLORE, size: 24.0, label: "New".into(), page: Page::New, selected: false },
            Item::Nav { glyph: glyphs::LIBRARY, size: 24.0, label: "Library".into(), page: Page::Library(LibTab::Playlists), selected: true },
            Item::Gap,
            Item::Nav { glyph: glyphs::SETTINGS, size: 24.0, label: "Settings".into(), page: Page::Settings, selected: false },
        ];
        // Search, Home and the page's own item (Library) — the ordinals the
        // gaps don't count.
        let ordinal = |i: usize| items[..i].iter().filter(|it| !it.is_gap()).count();
        let always = [0usize, 1, 3];
        let h = |fold: f32| items.iter().enumerate().map(|(i, it)| item_h(it, fold, &always, ordinal(i))).sum::<f32>();
        // Folded: the always-visible set alone (the gap collapses with the rest).
        assert_eq!(h(0.0), 3.0 * ROW);
        // Open: everything.
        assert_eq!(h(1.0), 5.0 * ROW + GAP);
        // The Library row slides from the third row to its own.
        let top = |fold: f32| INSET + item_h(&items[0], fold, &always, 0) + item_h(&items[1], fold, &always, 1) + item_h(&items[2], fold, &always, 2);
        assert_eq!(top(0.0), INSET + 2.0 * ROW);
        assert_eq!(top(1.0), INSET + 3.0 * ROW);
        // Search and Home never move.
        assert_eq!(item_h(&items[0], 0.0, &always, 0), ROW);
        assert_eq!(item_h(&items[1], 1.0, &always, 1), ROW);
    }

    /// The enter is their tab glyphs' keyframes: nothing at half the fold,
    /// everything by 80% of it.
    #[test]
    fn the_enter_follows_their_keyframes() {
        assert_eq!(enter_alpha(0.0), 0.0);
        assert_eq!(enter_alpha(0.5), 0.0);
        assert!(enter_alpha(0.8) > 0.999);
        assert!(enter_alpha(1.0) > 0.999);
        // The curve is front-loaded (fast out): past halfway it is already most
        // of the way there.
        let mid = enter_alpha(0.65);
        assert!((0.7..0.9).contains(&mid), "the ramp's middle is front-loaded, got {mid}");
    }

    /// The lattice maps a continuous position onto the item centers and back.
    #[test]
    fn the_lattice_round_trips() {
        let centers = [24.0, 72.0, 120.0];
        assert_eq!(lattice_y(&centers, 0.0), 24.0);
        assert_eq!(lattice_y(&centers, 1.0), 72.0);
        // Out of range rests at the end it has passed.
        assert_eq!(lattice_y(&centers, 2.5), 120.0);
        assert_eq!(lattice_at(&centers, 24.0), 0.0);
        assert_eq!(lattice_at(&centers, 96.0), 1.5);
        assert_eq!(lattice_snap(&centers, 1.4), 1);
        assert_eq!(lattice_snap(&centers, 1.6), 2);
    }

    #[test]
    fn smoothstep_and_stagger_wave_stay_bounded() {
        assert_eq!(smoothstep(0.0, 1.0, -0.5), 0.0);
        assert_eq!(smoothstep(0.0, 1.0, 1.5), 1.0);
        assert!((smoothstep(0.0, 1.0, 0.5) - 0.5).abs() < 0.001);
        assert_eq!(stagger_alpha(0.0, 0, 8), 0.0);
        assert_eq!(stagger_alpha(0.0, 7, 8), 0.0);
        assert_eq!(stagger_alpha(1.0, 0, 8), 1.0);
        assert_eq!(stagger_alpha(1.0, 7, 8), 1.0);
        // Earlier rows fade in ahead of later rows during the slide wave.
        assert!(stagger_alpha(0.45, 0, 8) >= stagger_alpha(0.45, 7, 8));
    }
}
