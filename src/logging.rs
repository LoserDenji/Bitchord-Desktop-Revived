//! File logging on every platform, for reports that come in after the fact.
//!
//! The app writes `bitchord.log` beside its settings (see `data_dir`), keeping the
//! previous run as `bitchord.prev.log` — the run that crashed is the interesting one,
//! and it must survive the relaunch. Warnings and errors land there from every part
//! of the app, panics included, so a silent "it just disappeared" report comes with
//! evidence. The sign-in webview children log to their own file, since they are
//! separate processes that outlive the user's patience for watching them.
//!
//! `RUST_LOG` (or `YTM_DEFAULT_LOG` for a test build) picks the filter as usual;
//! `YTM_LOG=<path>` sends the main log somewhere else instead.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Where and how the logger writes.
enum Kind {
    /// The main app: rotate the last run's log aside and start a fresh one.
    Main,
    /// A webview child (`login` / `spotify` / `turnstile`): append to its own file.
    Child(&'static str),
    /// A dev run with `YTM_LOG=<path>`: exactly there, no rotation.
    Dev(PathBuf),
}

/// Log to `dir/bitchord.log`, with the last run kept beside it as `.prev.log`.
pub fn init(dir: &Path) {
    // Dev hook: YTM_LOG=<path> logs there (test runs beside a running copy); an empty
    // value is no override, so the main log takes it back.
    match std::env::var_os("YTM_LOG").filter(|p| !p.is_empty()) {
        Some(path) => setup(dir, Kind::Dev(path.into())),
        None => setup(dir, Kind::Main),
    }
}

/// Log to `dir/bitchord-<tag>.log` (appended across runs), for a child process.
pub fn init_child(dir: &Path, tag: &'static str) {
    setup(dir, Kind::Child(tag));
}

fn setup(dir: &Path, kind: Kind) {
    // Where this run's log goes, and what to say about it in the banner.
    let (file, path_note) = match &kind {
        Kind::Main => {
            let _ = std::fs::create_dir_all(dir);
            let path = dir.join("bitchord.log");
            // The last run's log too: reopening the app after a problem would otherwise
            // wipe it. Held open by nobody (single instance) — but a copy frozen from an
            // earlier crash may still have it, and then this run simply starts fresh.
            let _ = std::fs::rename(&path, dir.join("bitchord.prev.log"));
            match std::fs::File::create(&path) {
                Ok(f) => (Some(f), path.display().to_string()),
                Err(e) => (None, format!("nowhere (couldn't create {}: {e})", path.display())),
            }
        }
        Kind::Child(tag) => {
            let _ = std::fs::create_dir_all(dir);
            let path = dir.join(format!("bitchord-{tag}.log"));
            match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                Ok(f) => (Some(f), path.display().to_string()),
                Err(e) => (None, format!("nowhere (couldn't open {}: {e})", path.display())),
            }
        }
        Kind::Dev(path) => {
            // The override may name a directory that doesn't exist yet.
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                let _ = std::fs::create_dir_all(parent);
            }
            match std::fs::File::create(path) {
                Ok(f) => (Some(f), path.display().to_string()),
                Err(e) => (None, format!("nowhere (couldn't create {}: {e})", path.display())),
            }
        }
    };

    let mut builder = env_logger::Builder::from_env(
        // A test build can be made more talkative: YTM_DEFAULT_LOG=warn,bitchord=debug cargo build.
        // The Discord crate warns on every failed connect, and we retry every 15 s while Discord
        // is closed, which would bury the rest of the log.
        env_logger::Env::default().default_filter_or(option_env!("YTM_DEFAULT_LOG").unwrap_or("warn,bitchord=info,discord_rich_presence=error")),
    );
    match file {
        // Debug builds echo to the terminal as well (`cargo run` still talks); release
        // builds have no console on Windows, where writing to stderr just fails quietly.
        // The file goes through `Private`: the log is attached to bug reports, which
        // anyone can read.
        Some(f) => {
            let home = directories::BaseDirs::new().map(|d| d.home_dir().to_string_lossy().into_owned()).unwrap_or_default();
            builder.target(env_logger::Target::Pipe(Box::new(Tee { file: Private { to: f, home }, stderr: cfg!(debug_assertions), complained: false })))
        }
        None => builder.target(env_logger::Target::Stderr),
    };
    // try_init, not init: a second setup in one process (a test, say) must not
    // take the app down over a logger that is already there.
    let _ = builder.try_init();

    // A panic while the window is up, or while hidden in the tray, used to vanish with
    // the window (release builds have no console): put it in the log before dying.
    let next = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("<unnamed>");
        log::error!("panic on thread {name}: {info}");
        next(info);
    }));

    let args: Vec<String> = std::env::args().collect();
    log::info!(
        "=== BitChord {} ({}/{}) ===",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    log::info!("log: {path_note}; data: {}", dir.display());
    log::info!("args: {args:?}");
    #[cfg(windows)]
    log_native_crashes();
}

