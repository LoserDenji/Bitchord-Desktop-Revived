use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{Seek, SeekFrom};
use std::os::fd::AsRawFd;
use std::os::unix::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, ensure};

#[derive(Debug)]
pub(super) struct Target {
    pub(super) path: PathBuf,
    // Keep the original inode pinned so a deleted inode can't be reused under this name.
    original: File,
    metadata: Metadata,
    directory: (u64, u64),
}

fn uid() -> u32 {
    // SAFETY: geteuid takes no arguments.
    unsafe { libc::geteuid() }
}

fn fd_path(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

fn identity(meta: &Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}

fn safe_directory(meta: &Metadata, final_dir: bool) -> bool {
    // A sticky ancestor such as /tmp protects the next entry, whose owner we
    // also check. The directory holding the image must itself be private to writers.
    if final_dir {
        meta.uid() == uid() && meta.mode() & 0o022 == 0 && meta.mode() & 0o300 == 0o300
    } else {
        (meta.uid() == uid() || meta.uid() == 0)
            && (meta.mode() & 0o022 == 0 || meta.mode() & 0o1000 != 0)
    }
}

fn trusted_parent(path: &Path) -> anyhow::Result<File> {
    let parent = path.parent().context("AppImage has no parent")?;
    let mut parts = parent.components();
    ensure!(
        parts.next() == Some(Component::RootDir),
        "AppImage path is not absolute"
    );
    let mut dir = open_directory(Path::new("/"), libc::O_PATH)?;
    for part in parts {
        ensure!(
            safe_directory(&dir.metadata()?, false),
            "untrusted AppImage ancestor"
        );
        let Component::Normal(name) = part else {
            anyhow::bail!("invalid AppImage path")
        };
        dir = open_directory(&fd_path(&dir).join(name), libc::O_PATH)?;
    }
    ensure!(
        safe_directory(&dir.metadata()?, true),
        "untrusted or unwritable AppImage directory"
    );
    let name = std::ffi::CString::new(fd_path(&dir).as_os_str().as_bytes())?;
    // SAFETY: name is a live NUL-terminated path; dir stays open.
    ensure!(
        unsafe {
            libc::faccessat(
                libc::AT_FDCWD,
                name.as_ptr(),
                libc::W_OK | libc::X_OK,
                libc::AT_EACCESS,
            )
        } == 0,
        "AppImage directory is not writable"
    );
    // Opening "." through the pinned directory gives flock a readable descriptor.
    open_directory(&fd_path(&dir).join("."), 0).context("opening the AppImage directory")
}

fn open_directory(path: &Path, flags: i32) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(flags | libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

fn image_metadata(meta: &Metadata) -> bool {
    meta.is_file()
        && meta.uid() == uid()
        && meta.nlink() == 1
        && meta.mode() & 0o300 == 0o300
        && meta.mode() & 0o6022 == 0
}

pub(super) fn open_download(path: &Path) -> anyhow::Result<File> {
    let input = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    ensure!(
        input.metadata()?.is_file(),
        "AppImage download is not a regular file"
    );
    Ok(input)
}

impl Target {
    pub(super) fn new(path: PathBuf) -> anyhow::Result<Self> {
        let dir = trusted_parent(&path)?;
        let name = path.file_name().context("AppImage has no file name")?;
        let original = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
            .open(fd_path(&dir).join(name))?;
        let metadata = original.metadata()?;
        ensure!(
            image_metadata(&metadata),
            "AppImage is not a replaceable user-owned file"
        );
        Ok(Self {
            path,
            original,
            metadata,
            directory: identity(&dir.metadata()?),
        })
    }

    pub(super) fn revalidate(&self) -> anyhow::Result<File> {
        let dir = trusted_parent(&self.path)?;
        ensure!(
            identity(&dir.metadata()?) == self.directory,
            "AppImage directory changed"
        );
        let current = fs::symlink_metadata(fd_path(&dir).join(self.path.file_name().unwrap()))?;
        ensure!(
            image_metadata(&current)
                && identity(&current) == identity(&self.original.metadata()?)
                && current.mode() == self.metadata.mode()
                && current.ctime() == self.metadata.ctime()
                && current.ctime_nsec() == self.metadata.ctime_nsec(),
            "AppImage changed"
        );
        Ok(dir)
    }

    pub(super) fn replace(&self, download: &Path, digest: &str) -> anyhow::Result<()> {
        self.replace_with(download, digest, |_| {})
    }

    fn replace_with(
        &self,
        download: &Path,
        digest: &str,
        staged: impl FnOnce(&Path),
    ) -> anyhow::Result<()> {
        let dir = self.revalidate()?;
        // Serialize cooperating installers through the directory inode, with no lock
        // entry to unlink. Revalidate again before committing to catch stale installers.
        // SAFETY: dir owns the descriptor throughout the lock's lifetime.
        if unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(std::io::Error::last_os_error()).context("locking the AppImage directory");
        }
        let mut input = open_download(download)?;
        let mut stage = tempfile::Builder::new()
            .prefix(".bitchord-update-")
            .tempfile_in(fd_path(&dir))?;
        std::io::copy(&mut input, stage.as_file_mut())?;
        staged(stage.path());
        stage.as_file_mut().seek(SeekFrom::Start(0))?;
        ensure!(
            super::reader_sha256(stage.as_file_mut())? == digest,
            "staged AppImage SHA-256 mismatch"
        );
        stage
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))?;
        stage.as_file().sync_all()?;
        ensure!(
            identity(&fs::symlink_metadata(stage.path())?)
                == identity(&stage.as_file().metadata()?),
            "staged AppImage was replaced"
        );
        self.revalidate()?;
        stage.persist(fd_path(&dir).join(self.path.file_name().unwrap()))?;
        Ok(())
    }
}

