//! System tray icon, always up from the first frame (ForkChord's tray: the song,
//! Open, transport buttons, Launch at login, Quit). Its Play/Pause label follows the
//! player like a real desktop player's would, the menu shows what's playing, and it
//! keeps working while the window is hidden behind it — the music goes on after a
//! close. On Linux the mouse wheel over the icon sets the volume.
//!
//! On Windows and macOS the icon is created on the UI thread (it owns the platform
//! message window), so the app creates and drops it from `logic`. Clicks arrive on
//! that thread's loop; they are queued here and the UI is woken to handle them.
//!
//! On Linux the icon is a StatusNotifierItem (ksni) on D-Bus. A thread of its own makes
//! it, changes it and takes it away, so a slow bus can't hold up the UI. The desktop may
//! have no tray, or get one later: `visible` says whether the icon has one to be in.
//!
//! Note that on Windows the shell can accept the icon (so `Tray::new` succeeds) and
//! then never draw it — taskbar replacements and a busy notification-area cache can
//! both do that. Callers therefore re-create the icon every so often (see
//! `ui::integrations::tray_window`), and recovery never depends on the icon alone:
//! launching the app again (or `--show`) shows the window regardless.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// A left click on the icon, stamped when it was queued: shows or hides the window, or
    /// plays/pauses if the setting says so. A double-click is two of these close together
    /// (on Windows, its own event between them is ignored).
    Click(std::time::Instant),
    /// The menu's "Show" item: brings the window back.
    Show,
    /// The wheel over the icon turned the volume, in thousandths (up or down), for
    /// the named phone that owned it when the turn was queued. Only queued while a
    /// steered phone owns the volume — the tray's own thread can't reach the
    /// pairing, so the UI sends it — and relative, so turns that queue up before
    /// the UI applies the first still add up. A turn whose phone no longer owns the
    /// volume by the time it lands is dropped.
    Volume(i32, String),
    PlayPause,
    Next,
    Prev,
    Recognize,
    Autostart,
    Quit,
}

static PENDING: Mutex<Vec<Cmd>> = Mutex::new(Vec::new());
static INTERACTING: AtomicBool = AtomicBool::new(false);

/// How far a notch of the wheel over the icon moves the volume, in percent (Settings › Sound).
#[cfg(target_os = "linux")]
pub static VOLUME_STEP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The phone whose volume the wheel over the icon turns, rather than this computer's
/// own: the tray's own thread can't reach the pairing, so its turns are queued for
/// the UI to send, each naming this phone back so a turn whose phone stopped owning
/// the volume before it landed is dropped instead of spent on whoever owns it then.
/// Kept up by the UI each frame.
#[cfg(target_os = "linux")]
pub static VOLUME_PHONE: Mutex<Option<String>> = Mutex::new(None);

/// The phone whose volume the tray's wheel turns right now, if a steered one owns it.
#[cfg(target_os = "linux")]
pub fn volume_phone() -> Option<String> {
    VOLUME_PHONE.lock().unwrap().clone()
}

/// The fraction of a queued turn that wasn't a whole thousandth of the volume yet (a
/// touchpad's notches are fractions of a wheel's), kept until it makes one up.
#[cfg(target_os = "linux")]
static VOLUME_REST: Mutex<f32> = Mutex::new(0.0);

/// The wheel turned the volume by `by`, as whole thousandths (up or down): a
/// touchpad's fractional turns are held back here until they add up to one, so the
/// many small events of a drag change the volume as one equivalent large one does.
#[cfg(target_os = "linux")]
pub fn volume_turned(by: f32) -> i32 {
    let mut rest = VOLUME_REST.lock().unwrap();
    *rest += by * 1000.0;
    let whole = rest.trunc();
    *rest -= whole;
    whole as i32
}

/// How soon a second click makes a double-click: the system's on Windows, macOS's default there.
pub fn double_click_time() -> std::time::Duration {
    #[cfg(windows)]
    // SAFETY: no arguments; it only reads a setting.
    return std::time::Duration::from_millis(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() }.into());
    #[cfg(not(windows))]
    std::time::Duration::from_millis(500)
}

/// The tray can't work on this system (Linux: the desktop has none, or there's no D-Bus):
/// shown under the setting, which says why it's needed.
#[derive(Debug)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct Unsupported(pub String);

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unsupported {}

