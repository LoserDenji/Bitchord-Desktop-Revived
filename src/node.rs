//! Node.js for yt-dlp to solve YouTube's challenges with, fetched the first time a song
//! needs it and where there's no Node or Deno installed. yt-dlp solves them with QuickJS
//! too, but at about twice Node's time a song.
//!
//! The newest LTS from nodejs.org's release index, as version managers pick it; checked
//! against the release's SHA-256 sums; only the `node` binary out of the archive kept, in
//! the data folder. Looked at again monthly for a newer LTS. While it downloads (30-40
//! MB), songs play with QuickJS as before.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use serde_json::Value;
use sha2::{Digest, Sha256};

const DIST: &str = "https://nodejs.org/dist";
/// How often a newer LTS is looked for.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);

/// This platform's archive: its name in the release index's `files`, its file name's
/// platform part, and whether it's a zip (Windows) or a tar.xz.
struct Build {
    key: &'static str,
    platform: &'static str,
    zip: bool,
}

#[cfg(all(windows, target_arch = "x86_64"))]
const BUILD: Option<Build> = Some(Build { key: "win-x64-zip", platform: "win-x64", zip: true });
#[cfg(all(windows, target_arch = "aarch64"))]
const BUILD: Option<Build> = Some(Build { key: "win-arm64-zip", platform: "win-arm64", zip: true });
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const BUILD: Option<Build> = Some(Build { key: "osx-arm64-tar", platform: "darwin-arm64", zip: false });
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
const BUILD: Option<Build> = Some(Build { key: "osx-x64-tar", platform: "darwin-x64", zip: false });
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const BUILD: Option<Build> = Some(Build { key: "linux-x64", platform: "linux-x64", zip: false });
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const BUILD: Option<Build> = Some(Build { key: "linux-arm64", platform: "linux-arm64", zip: false });
/// Node doesn't build for 32-bit Windows any more, and others: QuickJS it is.
#[cfg(not(any(all(windows, any(target_arch = "x86_64", target_arch = "aarch64")), all(any(target_os = "macos", target_os = "linux"), any(target_arch = "x86_64", target_arch = "aarch64")))))]
const BUILD: Option<Build> = None;

#[cfg(windows)]
const EXE: &str = "node.exe";
#[cfg(not(windows))]
const EXE: &str = "node";

/// A fetch already going: one at a time, whatever asks.
static FETCHING: AtomicBool = AtomicBool::new(false);

/// Keep deferred cleanup from removing the backup while publication can still roll back.
#[cfg(windows)]
static PUBLICATION: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn bin(data_dir: &Path) -> PathBuf {
    data_dir.join("node").join(EXE)
}

/// The version fetched, written each time it's checked: how old it is says when to look
/// again. (Not the binary's own time: that can't be changed while yt-dlp is running it.)
fn version_file(data_dir: &Path) -> PathBuf {
    data_dir.join("node").join("version")
}

/// Where Windows has the Node a newer one replaced: it can't be overwritten while a song
/// runs it, but it can be moved. Removed once it's let go.
#[cfg(windows)]
fn replaced(data_dir: &Path) -> PathBuf {
    data_dir.join("node").join("node.old.exe")
}

/// The downloaded Node, if there is one. Past `MAX_AGE`, a newer LTS is looked for in
/// the background; this one goes on being used meanwhile.
pub fn installed(http: &reqwest::Client, data_dir: &Path) -> Option<PathBuf> {
    let bin = bin(data_dir);
    #[cfg(not(windows))]
    if !bin.is_file() {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let version = std::fs::read_to_string(version_file(data_dir)).ok()?;
        if check_macos(macos_version(), version.trim()).is_err() {
            return None;
        }
    }
    #[cfg(windows)]
    {
        let _guard = PUBLICATION.lock().unwrap_or_else(|e| e.into_inner());
        if !bin.is_file() {
            return None;
        }
        let old = replaced(data_dir);
        if old.exists() {
            let _ = std::fs::remove_file(old);
        }
    }
    let checked = std::fs::metadata(version_file(data_dir)).and_then(|m| m.modified()).ok();
    if checked.is_none_or(|t| SystemTime::now().duration_since(t).unwrap_or_default() > MAX_AGE) {
        fetch_later(http, data_dir);
    }
    Some(bin)
}