/// A crash in native code (a graphics or audio driver, a C library) isn't a panic: Windows
/// ends the app, and only Event Viewer says why. This puts the error and the DLL
/// it was in into the log first, then lets Windows carry on as before.
#[cfg(windows)]
fn log_native_crashes() {
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
    use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW};
    unsafe extern "system" fn crashed(info: *const EXCEPTION_POINTERS) -> i32 {
        // SAFETY: Windows hands over valid pointers (or null); the module lookup only reads.
        unsafe {
            if let Some(rec) = info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) {
                let at = rec.ExceptionAddress as usize;
                let mut module = HMODULE::default();
                let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
                let (dll, offset) = if GetModuleHandleExW(flags, windows::core::PCWSTR(at as *const u16), &mut module).is_ok() {
                    let mut name = [0u16; 260];
                    let n = GetModuleFileNameW(Some(module), &mut name) as usize;
                    (String::from_utf16_lossy(&name[..n]), at - module.0 as usize)
                } else {
                    ("unknown module".to_owned(), at)
                };
                log::error!("crash: exception {:#010x} in {dll} at +{offset:#x}", rec.ExceptionCode.0 as u32);
                log::logger().flush();
            }
        }
        // EXCEPTION_CONTINUE_SEARCH: Windows ends the app and records it, as without this.
        0
    }
    // SAFETY: a plain function pointer, set once at startup.
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
}

/// Writes what it's given to `to` without what's the user's own: the log is attached to bug
/// reports, which anyone can read. The home folder, often named for its owner, is `~`, and the
/// addresses in network errors, which have the title a lyrics search was for, are left out.
struct Private<W> {
    to: W,
    home: String,
}

impl<W: std::io::Write> std::io::Write for Private<W> {
    /// The logger hands over a whole line at a time.
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut line = crate::ui::without_urls(String::from_utf8_lossy(buf).into_owned());
        if self.home.len() > 1 {
            // As it is, as a file's address has it, and as `{:?}` writes it — quotes off.
            let escaped = format!("{:?}", self.home);
            for home in [self.home.replace('\\', "\\\\"), self.home.replace('\\', "/"), self.home.clone(), escaped[1..escaped.len() - 1].to_owned()] {
                swap_home(&mut line, &home);
            }
        }
        self.to.write_all(line.as_bytes())?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.to.flush()
    }
}

/// `home` becomes `~` wherever it names a whole path part, never the start of a longer
/// one: `/home/zoe` must not eat `/home/zoe2`.
fn swap_home(line: &mut String, home: &str) {
    let mut at = 0;
    while let Some(found) = line[at..].find(home) {
        let i = at + found;
        let after = &line[i + home.len()..];
        // A part ends at a separator (or a Debug-written path's closing quote).
        if after.is_empty() || matches!(after.chars().next(), Some('/' | '\\' | '"')) {
            line.replace_range(i..i + home.len(), "~");
        }
        at = i + 1;
    }
}

/// A log writer that goes to the file, and to stderr as well where that can be seen.
struct Tee<W> {
    file: W,
    stderr: bool,
    /// Set after the first failed write, so a full disk is complained about once
    /// instead of once per line.
    complained: bool,
}

impl<W: std::io::Write> Write for Tee<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.stderr {
            let _ = std::io::stderr().write_all(buf);
            let _ = std::io::stderr().flush();
        }
        match self.file.write_all(buf).and_then(|_| self.file.flush()) {
            Ok(()) => self.complained = false,
            Err(e) => {
                // Never take the logger down with the file: say it once on stderr.
                if !self.complained {
                    self.complained = true;
                    let _ = std::io::stderr().write_all(format!("bitchord: log file write failed: {e}\n").as_bytes());
                }
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let _ = self.file.flush();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Private;
    use std::path::Path;

    #[test]
    fn the_log_leaves_out_the_users_home_and_searches() {
        use std::io::Write;
        let logged = |home: &str, line: &str| {
            let mut log = Private { to: Vec::new(), home: home.into() };
            log.write_all(line.as_bytes()).unwrap();
            String::from_utf8(log.to).unwrap()
        };
        let home = r"C:\Users\Zoë";
        assert_eq!(logged(home, "saved C:\\Users\\Zoë\\Music\\a.opus, Zoë\n"), "saved ~\\Music\\a.opus, Zoë\n");
        assert_eq!(logged(home, &format!("{:?}", Path::new(r"C:\Users\Zoë\a"))), r#""~\\a""#);
        assert_eq!(logged(home, "file:///C:/Users/Zoë/a"), "file:///~/a");
        assert_eq!(logged("/home/zoe", "open /home/zoe/.local/share: denied"), "open ~/.local/share: denied");
        assert_eq!(logged("/home/zoe", "lrclib: timed out for url (https://a.example/s?track_name=Song)\n"), "lrclib: timed out\n");
        // A home with a quote in it: `{:?}` spells it out escaped, and that spelling
        // is what a logged path carries.
        assert_eq!(logged("/home/zo\"e", "open /home/zo\"e/x: denied"), "open ~/x: denied");
        assert_eq!(logged("/home/zo\"e", &format!("{:?}", Path::new("/home/zo\"e/x"))), "\"~/x\"");
        // A home is a whole path part: /home/zoe2 is not /home/zoe's.
        assert_eq!(logged("/home/zoe", "open /home/zoe2/x: denied"), "open /home/zoe2/x: denied");
        assert_eq!(logged("/", "a/b"), "a/b");
        assert_eq!(logged("", "a/b"), "a/b");
    }
}