pub struct Tray {
    #[cfg(not(target_os = "linux"))]
    icon: Icon,
    /// Changes for the icon's thread to make. Dropped, the thread takes the icon away.
    #[cfg(target_os = "linux")]
    changes: std::sync::mpsc::Sender<Change>,
    /// Whether the desktop has a tray now.
    #[cfg(target_os = "linux")]
    online: std::sync::Arc<AtomicBool>,
    /// The song the menu and tooltip show now, and whether it says "Pause".
    now: Now,
}

/// The song the tray shows now, and whether it says "Pause".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Now {
    /// "Title — Artist", or None when nothing's playing.
    song: Option<String>,
    playing: bool,
}

impl Tray {
    /// `wake` is called (from the UI thread's message loop / tray thread) after each click.
    /// `playing` and `autostart_on` are what the menu shows until the next update.
    /// `turn` (Linux) moves the volume by that much, on the tray's own thread: a hidden window's
    /// next frame can be a second away.
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
    pub fn new(icon: &crate::appicon::Variant, playing: bool, autostart_on: bool, wake: impl Fn() + Send + Sync + Clone + 'static, turn: impl Fn(f32) + Send + Sync + 'static) -> anyhow::Result<Self> {
        let png = icon.rgba(32).ok_or_else(|| anyhow::anyhow!("icon doesn't decode"))?;
        #[cfg(not(target_os = "linux"))]
        return Ok(Self { icon: build(png, playing, autostart_on, wake)?, now: Now::default() });
        #[cfg(target_os = "linux")]
        {
            use std::sync::mpsc::{RecvTimeoutError, channel};
            // The tray is up from the first frame, so it waits for the desktop's own tray
            // (it may only be late): a desktop that never has one shows no error, the icon
            // just never appears, and × closes instead of hiding a window nothing could
            // bring back. Only D-Bus itself being unreachable says so.
            let online = std::sync::Arc::new(AtomicBool::new(true));
            let tray = LinuxTray::new(png, playing, autostart_on, online.clone(), wake, turn);
            let (changes, to_make) = channel::<Change>();
            let (tx, made) = channel();
            std::thread::Builder::new().name("tray".into()).spawn(move || {
                use ksni::blocking::TrayMethods;
                // A Flatpak may not own the icon's usual D-Bus name: the sandbox refuses it,
                // and the tray takes the connection's own name as well.
                let handle = match tray.disable_dbus_name(crate::update::flatpak()).assume_sni_available(true).spawn() {
                    Ok(handle) => handle,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                };
                let _ = tx.send(Ok(()));
                // Ends when the `Tray` is dropped.
                for change in to_make {
                    handle.update(change);
                }
                handle.shutdown().wait();
            })?;
            match made.recv_timeout(std::time::Duration::from_secs(5)) {
                Ok(Ok(())) => Ok(Self { changes, online, now: Now::default() }),
                Ok(Err(e)) => Err(failed(e)),
                Err(RecvTimeoutError::Timeout) => Err(anyhow::anyhow!("D-Bus didn't take the icon within 5 s")),
                Err(RecvTimeoutError::Disconnected) => Err(anyhow::anyhow!("making the icon panicked")),
            }
        }
    }

    /// Whether there's an icon to bring the window back with. On Linux there isn't while
    /// the desktop has no tray (not started yet, turned off or restarting).
    pub fn visible(&self) -> bool {
        #[cfg(not(target_os = "linux"))]
        return true;
        #[cfg(target_os = "linux")]
        self.online.load(Ordering::Relaxed)
    }

    /// The song (title and artists) in the menu and the tooltip, and "Pause" while it plays.
    pub fn set_now(&mut self, song: Option<(&str, &str)>, playing: bool) {
        let song = song.map(|(title, artist)| if artist.is_empty() { title.to_owned() } else { format!("{title} — {artist}") });
        let now = Now { song, playing };
        if now == self.now {
            return;
        }
        self.now = now.clone();
        #[cfg(not(target_os = "linux"))]
        self.icon.set_now(&now);
        #[cfg(target_os = "linux")]
        let _ = self.changes.send(Box::new(move |t| t.set_now(now)));
    }