/// Fetches Node in the background, if this platform has a build and a fetch isn't going
/// already. A failure is only logged: songs go on with QuickJS, and the next one tries again.
pub fn fetch_later(http: &reqwest::Client, data_dir: &Path) {
    if BUILD.is_none() || FETCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    let (http, data_dir) = (http.clone(), data_dir.to_owned());
    tokio::spawn(async move {
        match fetch(&http, &data_dir).await {
            Ok(v) => log::info!("node: {v} ready"),
            Err(e) => log::warn!("node: couldn't fetch it: {e:#}"),
        }
        FETCHING.store(false, Ordering::SeqCst);
    });
}

/// The newest LTS, downloaded and checked, its binary put in place; or, when that's the
/// one there already, marked fresh. Returns its version.
async fn fetch(http: &reqwest::Client, data_dir: &Path) -> anyhow::Result<String> {
    let build = BUILD.as_ref().ok_or_else(|| anyhow::anyhow!("no Node build for this platform"))?;
    let get = |url: String, secs: u64| async move { http.get(url).timeout(Duration::from_secs(secs)).send().await?.error_for_status() };
    let index: Value = get(format!("{DIST}/index.json"), 30).await?.json().await?;
    let version = newest_lts(&index, build.key, macos_version())?;
    let dir = data_dir.join("node");
    let bin = bin(data_dir);
    let have = std::fs::read_to_string(version_file(data_dir)).unwrap_or_default();
    if have.trim() == version && bin.is_file() {
        std::fs::write(version_file(data_dir), &version)?;
        return Ok(version);
    }
    let file = archive_name(&version, build);
    let sums = get(format!("{DIST}/{version}/SHASUMS256.txt"), 30).await?.text().await?;
    let want = sha256_of(&sums, &file).ok_or_else(|| anyhow::anyhow!("{file} isn't in SHASUMS256.txt"))?;
    log::info!("node: downloading {file}");
    // Slow connections included: it's 30-40 MB.
    let bytes = get(format!("{DIST}/{version}/{file}"), 900).await?.bytes().await?;
    let got = format!("{:x}", Sha256::digest(&bytes));
    anyhow::ensure!(got == want, "{file}'s SHA-256 is {got}, not {want}");
    let node = tokio::task::spawn_blocking({
        let (version, build_zip, platform) = (version.clone(), build.zip, build.platform);
        move || extract(&bytes, &format!("node-{version}-{platform}"), build_zip)
    })
    .await??;
    std::fs::create_dir_all(&dir)?;
    let tmp = bin.with_extension("part");
    std::fs::write(&tmp, &node)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(windows)]
    {
        let _guard = PUBLICATION.lock().unwrap_or_else(|e| e.into_inner());
        publish_windows(&tmp, &bin, &replaced(data_dir))?;
    }
    #[cfg(not(windows))]
    std::fs::rename(&tmp, &bin)?;
    std::fs::write(version_file(data_dir), &version)?;
    Ok(version)
}

#[cfg(any(windows, test))]
fn publish_windows(tmp: &Path, bin: &Path, old: &Path) -> std::io::Result<()> {
    let backed_up = bin.exists();
    if backed_up {
        let _ = std::fs::remove_file(old);
        std::fs::rename(bin, old)?;
    }
    if let Err(publish_err) = std::fs::rename(tmp, bin) {
        if backed_up && let Err(restore_err) = std::fs::rename(old, bin) {
            log::warn!("node: couldn't restore {}: {restore_err}", old.display());
        }
        return Err(publish_err);
    }
    Ok(())
}