// Runtime paths go away on exit, even though the marker beside the binary remains
// available while it runs. An unpacked AppDir has no runtime environment.
pub(super) fn retry_target(
    exe: &Path,
    marked: bool,
    image: Option<PathBuf>,
    appdir: Option<PathBuf>,
) -> anyhow::Result<PathBuf> {
    let transient = |path: &Path| {
        path.components().any(|c| {
            let name = c.as_os_str().as_bytes();
            name.starts_with(b".mount_") || name.starts_with(b"appimage_extracted_")
        })
    };
    let runtime_dir = appdir.map(|dir| dir.canonicalize().unwrap_or(dir));
    if !marked
        || (!transient(exe)
            && !runtime_dir
                .as_deref()
                .is_some_and(|dir| exe.starts_with(dir)))
    {
        return Ok(exe.to_owned());
    }
    let path = image
        .filter(|p| p.is_absolute())
        .context("AppImage runtime didn't provide an absolute launch path")?;
    let path = path
        .canonicalize()
        .context("resolving the AppImage launch path")?;
    ensure!(
        !transient(&path)
            && !runtime_dir.as_deref().is_some_and(|d| path.starts_with(d))
            && path != exe,
        "AppImage launch path is inside the runtime directory"
    );
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: name is a live NUL-terminated path.
    ensure!(
        path.is_file()
            && unsafe {
                libc::faccessat(libc::AT_FDCWD, name.as_ptr(), libc::X_OK, libc::AT_EACCESS)
            } == 0,
        "AppImage launch path isn't an executable file"
    );
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Fixture {
        root: tempfile::TempDir,
        image: PathBuf,
        download: PathBuf,
        digest: String,
    }

    impl Fixture {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let image = root.path().join("BitChord.AppImage");
            let download = root.path().join("download");
            fs::write(&image, b"old").unwrap();
            fs::set_permissions(&image, fs::Permissions::from_mode(0o755)).unwrap();
            fs::write(&download, b"new").unwrap();
            let digest = super::super::file_sha256(&download).unwrap();
            Self {
                root,
                image,
                download,
                digest,
            }
        }

        fn target(&self) -> Target {
            Target::new(self.image.clone()).unwrap()
        }

        fn assert_clean(&self) {
            assert!(
                fs::read_dir(self.root.path())
                    .unwrap()
                    .flatten()
                    .all(|e| { !e.file_name().as_bytes().starts_with(b".bitchord-update-") })
            );
        }
    }

    #[test]
    fn verified_replacement_ignores_preexisting_staging_entries() {
        let f = Fixture::new();
        let legacy = f.root.path().join(".bitchord.new");
        let preexisting = f.root.path().join(".bitchord-update-existing");
        symlink(&f.download, &legacy).unwrap();
        fs::write(&preexisting, b"leftover").unwrap();
        f.target().replace(&f.download, &f.digest).unwrap();
        assert_eq!(fs::read(&f.image).unwrap(), b"new");
        assert_eq!(fs::metadata(&f.image).unwrap().mode() & 0o777, 0o755);
        assert_eq!(fs::read_link(&legacy).unwrap(), f.download);
        assert_eq!(fs::read(&preexisting).unwrap(), b"leftover");
        fs::remove_file(preexisting).unwrap();
        f.assert_clean();
    }

    #[test]
    fn rejects_linked_destination_directory_and_download() {
        let f = Fixture::new();
        let linked = f.root.path().join("link");
        symlink(&f.download, &linked).unwrap();
        assert!(f.target().replace(&linked, &f.digest).is_err());
        let linked_image = f.root.path().join("linked-image");
        symlink(&f.image, &linked_image).unwrap();
        assert!(Target::new(linked_image).is_err());
        let linked_parent = f.root.path().join("linked-parent");
        symlink(f.root.path(), &linked_parent).unwrap();
        assert!(Target::new(linked_parent.join(f.image.file_name().unwrap())).is_err());
        assert_eq!(fs::read(&f.image).unwrap(), b"old");
        f.assert_clean();
    }

    #[test]
    fn detects_tampering_and_cleans_the_staging_entry() {
        let f = Fixture::new();
        let target = f.target();
        let err = target
            .replace_with(&f.download, &f.digest, |stage| {
                fs::write(stage, b"tampered").unwrap();
            })
            .unwrap_err();
        assert!(err.to_string().contains("SHA-256 mismatch"));
        f.assert_clean();

        let err = target
            .replace_with(&f.download, &f.digest, |stage| {
                fs::remove_file(stage).unwrap();
                symlink(&f.download, stage).unwrap();
            })
            .unwrap_err();
        assert!(err.to_string().contains("staged AppImage was replaced"));
        f.assert_clean();
        assert_eq!(fs::read(&f.image).unwrap(), b"old");
    }

    #[test]
    fn rejects_destination_permission_and_identity_changes_at_commit() {
        let f = Fixture::new();
        let err = f
            .target()
            .replace_with(&f.download, &f.digest, |_| {
                fs::set_permissions(&f.image, fs::Permissions::from_mode(0o555)).unwrap();
            })
            .unwrap_err();
        assert!(err.to_string().contains("AppImage changed"));
        assert_eq!(fs::read(&f.image).unwrap(), b"old");
        f.assert_clean();

        fs::set_permissions(&f.image, fs::Permissions::from_mode(0o755)).unwrap();
        let err = f
            .target()
            .replace_with(&f.download, &f.digest, |_| {
                fs::rename(&f.image, f.root.path().join("old")).unwrap();
                fs::write(&f.image, b"different").unwrap();
                fs::set_permissions(&f.image, fs::Permissions::from_mode(0o755)).unwrap();
            })
            .unwrap_err();
        assert!(err.to_string().contains("AppImage changed"));
        assert_eq!(fs::read(&f.image).unwrap(), b"different");
        f.assert_clean();
    }

    #[test]
    fn rejects_directory_that_becomes_writable_by_others() {
        let f = Fixture::new();
        let err = f
            .target()
            .replace_with(&f.download, &f.digest, |_| {
                fs::set_permissions(f.root.path(), fs::Permissions::from_mode(0o777)).unwrap();
            })
            .unwrap_err();
        fs::set_permissions(f.root.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(err.to_string().contains("untrusted"));
        assert_eq!(fs::read(&f.image).unwrap(), b"old");
        f.assert_clean();
    }

    #[test]
    fn concurrent_install_cannot_touch_the_first_stage_or_replace_a_newer_inode() {
        let f = Fixture::new();
        let first = f.target();
        let second = f.target();
        first
            .replace_with(&f.download, &f.digest, |stage| {
                std::thread::scope(|s| {
                    let other = s.spawn(|| second.replace(&f.download, &f.digest));
                    assert!(
                        other
                            .join()
                            .unwrap()
                            .unwrap_err()
                            .to_string()
                            .contains("locking")
                    );
                });
                assert_eq!(fs::read(stage).unwrap(), b"new");
                assert_eq!(fs::read(&f.image).unwrap(), b"old");
            })
            .unwrap();
        assert!(second.replace(&f.download, &f.digest).is_err());
        assert_eq!(fs::read(&f.image).unwrap(), b"new");
        f.assert_clean();
    }

    #[test]
    fn mounted_retry_targets_even_a_read_only_image_and_keeps_unpacked_launches() {
        let f = Fixture::new();
        let appdir = f.root.path().join(".mount_BitChord");
        let mounted = appdir.join("usr/lib/bitchord/bitchord");
        fs::set_permissions(&f.image, fs::Permissions::from_mode(0o555)).unwrap();
        assert!(Target::new(f.image.clone()).is_err());
        assert_eq!(
            retry_target(&mounted, true, Some(f.image.clone()), Some(appdir)).unwrap(),
            f.image.canonicalize().unwrap(),
        );
        let unpacked = f
            .root
            .path()
            .join("squashfs-root/usr/lib/bitchord/bitchord");
        assert_eq!(retry_target(&unpacked, true, None, None).unwrap(), unpacked);
        let unrelated_runtime = f.root.path().join(".mount_OtherApp");
        assert_eq!(
            retry_target(
                &unpacked,
                true,
                Some(f.image.clone()),
                Some(unrelated_runtime)
            )
            .unwrap(),
            unpacked
        );
        assert_eq!(
            retry_target(&unpacked, false, Some(f.image.clone()), None).unwrap(),
            unpacked
        );
    }

    #[test]
    fn mounted_retry_rejects_missing_or_invalid_launch_paths() {
        let f = Fixture::new();
        let appdir = f.root.path().join(".mount_BitChord");
        let mounted = appdir.join("usr/lib/bitchord/bitchord");
        assert!(retry_target(&mounted, true, None, None).is_err());
        for invalid in [
            f.root.path().join("missing"),
            f.root.path().into(),
            f.download.clone(),
            "relative".into(),
        ] {
            assert!(retry_target(&mounted, true, Some(invalid), Some(appdir.clone())).is_err());
        }
    }
}