    /// Flips the Launch at login tick after the app toggled the OS state itself.
    pub fn set_autostart(&self, on: bool) {
        #[cfg(not(target_os = "linux"))]
        self.icon.set_autostart(on);
        #[cfg(target_os = "linux")]
        let _ = self.changes.send(Box::new(move |t| t.autostart = on));
    }
}

#[cfg(target_os = "linux")]
type Change = Box<dyn FnOnce(&mut LinuxTray) + Send>;

/// Why there's no icon: the bus itself couldn't be reached, so the tray can't work here.
#[cfg(target_os = "linux")]
fn failed(e: ksni::Error) -> anyhow::Error {
    log::warn!("tray: {e}");
    Unsupported(crate::tr!("settings-tray-no-host").to_owned()).into()
}

/// The song for a tooltip that may read it as markup. Only one with a "<" is escaped:
/// KDE shows the rest as plain text, where "&amp;" would stay "&amp;".
#[cfg(target_os = "linux")]
fn tooltip_song(song: &str) -> String {
    if !song.contains('<') {
        return song.to_owned();
    }
    song.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// "BitChord", with the song under it. Windows cuts a tooltip off at 127 characters
/// (UTF-16 ones), so a long one ends in "…" there instead.
#[cfg(any(not(target_os = "linux"), test))]
fn tooltip(song: Option<&str>) -> String {
    let Some(song) = song else { return "BitChord".to_owned() };
    cut(&format!("BitChord\n{song}"), 127, |g| g.encode_utf16().count())
}

/// The song line at the top of the menu. The menu is as wide as its widest item, so a
/// long title would stretch it across the screen; past 60 letters it ends in "…".
fn menu_song(song: &str) -> String {
    cut(song, 60, |_| 1)
}

/// `s`, or as much of it as fits in `max` with a "…" after, where `len` measures each
/// letter. It's cut between letters as a reader sees them (an accent or an emoji made
/// of several characters stays whole).
fn cut(s: &str, max: usize, len: impl Fn(&str) -> usize) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    if s.graphemes(true).map(&len).sum::<usize>() <= max {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut used = len("…");
    for g in s.graphemes(true) {
        used += len(g);
        if used > max {
            break;
        }
        out.push_str(g);
    }
    // No space before the "…".
    out.truncate(out.trim_end().len());
    out.push('…');
    out
}

/// Add a small, opaque play/pause badge without changing the selected app icon underneath it.
/// The badge is drawn into the bitmap so Windows, macOS and Linux show the same state.
fn state_badge(mut image: image::RgbaImage, playing: bool) -> image::RgbaImage {
    let side = image.width().min(image.height());
    if side < 8 {
        return image;
    }
    let cx = image.width() as f32 * 0.76;
    let cy = image.height() as f32 * 0.76;
    let radius = side as f32 * 0.235;
    let blend = |dst: &mut image::Rgba<u8>, src: [u8; 4]| {
        let sa = src[3] as f32 / 255.0;
        let da = dst[3] as f32 / 255.0;
        let out_a = sa + da * (1.0 - sa);
        if out_a == 0.0 {
            *dst = image::Rgba([0, 0, 0, 0]);
            return;
        }
        for i in 0..3 {
            dst[i] = (((src[i] as f32 * sa) + (dst[i] as f32 * da * (1.0 - sa))) / out_a).round() as u8;
        }
        dst[3] = (out_a * 255.0).round() as u8;
    };
    for y in 0..image.height() {
        for x in 0..image.width() {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            if dx * dx + dy * dy <= radius * radius {
                blend(image.get_pixel_mut(x, y), [20, 20, 20, 235]);
            }
        }
    }
    // Kept well inside the disc, so a dark ring shows around the glyph.
    let half_h = side as f32 * 0.14;
    let top = (cy - half_h).round().max(0.0) as u32;
    let bottom = (cy + half_h).round().min(image.height() as f32) as u32;
    if playing {
        // Whole pixels, so both bars come out the same width at every size.
        let bar = (side as f32 * 0.09).round().max(1.0) as u32;
        let gap = (side as f32 * 0.105).round().max(1.0) as u32;
        let left = (cx - (2 * bar + gap) as f32 / 2.0).round().max(0.0) as u32;
        for bar_left in [left, left + bar + gap] {
            for y in top..bottom {
                for x in bar_left..(bar_left + bar).min(image.width()) {
                    blend(image.get_pixel_mut(x, y), [255, 255, 255, 255]);
                }
            }
        }
    } else {
        // Sits a little right of centre, where a play triangle looks centred.
        let left = (cx - side as f32 * 0.09).round().max(0.0) as u32;
        let length = side as f32 * 0.27;
        let mid = (top + bottom) as f32 / 2.0;
        let half = (bottom - top) as f32 / 2.0;
        for y in top..bottom {
            let fy = (y as f32 + 0.5 - mid).abs();
            let to = left + (length * (1.0 - fy / half)).round() as u32;
            for x in left..to.min(image.width()) {
                blend(image.get_pixel_mut(x, y), [255, 255, 255, 255]);
            }
        }
    }
    image
}

fn tray_image(image: image::RgbaImage, now: &Now) -> image::RgbaImage {
    if now.song.is_some() {
        state_badge(image, now.playing)
    } else {
        image
    }
}

#[cfg(not(target_os = "linux"))]
mod desktop {
    use std::sync::Once;

    use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    use super::{Cmd, Now, interact, menu_song, push, tooltip, tray_image};

    /// The icon and the menu items that change.
    pub struct Icon {
        icon: TrayIcon,
        png: image::RgbaImage,
        song: MenuItem,
        play: MenuItem,
        next: MenuItem,
        prev: MenuItem,
        autostart: CheckMenuItem,
    }

    impl Icon {
        pub fn set_now(&self, now: &Now) {
            let (w, h) = self.png.dimensions();
            match tray_icon::Icon::from_rgba(tray_image(self.png.clone(), now).into_raw(), w, h) {
                Ok(icon) => {
                    if let Err(e) = self.icon.set_icon(Some(icon)) {
                        log::warn!("tray: couldn't update play/pause badge: {e}");
                    }
                }
                Err(e) => log::warn!("tray: couldn't build play/pause badge: {e}"),
            }
            self.song.set_text(now.song.as_deref().map_or_else(|| crate::tr!("player-nothing-playing").to_owned(), menu_song));
            self.play.set_text(if now.playing { crate::tr!("ui-pause") } else { crate::tr!("ui-play") });
            // Nothing to play, skip or go back to.
            for item in [&self.play, &self.next, &self.prev] {
                item.set_enabled(now.song.is_some());
            }
            let _ = self.icon.set_tooltip(Some(tooltip(now.song.as_deref())));
        }

        pub fn set_autostart(&self, on: bool) {
            self.autostart.set_checked(on);
        }
    }

    pub fn build(png: image::RgbaImage, playing: bool, autostart_on: bool, wake: impl Fn() + Send + Sync + Clone + 'static) -> anyhow::Result<Icon> {
        // The handlers are process-wide and can only be set once.
        static HANDLERS: Once = Once::new();
        HANDLERS.call_once(|| {
            let w = wake.clone();
            TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
                match e {
                    TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => {
                        push(Cmd::Click(std::time::Instant::now()), &w);
                    }
                    TrayIconEvent::Click { .. } | TrayIconEvent::DoubleClick { .. } => interact(&w),
                    _ => {}
                }
            }));
            MenuEvent::set_event_handler(Some(move |e: MenuEvent| match e.id.as_ref() {
                "show" => push(Cmd::Show, &wake),
                "play-pause" => push(Cmd::PlayPause, &wake),
                "next" => push(Cmd::Next, &wake),
                "previous" => push(Cmd::Prev, &wake),
                "recognize" => push(Cmd::Recognize, &wake),
                "autostart" => push(Cmd::Autostart, &wake),
                "quit" => push(Cmd::Quit, &wake),
                _ => {}
            }));
        });

        let song = MenuItem::with_id("song", crate::tr!("player-nothing-playing"), false, None);
        let open = MenuItem::with_id("show", crate::tr!("window-tray-show"), true, None);
        let previous = MenuItem::with_id("previous", crate::tr!("ui-previous"), false, None);
        let play = MenuItem::with_id("play-pause", if playing { crate::tr!("ui-pause") } else { crate::tr!("ui-play") }, false, None);
        let next = MenuItem::with_id("next", crate::tr!("ui-next"), false, None);
        let recognize = MenuItem::with_id("recognize", crate::tr!("recognize-song"), true, None);
        let autostart = CheckMenuItem::with_id("autostart", crate::tr!("settings-launch-at-login"), true, autostart_on, None);
        let quit = MenuItem::with_id("quit", crate::tr!("window-quit"), true, None);
        let menu = Menu::with_items(&[
            &song,
            &PredefinedMenuItem::separator(),
            &open,
            &PredefinedMenuItem::separator(),
            &previous,
            &play,
            &next,
            &recognize,
            &PredefinedMenuItem::separator(),
            &autostart,
            &PredefinedMenuItem::separator(),
            &quit,
        ])?;
        let (w, h) = png.dimensions();
        let icon = TrayIconBuilder::new()
            .with_icon(tray_icon::Icon::from_rgba(png.clone().into_raw(), w, h)?)
            .with_tooltip("BitChord")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        Ok(Icon { icon, png, song, play, next, prev: previous, autostart })
    }
}