/// The newest release in nodejs.org's `index.json` that's an LTS and has `key`'s build.
/// Newest first is how the index lists them. Keep QuickJS if that build needs a newer Mac.
fn newest_lts(index: &Value, key: &str, macos: Option<(u32, u32)>) -> anyhow::Result<String> {
    let release = index.as_array().and_then(|r| r.iter().find(|r| r["lts"].is_string() && r["files"].as_array().is_some_and(|f| f.iter().any(|f| f == key))))
        .ok_or_else(|| anyhow::anyhow!("no LTS build for {key}"))?;
    let version = release["version"].as_str().ok_or_else(|| anyhow::anyhow!("LTS build for {key} has no version"))?;
    if key.starts_with("osx-") {
        check_macos(macos, version)?;
    }
    Ok(version.to_owned())
}

#[derive(Debug)]
struct IncompatibleMacos {
    host: (u32, u32),
    minimum: (u32, u32),
}

impl std::fmt::Display for IncompatibleMacos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Node requires macOS {}.{}; this Mac runs {}.{}", self.minimum.0, self.minimum.1, self.host.0, self.host.1)
    }
}

impl std::error::Error for IncompatibleMacos {}

fn check_macos(host: Option<(u32, u32)>, node: &str) -> anyhow::Result<()> {
    // The index has no deployment targets; see BUILDING.md in each Node release line.
    // Use QuickJS for an unverified release rather than install a Node that may not run.
    let minimum = match node.strip_prefix('v').and_then(|v| v.split_once('.')).map(|(major, _)| major) {
        Some("20" | "22") => (11, 0),
        Some("24" | "26") => (13, 5),
        _ => anyhow::bail!("unknown macOS requirement for Node {node}"),
    };
    let host = host.ok_or_else(|| anyhow::anyhow!("could not determine the macOS version"))?;
    if host < minimum {
        return Err(IncompatibleMacos { host, minimum }.into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_version() -> Option<(u32, u32)> {
    static VERSION: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    *VERSION.get_or_init(|| {
        let output = std::process::Command::new("/usr/bin/sw_vers").arg("-productVersion").output().ok()?;
        if !output.status.success() {
            return None;
        }
        let mut parts = std::str::from_utf8(&output.stdout).ok()?.trim().split('.');
        Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
    })
}

#[cfg(not(target_os = "macos"))]
fn macos_version() -> Option<(u32, u32)> {
    None
}

fn archive_name(version: &str, build: &Build) -> String {
    format!("node-{version}-{}.{}", build.platform, if build.zip { "zip" } else { "tar.xz" })
}

/// `file`'s hash in a release's SHASUMS256.txt (`<hash>  <file>` lines).
fn sha256_of(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|l| l.split_once("  ").filter(|(_, f)| f.trim() == file).map(|(h, _)| h.trim().to_ascii_lowercase()))
}

/// The `node` binary out of a release archive whose top folder is `top`.
fn extract(archive: &[u8], top: &str, zip: bool) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    if zip {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(archive))?;
        z.by_name(&format!("{top}/node.exe"))?.read_to_end(&mut out)?;
    } else {
        let want = format!("{top}/bin/node");
        let mut tar = tar::Archive::new(liblzma::read::XzDecoder::new(archive));
        let mut entry = tar.entries()?.filter_map(Result::ok).find(|e| e.path().is_ok_and(|p| p.to_string_lossy() == want)).ok_or_else(|| anyhow::anyhow!("no {want} in the archive"))?;
        entry.read_to_end(&mut out)?;
    }
    anyhow::ensure!(out.len() > 10_000_000, "node binary looks truncated ({} bytes)", out.len());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_windows_publication_restores_node() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("node.exe");
        let old = dir.path().join("node.old.exe");
        let tmp = dir.path().join("node.part");
        std::fs::write(&bin, b"installed node").unwrap();

        let err = publish_windows(&tmp, &bin, &old).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
        assert_eq!(std::fs::read(&bin).unwrap(), b"installed node");
        assert!(!old.exists());

        std::fs::write(&tmp, b"new node").unwrap();
        publish_windows(&tmp, &bin, &old).unwrap();
        assert_eq!(std::fs::read(&bin).unwrap(), b"new node");
        assert_eq!(std::fs::read(&old).unwrap(), b"installed node");
    }

    #[test]
    fn picks_the_newest_lts_with_this_build() {
        let index: Value = serde_json::json!([
            { "version": "v27.0.0", "lts": false, "files": ["win-x64-zip", "linux-x64"] },
            { "version": "v26.13.1", "lts": "Lithium", "files": ["linux-x64", "osx-arm64-tar"] },
            { "version": "v26.13.0", "lts": "Lithium", "files": ["win-x64-zip", "linux-x64"] },
        ]);
        assert_eq!(newest_lts(&index, "linux-x64", None).unwrap(), "v26.13.1");
        // The newest LTS without a Windows zip is passed over for one that has it.
        assert_eq!(newest_lts(&index, "win-x64-zip", None).unwrap(), "v26.13.0");
        assert!(!newest_lts(&index, "aix-ppc64", None).unwrap_err().is::<IncompatibleMacos>());
    }

    #[test]
    fn macos_uses_quickjs_when_the_latest_build_is_incompatible() {
        let index = serde_json::json!([
            { "version": "v26.13.1", "lts": "Lithium", "files": ["osx-arm64-tar", "osx-x64-tar"] },
            { "version": "v22.22.0", "lts": "Jod", "files": ["osx-arm64-tar", "osx-x64-tar"] },
        ]);
        for key in ["osx-arm64-tar", "osx-x64-tar"] {
            for host in [(11, 0), (13, 4)] {
                let err = newest_lts(&index, key, Some(host)).unwrap_err();
                let incompatible = err.downcast_ref::<IncompatibleMacos>().unwrap();
                assert_eq!(incompatible.host, host);
                assert_eq!(incompatible.minimum, (13, 5));
            }
            assert!(!newest_lts(&index, key, None).unwrap_err().is::<IncompatibleMacos>());
            assert_eq!(newest_lts(&index, key, Some((13, 5))).unwrap(), "v26.13.1");
        }
        assert!(check_macos(Some((11, 0)), "v22.22.0").is_ok());
        assert!(!check_macos(Some((15, 0)), "v28.0.0").unwrap_err().is::<IncompatibleMacos>());
    }

    #[test]
    fn finds_a_files_sum() {
        let sums = "aec2514ea1  node-v26.13.1-darwin-arm64.tar.gz\nAB12  node-v26.13.1-win-x64.zip\nf5109  win-x64/node.exe\n";
        assert_eq!(sha256_of(sums, "node-v26.13.1-win-x64.zip").as_deref(), Some("ab12"));
        assert_eq!(sha256_of(sums, "node-v26.13.1-darwin-arm64.tar.xz"), None);
        // A digest prints as the lowercase hex these sums are in.
        assert_eq!(format!("{:x}", Sha256::digest(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn archive_names_match_nodejs_org() {
        let b = Build { key: "osx-arm64-tar", platform: "darwin-arm64", zip: false };
        assert_eq!(archive_name("v26.13.1", &b), "node-v26.13.1-darwin-arm64.tar.xz");
        let b = Build { key: "win-x64-zip", platform: "win-x64", zip: true };
        assert_eq!(archive_name("v26.13.1", &b), "node-v26.13.1-win-x64.zip");
    }

    /// The fetch as the app does it, into an empty data folder: Node lands there and runs,
    /// and fetching again with nothing newer only marks it fresh. On older Macs the
    /// incompatible build is rejected without installing anything. Downloads 30-40 MB:
    /// `cargo test -- --ignored node_fetch_into_the_data_folder --nocapture`
    #[test]
    #[ignore]
    fn node_fetch_into_the_data_folder() {
        let dir = std::env::temp_dir().join("bitchord-node-fetch-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let http = reqwest::Client::new();
            assert!(installed(&http, &dir).is_none());
            let t = std::time::Instant::now();
            let version = match fetch(&http, &dir).await {
                Ok(version) => version,
                Err(e) if e.is::<IncompatibleMacos>() => {
                    assert!(!dir.join("node").exists(), "incompatible build left installation files");
                    println!("kept QuickJS: {e}");
                    return;
                }
                Err(e) => panic!("could not install Node: {e:#}"),
            };
            println!("fetched {version} in {:.1} s", t.elapsed().as_secs_f64());
            let node = installed(&http, &dir).expect("installed after the fetch");
            let out = std::process::Command::new(&node).arg("--version").output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), version);
            // Both checks below happen while a song is running this Node, as yt-dlp does.
            let running = || std::process::Command::new(&node).args(["-e", "setTimeout(() => {}, 120000)"]).spawn().unwrap();
            // A month on, nothing newer: no download, just marked fresh.
            let old = SystemTime::now() - MAX_AGE - Duration::from_secs(60);
            std::fs::File::options().write(true).open(version_file(&dir)).unwrap().set_modified(old).unwrap();
            let mut song = running();
            let t = std::time::Instant::now();
            assert_eq!(fetch(&http, &dir).await.unwrap(), version);
            println!("checked again in {:.1} s", t.elapsed().as_secs_f64());
            let age = SystemTime::now().duration_since(std::fs::metadata(version_file(&dir)).unwrap().modified().unwrap()).unwrap();
            assert!(age < Duration::from_secs(60), "not marked fresh");
            // A newer LTS out: it replaces the one running.
            std::fs::write(version_file(&dir), "v0.0.0").unwrap();
            assert_eq!(fetch(&http, &dir).await.unwrap(), version);
            let out = std::process::Command::new(&node).arg("--version").output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), version);
            let _ = song.kill();
            let _ = song.wait();
            // Once it's let go, the one replaced goes.
            installed(&http, &dir).unwrap();
            #[cfg(windows)]
            assert!(!replaced(&dir).exists(), "the replaced Node stays");
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The real downloads for Windows and Linux, checked and unpacked, and the Windows
    /// one run (on Windows). Downloads about 70 MB:
    /// `cargo test -- --ignored node_downloads_unpack --nocapture`
    #[test]
    #[ignore]
    fn node_downloads_unpack() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let http = reqwest::Client::new();
            let index: Value = http.get(format!("{DIST}/index.json")).send().await.unwrap().json().await.unwrap();
            for build in [Build { key: "win-x64-zip", platform: "win-x64", zip: true }, Build { key: "linux-x64", platform: "linux-x64", zip: false }] {
                let version = newest_lts(&index, build.key, None).unwrap();
                let file = archive_name(&version, &build);
                let sums = http.get(format!("{DIST}/{version}/SHASUMS256.txt")).send().await.unwrap().text().await.unwrap();
                let bytes = http.get(format!("{DIST}/{version}/{file}")).send().await.unwrap().bytes().await.unwrap();
                assert_eq!(format!("{:x}", Sha256::digest(&bytes)), sha256_of(&sums, &file).unwrap(), "{file}");
                let node = extract(&bytes, &format!("node-{version}-{}", build.platform), build.zip).unwrap();
                println!("{file}: {:.1} MB download, node {:.1} MB", bytes.len() as f64 / 1e6, node.len() as f64 / 1e6);
                if cfg!(windows) && build.zip {
                    let dir = std::env::temp_dir().join("bitchord-node-test");
                    std::fs::create_dir_all(&dir).unwrap();
                    let exe = dir.join("node.exe");
                    std::fs::write(&exe, &node).unwrap();
                    let out = std::process::Command::new(&exe).arg("--version").output().unwrap();
                    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), version);
                    let _ = std::fs::remove_dir_all(&dir);
                }
            }
        });
    }
}
