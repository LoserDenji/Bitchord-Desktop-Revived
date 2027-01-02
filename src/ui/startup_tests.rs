//! Reproduction for the startup regression from the ytm-rs part-2a port (#184): the
//! process runs and the tray icon appears, but the window never shows (eframe shows it
//! only after the first *painted* frame) and the tray menu is dead (the main thread's
//! message pump is stuck). Drives the real `App` — the real `Backend`, the real audio
//! thread, a storage carrying a saved session — through the same first frames eframe
//! would run, with a watchdog so a hang fails the test instead of timing the suite out.
//!
//! `logic` and `ui` are called the way `eframe::EpiIntegration::update` calls them: both
//! inside one `ctx.run_ui` pass. The tray can't exist headless (it needs the message
//! loop), so the tray paths run as they do with the icon unavailable.

use super::*;
use crate::backend::Backend;
use crossbeam_channel::unbounded;
use eframe::Storage as _;

/// Settings as eframe keeps them: strings by key.
struct Strings(std::collections::HashMap<String, String>);

impl Default for Strings {
    fn default() -> Self {
        Self(Default::default())
    }
}

impl eframe::Storage for Strings {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.to_owned(), value);
    }
    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }
    fn flush(&mut self) {}
}

/// The real wiring `main` does, against a throwaway data folder: the backend with its
/// own runtime, an audio handle (no thread: headless has no device, and the App only
/// ever sends to it), and the channels between them. The proxy is pointed at a port
/// nothing listens on, so the fixture never reaches the network — the app's requests
/// fail the way they do offline, and `cargo test` stays hermetic.
pub(super) fn app(storage: Option<&dyn eframe::Storage>) -> (App, egui::Context) {
    let _store = crate::testlock::STORE.lock().unwrap_or_else(|e| e.into_inner());
    // App::new syncs the Start-menu/desktop shortcuts with this exe's icon; pointed at
    // the test binary, that would rewrite the user's real shortcuts (appicon.rs).
    crate::appicon::SKIP_SYNC.store(true, std::sync::atomic::Ordering::Relaxed);
    // One folder per app: tests run side by side.
    let dir = tempfile::Builder::new().prefix("bitchord-startup-").tempdir().unwrap().keep();
    let (resp_tx, resp_rx) = unbounded();
    let (_audio_event_tx, audio_rx) = unbounded();
    let (_media_tx, media_rx) = unbounded();
    let ctx = egui::Context::default();
    let audio = crate::audio::AudioHandle::stand_in();
    crate::proxy::init_hermetic();
    let backend = {
        let ctx = ctx.clone();
        Backend::new(dir, resp_tx, audio.clone(), std::sync::Arc::new(move || ctx.request_repaint())).unwrap()
    };
    egui_extras::install_image_loaders(&ctx);
    ctx.add_bytes_loader(std::sync::Arc::new(crate::images::HttpImages::new(backend.clone())));
    let glass = glass::Glass::install(&ctx, None, None);
    let mut app = App::new(
        backend,
        audio,
        Channels { resp_rx, audio_rx, media_rx },
        None,
        None,
        glass,
        false,
        storage,
    );
    // No tray icon anywhere: on a developer's desktop the test would otherwise put a
    // live one in the notification area (Linux starts GTK for it), and on macOS AppKit
    // only lets the main thread create the menu, which a test thread isn't. "Close to
    // tray" stays as saved — the deadlock under test doesn't depend on the tray.
    app.test_without_tray_icon();
    // Fonts and theme the way the first frame finds them.
    crate::theme::install_fonts(&ctx, "");
    crate::theme::install_style(&ctx);
    app.apply_visual(Some(&ctx));
    (app, ctx)
}