#[cfg(not(target_os = "linux"))]
use desktop::{Icon, build};

#[cfg(target_os = "linux")]
struct LinuxTray {
    icon: ksni::Icon,
    png: image::RgbaImage,
    now: Now,
    /// The Launch at login item's tick.
    autostart: bool,
    online: std::sync::Arc<AtomicBool>,
    wake: Box<dyn Fn() + Send + Sync>,
    turn: Box<dyn Fn(f32) + Send + Sync>,
    wheel: Wheel,
}

/// Reads the desktop's scrolls over the icon.
#[cfg(target_os = "linux")]
#[derive(Default)]
struct Wheel {
    /// Whether they are Qt's (see `notches`).
    qt: bool,
    /// When the last one came, and when the last one that counted did.
    last: Option<(std::time::Instant, std::time::Instant)>,
}

#[cfg(target_os = "linux")]
impl Wheel {
    /// Scrolls closer together than this are a touchpad's: it sends one a frame, and a wheel
    /// turned by hand is slower.
    const SWIPE: std::time::Duration = std::time::Duration::from_millis(30);
    /// How often a swipe counts as a notch.
    const SWIPE_NOTCH: std::time::Duration = std::time::Duration::from_millis(150);

    /// How many notches up a scroll at `now` is. Desktops don't agree on it: the Qt ones
    /// (KDE, LXQt) pass on Qt's 120 a notch, up positive, and a touchpad's or a fine wheel's
    /// share of that; the others (Waybar, Sway, GNOME's extension) 1 a notch, up negative.
    /// `qt` starts as what the desktop is, and a delta too large for the others settles it.
    ///
    /// GNOME's extension rounds a touchpad's slightest move up to a whole notch, dozens a
    /// swipe, so outside Qt a swipe counts one now and then.
    fn notches(&mut self, delta: i32, now: std::time::Instant) -> f32 {
        self.qt |= delta.unsigned_abs() >= 15;
        if self.qt {
            return delta as f32 / 120.0;
        }
        // The extension rounds a slight move down to 0: part of the swipe, but not its notch.
        if delta == 0 {
            self.last = self.last.map(|(_, counted)| (now, counted));
            return 0.0;
        }
        let up = -(delta as f32);
        let Some((came, counted)) = self.last else {
            self.last = Some((now, now));
            return up;
        };
        let swipe = now.duration_since(came) < Self::SWIPE;
        if swipe && now.duration_since(counted) < Self::SWIPE_NOTCH {
            self.last = Some((now, counted));
            return 0.0;
        }
        self.last = Some((now, now));
        if swipe { up.clamp(-1.0, 1.0) } else { up }
    }
}

