//! Keeps the computer awake while something plays: no sleep while music plays, and no
//! screen blanking or lock either while a music video is on show (#111), or for any
//! song with Settings › Playback › Keep the screen on while music plays.
//!
//! A worker thread holds the request: on Linux it's a D-Bus call that can take a while,
//! and on Windows the request belongs to the thread that made it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};

/// How awake to keep the computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Keep {
    Nothing,
    /// No sleep: music.
    System,
    /// No sleep, and the screen stays on and unlocked: a video, or any song with
    /// `screen_on`.
    Display,
}

impl Keep {
    pub fn of(playing: bool, video: bool, screen_on: bool) -> Self {
        match (playing, video || screen_on) {
            (false, _) => Self::Nothing,
            (true, false) => Self::System,
            (true, true) => Self::Display,
        }
    }

    fn code(self) -> u32 {
        match self {
            Keep::Nothing => 0,
            Keep::System => 1,
            Keep::Display => 2,
        }
    }

    fn from_code(code: u32) -> Self {
        match code {
            1 => Keep::System,
            2 => Keep::Display,
            _ => Keep::Nothing,
        }
    }
}

/// How long a step down waits before it's taken: between songs, or for a skip, the
/// player stops only for a moment.
const GRACE: Duration = Duration::from_secs(3);
/// How often a level the worker couldn't acquire is asked for again, and how many
/// sends one wanted level gets before the asking stops (a new want retries afresh):
/// a portal that isn't up at login comes up, but a refusal isn't hammered forever.
const RETRY_WAIT: Duration = Duration::from_secs(10);
const MAX_SENDS: u32 = 5;

/// What playing reads as in the OS's list of what keeps it awake.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn reason() -> &'static str {
    "Playing music"
}

pub struct Awake {
    tx: Sender<Keep>,
    sent: Keep,
    /// The level the worker last acquired successfully.
    acquired: Arc<AtomicU32>,
    attempts: u32,
    retry_at: Option<Instant>,
}

impl Awake {
    pub fn spawn() -> Option<Self> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let acquired = Arc::new(AtomicU32::new(Keep::Nothing.code()));
        let reported = acquired.clone();
        std::thread::Builder::new()
            .name("awake".into())
            .spawn(move || {
                // A unit struct only on some systems.
                #[allow(clippy::default_constructed_unit_structs)]
                let mut hold = os::Hold::default();
                run(&rx, GRACE, &reported, |keep| hold.set(keep));
            })
            .map_err(|e| log::warn!("keep awake: couldn't start the worker: {e}"))
            .ok()?;
        Some(Self { tx, sent: Keep::Nothing, acquired, attempts: 0, retry_at: None })
    }

    /// Called every frame. Only changes go to the worker — plus, boundedly and
    /// throttled, a level it couldn't acquire, so a failed request is retried
    /// instead of being recorded as held and never asked for again.
    pub fn set(&mut self, keep: Keep) {
        let acquired = Keep::from_code(self.acquired.load(Ordering::Relaxed));
        if keep == self.sent && keep == acquired {
            self.attempts = 0;
            self.retry_at = None;
            return;
        }
        if keep != self.sent {
            self.sent = keep;
            self.attempts = 0;
            self.retry_at = None;
        }
        if self.attempts >= MAX_SENDS || self.retry_at.is_some_and(|t| Instant::now() < t) {
            return;
        }
        self.attempts += 1;
        self.retry_at = Some(Instant::now() + RETRY_WAIT);
        let _ = self.tx.send(keep);
    }
}