/// One eframe-style frame: `logic` then `ui` in one `run_ui` pass, like
/// `EpiIntegration::update`. Returns the pass's full output for inspection.
fn frame(app: &mut App, ctx: &egui::Context, n: u64, focused: bool) -> egui::FullOutput {
    let input = egui::RawInput {
        time: Some(n as f64 * 0.016),
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
        focused,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        let mut frame = eframe::Frame::_new_kittest();
        eframe::App::logic(app, ui.ctx(), &mut frame);
        eframe::App::ui(app, ui, &mut frame);
    });
    out.textures_delta.clear();
    out
}

/// Fails the test (and aborts the process, since a stuck frame can't return) if the
/// watched closure doesn't finish in `secs`.
fn watched<T>(what: &'static str, secs: u64, f: impl FnOnce() -> T) -> T {
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watch = std::sync::Arc::clone(&done);
    std::thread::spawn(move || {
        for _ in 0..secs * 10 {
            if watch.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        // The frame may have finished while the last sleep ran: look once more before
        // taking the whole test process down.
        if watch.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        eprintln!("STARTUP TEST: stuck in {what}");
        std::process::abort();
    });
    let out = f();
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    out
}

#[test]
fn the_first_frames_run_with_a_saved_session_and_close_to_tray() {
    // A session like a real listener's: a queue, a position, "Close to tray" on, and the
    // settings that survived the merge's conflict resolution.
    let mut storage = Strings::default();
    storage.set_string(SESSION_KEY, r#"{"queue":[{"id":"dQw4w9WgXcQ","title":"Never Gonna Give You Up","artists":[{"id":"UCuAXFkgsw1L7xaCfnd5JJOw","name":"Rick Astley"}],"album":{"id":"MPWtSPD-0t","name":"Whenever You Need Somebody"},"duration":213,"thumbs":[{"url":"https://i.ytimg.com/vi/dQw4w9WgXcQ/hq720.jpg","width":720,"height":720}],"track_nr":1,"plays":null}],"index":0,"position_ms":42000,"duration_ms":213000,"source_title":"Whenever You Need Somebody"}"#.into());
    storage.set_string("close_to_tray", "1".into());
    storage.set_string("audio_cache", "1".into());
    storage.set_string("audio_cache_gb", "5".into());
    storage.set_string("download_format", "mp3".into());
    storage.set_string("resume_on_open", "1".into());
    let (mut app, ctx) = app(Some(&storage));

    // First frame — unfocused, as a window that hasn't been shown yet is.
    watched("the first frame", 20, || {
        frame(&mut app, &ctx, 0, false);
    });
    // The frames after it, focused like the window coming up, and a couple more so a
    // repaint storm or a loop that only shows on a later pass is caught too.
    for n in 1..5 {
        watched("a later frame", 20, || {
            frame(&mut app, &ctx, n, n >= 2);
        });
    }
    // What a stuck first frame would strand: the window would never have been shown.
    // eframe asks the viewport for `Visible(true)` only via `post_rendering`; here the
    // pass having run at all is the point, plus the app must not have hidden itself.
    assert!(!app.hidden_to_tray, "a plain start must not hide the window");
}

/// Autoplay's radio fails quietly, but the app waits for it: it has to hear back.
#[test]
fn a_failed_autoplay_radio_still_answers() {
    use crate::backend::{Req, Resp};
    let (app, _ctx) = app(None);
    app.backend.request(Req::AutoRadio { ask: 7, seed: "dQw4w9WgXcQ".into(), song_of: None, taste: Default::default() });
    // the built-in retries take about ten seconds
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match app.ch.resp_rx.recv_deadline(until).expect("no answer to the autoplay radio") {
            Resp::Radio { ask, seed, autoplay, .. } => {
                assert_eq!((ask, seed.as_str(), autoplay), (7, "dQw4w9WgXcQ", true));
                return;
            }
            Resp::RadioFailed { error, .. } => panic!("shown to the listener: {error}"),
            Resp::Error(e) => assert!(!e.starts_with("Loading radio"), "shown to the listener: {e}"),
            _ => {}
        }
    }
}