#[cfg(target_os = "linux")]
impl LinuxTray {
    fn new(png: image::RgbaImage, playing: bool, autostart: bool, online: std::sync::Arc<AtomicBool>, wake: impl Fn() + Send + Sync + 'static, turn: impl Fn(f32) + Send + Sync + 'static) -> Self {
        let (width, height) = png.dimensions();
        // ksni expects ARGB32 in network byte order.
        let mut argb = Vec::with_capacity((width * height * 4) as usize);
        for p in png.pixels() {
            let [r, g, b, a] = p.0;
            argb.extend_from_slice(&[a, r, g, b]);
        }
        Self {
            icon: ksni::Icon { width: width as i32, height: height as i32, data: argb },
            png,
            now: Now { song: None, playing },
            autostart,
            online,
            wake: Box::new(wake),
            turn: Box::new(turn),
            wheel: Wheel {
                qt: std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|d| d == "KDE" || d == "LXQt")),
                last: None,
            },
        }
    }

    fn push(&self, cmd: Cmd) {
        push(cmd, &self.wake);
    }

    fn set_now(&mut self, now: Now) {
        self.now = now.clone();
        let image = tray_image(self.png.clone(), &now);
        self.icon.data.clear();
        for p in image.pixels() {
            let [r, g, b, a] = p.0;
            self.icon.data.extend_from_slice(&[a, r, g, b]);
        }
    }
}