/// Takes each wanted level as it comes, a step down only once it has lasted `grace`.
/// A level is held (and reported) only once acquiring it worked. Ends when the app
/// does, which lets go of whatever is held.
fn run(rx: &Receiver<Keep>, grace: Duration, acquired: &AtomicU32, mut apply: impl FnMut(Keep) -> bool) {
    let mut held = Keep::Nothing;
    while let Ok(mut want) = rx.recv() {
        while want < held {
            match rx.recv_timeout(grace) {
                Ok(k) => want = k,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        if want != held {
            log::debug!("keep awake: {want:?}");
            if apply(want) {
                held = want;
                acquired.store(want.code(), Ordering::Relaxed);
            }
        }
    }
}

#[cfg(windows)]
mod os {
    use super::Keep;
    use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};

    /// The thread's execution state, which Windows drops when the thread ends.
    #[derive(Default)]
    pub struct Hold;

    impl Hold {
        pub fn set(&mut self, keep: Keep) -> bool {
            let flags = match keep {
                Keep::Nothing => ES_CONTINUOUS,
                Keep::System => ES_CONTINUOUS | ES_SYSTEM_REQUIRED,
                Keep::Display => ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED,
            };
            let ok = unsafe { SetThreadExecutionState(flags) }.0 != 0;
            if !ok {
                log::warn!("keep awake: SetThreadExecutionState failed");
            }
            ok
        }
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::ffi::{CStr, c_char, c_void};

    use super::{Keep, reason};

    type CFStringRef = *const c_void;
    const UTF8: u32 = 0x0800_0100;
    const ASSERTION_ON: u32 = 255;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, encoding: u32) -> CFStringRef;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(kind: CFStringRef, level: u32, name: CFStringRef, id: *mut u32) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    /// The power assertion held, if any.
    #[derive(Default)]
    pub struct Hold(Option<u32>);

    impl Hold {
        pub fn set(&mut self, keep: Keep) -> bool {
            let new = match keep {
                Keep::Nothing => None,
                Keep::System => assert(c"PreventUserIdleSystemSleep"),
                Keep::Display => assert(c"PreventUserIdleDisplaySleep"),
            };
            let acquired = keep == Keep::Nothing || new.is_some();
            if let Some(id) = std::mem::replace(&mut self.0, new) {
                unsafe { IOPMAssertionRelease(id) };
            }
            acquired
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            self.set(Keep::Nothing);
        }
    }

    fn assert(kind: &CStr) -> Option<u32> {
        let reason = std::ffi::CString::new(reason()).ok()?;
        unsafe {
            let kind = CFStringCreateWithCString(std::ptr::null(), kind.as_ptr(), UTF8);
            let name = CFStringCreateWithCString(std::ptr::null(), reason.as_ptr(), UTF8);
            let mut id = 0;
            let ok = !kind.is_null() && !name.is_null() && IOPMAssertionCreateWithName(kind, ASSERTION_ON, name, &mut id) == 0;
            for s in [kind, name].into_iter().filter(|s| !s.is_null()) {
                CFRelease(s);
            }
            if !ok {
                log::warn!("keep awake: IOPMAssertionCreateWithName failed");
            }
            ok.then_some(id)
        }
    }
}

/// The desktop portal's Inhibit, which works on Wayland and in a Flatpak. Without one:
/// logind's idle lock against sleep, and the screensaver's Inhibit for a video.
#[cfg(target_os = "linux")]
mod os {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    use dbus::Path;
    use dbus::arg::{OwnedFd, PropMap, Variant};
    use dbus::blocking::Connection;
    use dbus::message::MatchRule;

    use super::{Keep, reason};

    const TIMEOUT: Duration = Duration::from_secs(5);
    const NO_ANSWER: u32 = u32::MAX;
    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    const SCREENSAVER: &str = "org.freedesktop.ScreenSaver";

    /// The session bus stays open while anything is held: the portal and the screensaver
    /// let go of an app's requests when its connection closes.
    #[derive(Default)]
    pub struct Hold {
        bus: Option<Connection>,
        portal: Option<Path<'static>>,
        screensaver: Option<u32>,
        logind: Option<OwnedFd>,
    }

    impl Hold {
        /// The new request goes in before the old one goes, so nothing lapses between.
        /// Whether anything is held at the wanted level afterwards.
        pub fn set(&mut self, keep: Keep) -> bool {
            if self.bus.is_none() {
                self.bus = Connection::new_session().map_err(|e| log::warn!("keep awake: no session bus: {e}")).ok();
            }
            let (portal, screensaver) = (self.portal.take(), self.screensaver.take());
            let logind = self.logind.take();
            if keep != Keep::Nothing {
                self.take(keep);
            }
            let acquired = keep == Keep::Nothing || self.portal.is_some() || self.screensaver.is_some() || self.logind.is_some();
            let Some(bus) = &self.bus else { return acquired };
            if let Some(handle) = portal {
                let _: Result<(), _> = bus.with_proxy(PORTAL, handle, TIMEOUT).method_call("org.freedesktop.portal.Request", "Close", ());
            }
            if let Some(cookie) = screensaver {
                let _: Result<(), _> = bus.with_proxy(SCREENSAVER, "/org/freedesktop/ScreenSaver", TIMEOUT).method_call(SCREENSAVER, "UnInhibit", (cookie,));
            }
            drop(logind);
            acquired
        }

        fn take(&mut self, keep: Keep) {
            if let Some(bus) = &self.bus {
                match portal(bus, keep) {
                    Ok(handle) => {
                        self.portal = Some(handle);
                        return;
                    }
                    Err(e) => log::debug!("keep awake: no portal: {e}"),
                }
                if keep == Keep::Display {
                    let screensaver = bus.with_proxy(SCREENSAVER, "/org/freedesktop/ScreenSaver", TIMEOUT);
                    match screensaver.method_call(SCREENSAVER, "Inhibit", ("BitChord", reason())) {
                        Ok((cookie,)) => self.screensaver = Some(cookie),
                        Err(e) => log::debug!("keep awake: no screensaver: {e}"),
                    }
                }
            }
            let logind = Connection::new_system().and_then(|c| {
                c.with_proxy("org.freedesktop.login1", "/org/freedesktop/login1", TIMEOUT)
                    .method_call("org.freedesktop.login1.Manager", "Inhibit", ("idle", "BitChord", reason(), "block"))
                    .map(|(fd,)| fd)
            });
            match logind {
                Ok(fd) => self.logind = Some(fd),
                Err(e) => log::warn!("keep awake: nothing to ask: {e}"),
            }
        }
    }

    /// Suspend, and idle (the screen blanking and locking) for a video. A desktop that
    /// can't do that says so only after the call, in a Response, which a success doesn't
    /// get: no answer in the time a call has is a yes. The request holds meanwhile, and
    /// only this thread waits.
    fn portal(bus: &Connection, keep: Keep) -> Result<Path<'static>, dbus::Error> {
        let mut matches = Vec::new();
        let asked = ask_portal(bus, keep, &mut matches);
        for token in matches {
            let _ = bus.remove_match(token);
        }
        asked
    }

    fn ask_portal(bus: &Connection, keep: Keep, matches: &mut Vec<dbus::channel::Token>) -> Result<Path<'static>, dbus::Error> {
        static TOKENS: AtomicU32 = AtomicU32::new(0);
        let flags: u32 = if keep == Keep::Display { 4 | 8 } else { 4 };
        let answer = Arc::new(AtomicU32::new(NO_ANSWER));
        let listen = |path: Path<'static>| {
            let seen = answer.clone();
            let rule = MatchRule::new_signal("org.freedesktop.portal.Request", "Response").with_path(path);
            bus.add_match(rule, move |(code,): (u32,), _, _| {
                seen.store(code, Ordering::Relaxed);
                true
            })
        };
        // The request's path follows from its token, so the answer is listened for before
        // the call: a quick refusal can't come first and go unheard.
        let token = format!("bitchord_{}", TOKENS.fetch_add(1, Ordering::Relaxed));
        let sender = bus.unique_name().trim_start_matches(':').replace('.', "_");
        let expected = Path::new(format!("/org/freedesktop/portal/desktop/request/{sender}/{token}")).map_err(|e| dbus::Error::new_failed(&e))?;
        matches.push(listen(expected.clone())?);
        let mut options = PropMap::new();
        options.insert("reason".into(), Variant(Box::new(reason().to_owned())));
        options.insert("handle_token".into(), Variant(Box::new(token)));
        let (handle,): (Path<'static>,) =
            bus.with_proxy(PORTAL, "/org/freedesktop/portal/desktop", TIMEOUT).method_call("org.freedesktop.portal.Inhibit", "Inhibit", ("", flags, options))?;
        // A portal older than 0.9 picks a path of its own.
        if handle != expected {
            matches.push(listen(handle.clone())?);
        }
        let until = Instant::now() + TIMEOUT;
        while answer.load(Ordering::Relaxed) == NO_ANSWER
            && let Some(left) = until.checked_duration_since(Instant::now())
        {
            bus.process(left)?;
        }
        match answer.load(Ordering::Relaxed) {
            0 | NO_ANSWER => Ok(handle),
            code => {
                // A refused request stays on the portal until it's closed.
                let _: Result<(), _> = bus.with_proxy(PORTAL, handle, TIMEOUT).method_call("org.freedesktop.portal.Request", "Close", ());
                Err(dbus::Error::new_failed(&format!("refused ({code})")))
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod os {
    use super::Keep;

    #[derive(Default)]
    pub struct Hold;

    impl Hold {
        pub fn set(&mut self, _: Keep) -> bool {
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Waits well inside or well past the grace, so a slow or busy runner (macOS's
    // sleeps can overshoot by tens of milliseconds) doesn't change the outcome.
    const GRACE_MS: u64 = 200;
    const SHORT: u64 = 10;
    const LONG: u64 = 600;

    fn applied(sends: &[(Keep, u64)]) -> Vec<Keep> {
        applied_failing(sends, 0)
    }

    /// `applied`, but the first `failures` acquisitions fail.
    fn applied_failing(sends: &[(Keep, u64)], failures: u32) -> Vec<Keep> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let sends = sends.to_vec();
        let sender = std::thread::spawn(move || {
            for (k, wait) in sends {
                std::thread::sleep(Duration::from_millis(wait));
                tx.send(k).unwrap();
            }
            // Long enough for the last step down to be taken, then the app quits.
            std::thread::sleep(Duration::from_millis(LONG));
        });
        let mut got = vec![];
        let mut tried = 0u32;
        let acquired = AtomicU32::new(Keep::Nothing.code());
        run(&rx, Duration::from_millis(GRACE_MS), &acquired, |k| {
            got.push(k);
            tried += 1;
            tried > failures
        });
        sender.join().unwrap();
        got
    }

    #[test]
    fn playing_and_videos_keep_it_awake() {
        assert_eq!(Keep::of(false, true, false), Keep::Nothing);
        assert_eq!(Keep::of(true, false, false), Keep::System);
        assert_eq!(Keep::of(true, true, false), Keep::Display);
        // Keep the screen on: a song keeps it on too, and nothing when paused.
        assert_eq!(Keep::of(true, false, true), Keep::Display);
        assert_eq!(Keep::of(true, true, true), Keep::Display);
        assert_eq!(Keep::of(false, false, true), Keep::Nothing);
        assert_eq!(Keep::of(false, true, true), Keep::Nothing);
    }

    #[test]
    fn a_failed_acquisition_is_not_recorded_as_held_and_is_retried() {
        use Keep::*;
        // The first ask fails: held stays Nothing, so asking again applies again
        // (and a Nothing after it applies nothing at all).
        assert_eq!(applied_failing(&[(System, 0), (System, SHORT)], 1), [System, System]);
        assert_eq!(applied_failing(&[(System, 0), (Nothing, SHORT)], 1), [System]);
    }

    #[test]
    fn an_unacquired_level_is_resent_boundedly_not_every_frame() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let mut a = Awake { tx, sent: Keep::Nothing, acquired: Arc::new(AtomicU32::new(Keep::Nothing.code())), attempts: 0, retry_at: None };
        a.set(Keep::System);
        a.set(Keep::System);
        assert_eq!(rx.try_recv(), Ok(Keep::System));
        assert!(rx.try_recv().is_err());
        // The wait lapsing each time still stops at the bound.
        for _ in 0..10 {
            a.retry_at = None;
            a.set(Keep::System);
        }
        let mut sent = 1;
        while rx.try_recv().is_ok() {
            sent += 1;
        }
        assert_eq!(sent, MAX_SENDS as usize);
        // Acquired: quiet again.
        a.acquired.store(Keep::System.code(), Ordering::Relaxed);
        a.set(Keep::System);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_step_up_is_taken_at_once_and_a_step_down_once_it_lasts() {
        use Keep::*;
        assert_eq!(applied(&[(System, 0), (Display, 0), (System, LONG), (Nothing, LONG)]), [System, Display, System, Nothing]);
        // Between songs: the pause is over before the grace is.
        assert_eq!(applied(&[(System, 0), (Nothing, SHORT), (System, SHORT)]), [System]);
        // A video closed and opened again just as quickly.
        assert_eq!(applied(&[(Display, 0), (System, SHORT), (Display, SHORT), (Nothing, SHORT)]), [Display, Nothing]);
    }
}