#[cfg(target_os = "linux")]
impl ksni::Tray for LinuxTray {
    fn id(&self) -> String {
        "bitchord".to_owned()
    }

    fn title(&self) -> String {
        "BitChord".to_owned()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "BitChord".to_owned(),
            description: self.now.song.as_deref().map(tooltip_song).unwrap_or_default(),
            ..Default::default()
        }
    }

    fn watcher_online(&self) {
        log::info!("tray: the desktop has one now");
        self.online.store(true, Ordering::Relaxed);
        (self.wake)();
    }

    /// True: keep the icon ready for when the tray is (back) there.
    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        log::info!("tray: the desktop has none now ({reason:?})");
        self.online.store(false, Ordering::Relaxed);
        (self.wake)();
        true
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.push(Cmd::Click(std::time::Instant::now()));
    }

    fn scroll(&mut self, delta: i32, orientation: ksni::Orientation) {
        if orientation == ksni::Orientation::Vertical {
            (self.turn)(self.wheel.notches(delta, std::time::Instant::now()) * VOLUME_STEP.load(Ordering::Relaxed) as f32 / 100.0);
        }
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        let has_song = self.now.song.is_some();
        let song_label = self.now.song.as_deref().map_or_else(|| crate::tr!("player-nothing-playing").to_owned(), menu_song);
        let play_label = if self.now.playing { crate::tr!("ui-pause") } else { crate::tr!("ui-play") }.to_owned();

        vec![
            StandardItem {
                label: song_label,
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: crate::tr!("window-tray-show").to_owned(),
                activate: Box::new(|t: &mut Self| t.push(Cmd::Show)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: crate::tr!("ui-previous").to_owned(),
                enabled: has_song,
                activate: Box::new(|t: &mut Self| t.push(Cmd::Prev)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: play_label,
                enabled: has_song,
                activate: Box::new(|t: &mut Self| t.push(Cmd::PlayPause)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: crate::tr!("ui-next").to_owned(),
                enabled: has_song,
                activate: Box::new(|t: &mut Self| t.push(Cmd::Next)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: crate::tr!("recognize-song").to_owned(),
                activate: Box::new(|t: &mut Self| t.push(Cmd::Recognize)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: "Launch at login".to_owned(),
                checked: self.autostart,
                activate: Box::new(|t: &mut Self| t.push(Cmd::Autostart)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: crate::tr!("window-quit").to_owned(),
                activate: Box::new(|t: &mut Self| t.push(Cmd::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Queue `cmd` for the UI's frame, and wake it.
pub(crate) fn push(cmd: Cmd, wake: &impl Fn()) {
    INTERACTING.store(true, Ordering::Relaxed);
    PENDING.lock().unwrap().push(cmd);
    wake();
}

#[cfg(not(target_os = "linux"))]
fn interact(wake: &impl Fn()) {
    INTERACTING.store(true, Ordering::Relaxed);
    wake();
}

/// Clicks since the last call.
pub fn take() -> Vec<Cmd> {
    std::mem::take(&mut *PENDING.lock().unwrap())
}

/// The UI may be losing focus because a tray icon or menu is being used.
pub fn interacting() -> bool {
    INTERACTING.load(Ordering::Relaxed)
}

/// The frame that saw the tray interaction has now handled focus and tray commands.
pub fn finish_interaction() {
    INTERACTING.store(false, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_fits_windows() {
        assert_eq!(tooltip(None), "BitChord");
        assert_eq!(tooltip(Some("Song — Artist")), "BitChord\nSong — Artist");
        // Just fits: left as it is.
        let fits = "a".repeat(127 - 9);
        assert_eq!(tooltip(Some(&fits)), format!("BitChord\n{fits}"));
        assert_eq!(tooltip(Some(&"a".repeat(200))), format!("BitChord\n{}…", "a".repeat(117)));
        // Cut between characters, never inside one (an emoji is two UTF-16 ones).
        let emoji = tooltip(Some(&"😀".repeat(100)));
        assert_eq!(emoji, format!("BitChord\n{}…", "😀".repeat(58)));
        assert!(emoji.encode_utf16().count() <= 127);
    }

    /// What `deltas`, that many ms apart, come to in notches up.
    #[cfg(target_os = "linux")]
    fn turned(qt: bool, apart: u64, deltas: &[i32]) -> Vec<f32> {
        let mut wheel = Wheel { qt, last: None };
        let start = std::time::Instant::now();
        let at = |i: usize| start + std::time::Duration::from_millis(apart * i as u64);
        deltas.iter().enumerate().map(|(i, d)| wheel.notches(*d, at(i))).collect()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_notch_over_the_icon_is_one_whichever_way_the_desktop_counts() {
        // Waybar and Sway: up is -1, and two notches can come as one.
        assert_eq!(turned(false, 40, &[-1, 1, -2]), [1.0, -1.0, 2.0]);
        // KDE: up is 120, a touchpad's part of it a part of a notch, however fast they come.
        assert_eq!(turned(true, 8, &[120, -120, 12]), [1.0, -1.0, 0.1]);
        // A Qt panel on another desktop is known by its first notch.
        assert_eq!(turned(false, 8, &[120, 12]), [1.0, 0.1]);
    }

    /// The queued thousandths keep a touchpad's fractional turns: many small ones add
    /// up to what one equivalent large one does, instead of each rounding away.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_touchpads_fractional_turns_add_up_to_a_wheels() {
        *VOLUME_REST.lock().unwrap() = 0.0;
        let small = 1.0 / 120.0 * 0.05; // one Qt frame of a 5% step
        assert_eq!((0..3).map(|_| volume_turned(small)).sum::<i32>(), 1);
        assert_eq!(volume_turned(0.05), 50);
        // Held-back fractions don't spill into an unrelated later turn.
        assert_eq!(volume_turned(1.0), 1000);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_light_swipe_over_the_icon_is_a_few_notches_and_a_wheel_keeps_all_of_its() {
        let sum = |apart, delta| turned(false, apart, &[delta; 20]).iter().sum::<f32>();
        // GNOME's extension sends a whole notch for each frame of a swipe.
        assert_eq!(sum(16, -1), 2.0);
        assert_eq!(sum(8, -1), 2.0);
        // A quicker swipe's are larger, and only its first is taken as sent.
        assert_eq!(sum(16, -3), 4.0);
        // A wheel turned briskly.
        assert_eq!(sum(40, -1), 20.0);
        assert_eq!(sum(40, 1), -20.0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_swipe_down_over_the_icon_counts_though_its_slight_moves_come_as_0() {
        let sum = |apart, deltas: &[i32]| turned(false, apart, deltas).iter().sum::<f32>();
        // A quick one, slight at both ends.
        let quick = [0, 0, 1, 1, 1, 1, 1, 1, 0, 0];
        assert_eq!(sum(8, &quick), -1.0);
        assert_eq!(sum(16, &quick), -1.0);
        // The 0s in a longer one don't stop it from counting on, nor make a wheel of it.
        let long = [&[0, 0][..], &[1, 0].repeat(14), &[0]].concat();
        assert_eq!(sum(8, &long), -2.0);
        assert_eq!(sum(8, &[0; 20]), 0.0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_notch_over_the_icon_is_a_step_of_the_volume_and_sideways_none() {
        use ksni::{Orientation, Tray as _};
        let turned = std::sync::Arc::new(Mutex::new(Vec::new()));
        let t = turned.clone();
        let mut tray = LinuxTray::new(image::RgbaImage::new(1, 1), false, false, Default::default(), || {}, move |by| t.lock().unwrap().push(by));
        VOLUME_STEP.store(5, Ordering::Relaxed);
        tray.scroll(120, Orientation::Horizontal);
        tray.scroll(120, Orientation::Vertical);
        assert_eq!(*turned.lock().unwrap(), [0.05]);
    }

    #[test]
    fn menu_song_stays_narrow() {
        assert_eq!(menu_song("Song — Artist"), "Song — Artist");
        let fits = "a".repeat(60);
        assert_eq!(menu_song(&fits), fits);
        assert_eq!(menu_song(&"a".repeat(200)), format!("{}…", "a".repeat(59)));
        // An emoji made of several characters, and a letter with its accent apart, stay whole.
        let family = "👨‍👩‍👧";
        assert_eq!(menu_song(&family.repeat(100)), format!("{}…", family.repeat(59)));
        let e = "e\u{301}";
        assert_eq!(menu_song(&e.repeat(100)), format!("{}…", e.repeat(59)));
        // No space left hanging before the "…".
        assert_eq!(menu_song(&format!("{} b{}", "a".repeat(58), "c".repeat(50))), format!("{}…", "a".repeat(58)));
    }

    #[test]
    fn state_badge_has_separate_pause_bars_and_a_pointed_play_triangle() {
        let base = image::RgbaImage::from_pixel(32, 32, image::Rgba([0, 120, 80, 255]));
        let paused = state_badge(base.clone(), true);
        let play = state_badge(base, false);
        let white = |image: &image::RgbaImage, x, y| image.get_pixel(x, y).0 == [255, 255, 255, 255];

        // The gap between the bars remains the dark badge at the glyph's centre.
        assert!(!white(&paused, 24, 24));
        assert!(white(&paused, 21, 24));
        assert!(white(&paused, 27, 24));

        // The play glyph keeps a straight left edge and narrows only on the right.
        assert!(white(&play, 21, 20));
        assert!(white(&play, 21, 24));
        assert!(!white(&play, 20, 24));
        assert!(!white(&play, 26, 22));
        assert_eq!(paused.dimensions(), play.dimensions());

        // Both glyphs stay inside the dark disc at the tray's sizes.
        for side in [16, 24, 32] {
            let base = image::RgbaImage::from_pixel(side, side, image::Rgba([0, 120, 80, 255]));
            let (centre, radius) = (side as f32 * 0.76, side as f32 * 0.235);
            for playing in [true, false] {
                let badge = state_badge(base.clone(), playing);
                let mut drawn = 0;
                for (x, y, _) in badge.enumerate_pixels().filter(|(x, y, _)| white(&badge, *x, *y)) {
                    let (dx, dy) = (x as f32 + 0.5 - centre, y as f32 + 0.5 - centre);
                    assert!(dx * dx + dy * dy <= radius * radius, "{side} px, playing {playing}: ({x}, {y}) is outside the disc");
                    drawn += 1;
                }
                assert!(drawn > 0);
            }
        }
    }

    #[test]
    fn tray_badge_is_hidden_without_a_loaded_song() {
        let base = image::RgbaImage::from_pixel(32, 32, image::Rgba([0, 120, 80, 255]));
        assert_eq!(tray_image(base.clone(), &Now::default()), base);
        assert_ne!(tray_image(base, &Now { song: Some("Song".to_owned()), playing: false }), image::RgbaImage::from_pixel(32, 32, image::Rgba([0, 120, 80, 255])));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_bus_keeps_the_setting_from_working() {
        assert!(failed(ksni::Error::WontShow).downcast_ref::<Unsupported>().is_some());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_icon_follows_the_desktops_tray() {
        use ksni::Tray as _;
        let online = std::sync::Arc::new(AtomicBool::new(true));
        let tray = LinuxTray::new(image::RgbaImage::new(1, 1), false, false, online.clone(), || {}, |_| {});
        // Stays ready for the tray to come back.
        assert!(tray.watcher_offline(ksni::OfflineReason::No));
        assert!(!online.load(Ordering::Relaxed));
        tray.watcher_online();
        assert!(online.load(Ordering::Relaxed));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_tooltip_has_the_name_once_and_the_song_as_written() {
        use ksni::Tray as _;
        let mut tray = LinuxTray::new(image::RgbaImage::new(1, 1), false, false, Default::default(), || {}, |_| {});
        assert_eq!((tray.tool_tip().title.as_str(), tray.tool_tip().description.as_str()), ("BitChord", ""));
        tray.now.song = Some("This & That — Artist".to_owned());
        assert_eq!(tray.tool_tip().description, "This & That — Artist");
        tray.now.song = Some("<b>This</b> & That — Artist".to_owned());
        assert_eq!(tray.tool_tip().description, "&lt;b&gt;This&lt;/b&gt; &amp; That — Artist");
    }
}
