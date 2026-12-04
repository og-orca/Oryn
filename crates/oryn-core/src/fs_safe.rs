use anyhow::{anyhow, Context, Result};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

pub fn free_work_name(name: &str, tag: &str, taken: impl Fn(&str) -> bool) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let short = &name[..name.floor_char_boundary(100)];
    loop {
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let work = format!(".{short}.{}-{next}.{tag}", std::process::id());
        if !taken(&work) {
            return work;
        }
    }
}

pub struct SafeRoot {
    dir: Dir,
    root: PathBuf,
}

impl SafeRoot {
    pub fn open(root: &Path) -> Result<Self> {
        let dir = Dir::open_ambient_dir(root, ambient_authority())
            .with_context(|| format!("Failed to open sandbox root {}", root.display()))?;
        Ok(Self {
            dir,
            root: root.to_path_buf(),
        })
    }

    pub fn create_dir_all(&self, rel: &Path) -> Result<PathBuf> {
        let rel = sanitize_rel(rel)?;
        if !rel.as_os_str().is_empty() {
            self.dir.create_dir_all(&rel).with_context(|| {
                format!("Failed to create directory {} in sandbox", rel.display())
            })?;
        }
        Ok(self.root.join(&rel))
    }

    pub fn folder(&self, rel: &Path) -> Result<Self> {
        let root = self.create_dir_all(rel)?;
        let dir = self
            .dir
            .open_dir(Path::new(".").join(sanitize_rel(rel)?))
            .context("Failed to open a folder in the sandbox")?;
        Ok(Self { dir, root })
    }

    pub fn write_file(
        &self,
        rel: &Path,
        reader: &mut impl Read,
        max_bytes: u64,
        unix_mode: Option<u32>,
    ) -> Result<u64> {
        self.write_dated(rel, reader, max_bytes, unix_mode, None)
    }

    pub fn write_dated(
        &self,
        rel: &Path,
        reader: &mut impl Read,
        max_bytes: u64,
        unix_mode: Option<u32>,
        modified: Option<SystemTime>,
    ) -> Result<u64> {
        let safe = sanitize_rel(rel)?;
        let name = safe
            .file_name()
            .ok_or_else(|| anyhow!("Refusing to write an entry with an empty path"))?;
        let part = self.free_part(&safe, name);
        let mut out = self.create_file(&part, unix_mode)?.into_std();

        let result = (|| -> Result<u64> {
            let mut limited = (&mut *reader).take(max_bytes + 1);
            let written = std::io::copy(&mut limited, &mut out)?;
            if written > max_bytes {
                return Err(anyhow!(
                    "Archive entry exceeds maximum extract size ({} bytes)",
                    max_bytes
                ));
            }
            Ok(written)
        })();
        if let Some(time) = modified {
            let _ = out.set_times(std::fs::FileTimes::new().set_modified(time));
        }
        drop(out);

        let result = result.and_then(|written| {
            self.dir
                .rename(&part, &self.dir, &safe)
                .with_context(|| format!("Failed to put {} in place", safe.display()))?;
            Ok(written)
        });
        if result.is_err() {
            let _ = self.dir.remove_file(&part);
        }
        result
    }

    pub fn write_link(&self, rel: &Path, target: &Path) -> Result<()> {
        let safe = sanitize_rel(rel)?;
        let name = safe
            .file_name()
            .ok_or_else(|| anyhow!("Refusing to write an entry with an empty path"))?;
        let part = self.free_part(&safe, name);
        let result = link_at(&self.dir, target, &part)
            .with_context(|| format!("Failed to create the link {}", safe.display()))
            .and_then(|()| {
                self.dir
                    .rename(&part, &self.dir, &safe)
                    .with_context(|| format!("Failed to put {} in place", safe.display()))
            });
        if result.is_err() {
            let _ = self.dir.remove_file(&part);
        }
        result
    }

    fn free_part(&self, safe: &Path, name: &std::ffi::OsStr) -> PathBuf {
        let taken = |work: &str| self.dir.symlink_metadata(safe.with_file_name(work)).is_ok();
        safe.with_file_name(free_work_name(&name.to_string_lossy(), "oryn-part", taken))
    }

    pub fn create_file(&self, rel: &Path, unix_mode: Option<u32>) -> Result<File> {
        let rel = sanitize_rel(rel)?;
        if rel.as_os_str().is_empty() {
            return Err(anyhow!("Refusing to write an entry with an empty path"));
        }
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        let open = || self.dir.open_with(&rel, &opts);
        let file = match open().map_err(|e| e.kind()) {
            Ok(file) => Ok(file),
            Err(kind) => {
                if kind == ErrorKind::AlreadyExists {
                    let _ = self.dir.remove_file(&rel);
                } else {
                    self.create_dir_all(rel.parent().unwrap_or(Path::new("")))?;
                }
                open()
            }
        }
        .with_context(|| format!("Failed to create {} in sandbox", rel.display()))?;

        #[cfg(unix)]
        if let Some(mode) = unix_mode {
            use std::os::fd::AsRawFd;
            unsafe {
                libc::fchmod(file.as_raw_fd(), mode as libc::mode_t);
            }
        }
        #[cfg(not(unix))]
        let _ = unix_mode;

        Ok(file)
    }

    pub fn resolved_path(&self, rel: &Path) -> Result<PathBuf> {
        Ok(self.root.join(sanitize_rel(rel)?))
    }

    pub fn set_modified(&self, rel: &Path, modified: SystemTime) -> Result<()> {
        let safe = sanitize_rel(rel)?;
        let file = self
            .dir
            .open_with(&safe, &modified_time_options())
            .with_context(|| format!("Failed to open {} in sandbox", safe.display()))?;
        file.into_std()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .context("Failed to set the date of an entry in the sandbox")
    }
}

#[cfg(not(windows))]
fn link_at(dir: &Dir, target: &Path, link: &Path) -> std::io::Result<()> {
    dir.symlink_contents(target, link)
}

#[cfg(windows)]
fn link_at(dir: &Dir, target: &Path, link: &Path) -> std::io::Result<()> {
    dir.symlink_file(target, link)
}

#[cfg(not(windows))]
fn modified_time_options() -> OpenOptions {
    let mut opts = OpenOptions::new();
    opts.read(true);
    opts
}

#[cfg(windows)]
fn modified_time_options() -> OpenOptions {
    use cap_std::fs::OpenOptionsExt;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let mut opts = OpenOptions::new();
    opts.access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    opts
}

fn sanitize_rel(rel: &Path) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => {
                return Err(anyhow!(
                    "Absolute entry path is not allowed: {}",
                    rel.display()
                ));
            }
            Component::ParentDir => {
                return Err(anyhow!(
                    "Entry path escapes the root via '..': {}",
                    rel.display()
                ));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_work_name_is_short_enough_for_any_disk_and_skips_names_in_use() {
        let wide = "\u{1F600}".repeat(63);
        let first = free_work_name(&wide, "oryn-part", |_| false);
        assert!(first.len() < 160, "{first}");
        assert!(first.starts_with(&format!(".{}.", "\u{1F600}".repeat(25))));
        let seen = std::cell::RefCell::new(Vec::new());
        let next = free_work_name("a.txt", "oryn-part", |work| {
            seen.borrow_mut().push(work.to_string());
            seen.borrow().len() == 1
        });
        let seen = seen.into_inner();
        assert_eq!(seen.len(), 2);
        assert_eq!(next, seen[1]);
        assert!(next.starts_with(".a.txt.") && next.ends_with(".oryn-part"));
    }
    use std::fs;

    fn root() -> (tempfile::TempDir, SafeRoot) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        fs::create_dir_all(&root).unwrap();
        let safe = SafeRoot::open(&root).unwrap();
        (tmp, safe)
    }

    #[cfg(unix)]
    #[test]
    fn write_link_places_a_link_even_when_its_target_is_missing() {
        let (tmp, safe) = root();
        safe.write_link(Path::new("dead"), Path::new("/nowhere/at/all"))
            .unwrap();
        let link = tmp.path().join("root/dead");
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(fs::read_link(&link).unwrap(), Path::new("/nowhere/at/all"));
        assert!(!tmp.path().join("root/.dead.oryn-part").exists());
    }

    #[cfg(unix)]
    #[test]
    fn write_link_replaces_a_file_but_not_a_filled_folder() {
        let (tmp, safe) = root();
        let base = tmp.path().join("root");
        fs::write(base.join("file"), "old").unwrap();
        safe.write_link(Path::new("file"), Path::new("missing"))
            .unwrap();
        assert_eq!(
            fs::read_link(base.join("file")).unwrap(),
            Path::new("missing")
        );

        fs::create_dir_all(base.join("full")).unwrap();
        fs::write(base.join("full/kept.txt"), "kept").unwrap();
        let err = safe
            .write_link(Path::new("full"), Path::new("missing"))
            .unwrap_err();
        assert!(format!("{err:#}").contains("full"), "{err:#}");
        assert_eq!(
            fs::read_to_string(base.join("full/kept.txt")).unwrap(),
            "kept"
        );
        assert!(base.join(".full.oryn-part").symlink_metadata().is_err());
    }

    #[test]
    fn write_link_refuses_a_name_that_leaves_the_root() {
        let (_tmp, safe) = root();
        assert!(safe
            .write_link(Path::new("../out"), Path::new("x"))
            .is_err());
        assert!(safe.write_link(Path::new(""), Path::new("x")).is_err());
    }

    #[test]
    fn a_failed_write_keeps_the_file_that_was_there() {
        let (tmp, safe) = root();
        let target = tmp.path().join("root/keep.txt");
        fs::write(&target, "original").unwrap();

        assert!(safe
            .write_file(Path::new("keep.txt"), &mut &[7u8; 100][..], 10, None)
            .is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");

        safe.write_file(Path::new("keep.txt"), &mut &b"new"[..], 10, None)
            .unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(fs::read_dir(tmp.path().join("root")).unwrap().count(), 1);
    }

    struct FailAfter {
        ok_bytes: usize,
        sent: usize,
    }
    impl Read for FailAfter {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.sent >= self.ok_bytes {
                return Err(std::io::Error::other("boom"));
            }
            let n = buf.len().min(self.ok_bytes - self.sent);
            for b in buf.iter_mut().take(n) {
                *b = 1;
            }
            self.sent += n;
            Ok(n)
        }
    }

    #[test]
    fn writes_nested_within_limit() {
        let (tmp, safe) = root();
        let n = safe
            .write_file(Path::new("a/b/c.txt"), &mut &[7u8; 100][..], 1000, None)
            .unwrap();
        assert_eq!(n, 100);
        assert_eq!(
            fs::read(tmp.path().join("root/a/b/c.txt")).unwrap(),
            [7u8; 100]
        );
    }

    #[test]
    fn rejects_oversize_and_cleans_up() {
        let (tmp, safe) = root();
        assert!(safe
            .write_file(Path::new("big.bin"), &mut &[7u8; 100][..], 10, None)
            .is_err());
        assert!(!tmp.path().join("root/big.bin").exists());
    }

    #[test]
    fn removes_partial_on_io_error() {
        let (tmp, safe) = root();
        let mut reader = FailAfter {
            ok_bytes: 32,
            sent: 0,
        };
        assert!(safe
            .write_file(Path::new("part.bin"), &mut reader, 1_000_000, None)
            .is_err());
        assert!(!tmp.path().join("root/part.bin").exists());
    }

    #[test]
    fn rejects_parent_dir_traversal() {
        let (tmp, safe) = root();
        assert!(safe
            .write_file(Path::new("../escape.txt"), &mut &[1u8; 4][..], 1000, None)
            .is_err());
        assert!(!tmp.path().join("escape.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_to_follow_symlinked_parent_out_of_root() {
        let (tmp, safe) = root();
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink("../outside", tmp.path().join("root/link")).unwrap();

        let res = safe.write_file(Path::new("link/evil.txt"), &mut &[9u8; 4][..], 1000, None);
        assert!(res.is_err());
        assert!(!outside.join("evil.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn applies_unix_mode() {
        use std::os::unix::fs::PermissionsExt;
        let (tmp, safe) = root();
        safe.write_file(
            Path::new("script.sh"),
            &mut &b"#!/bin/sh\n"[..],
            1000,
            Some(0o755),
        )
        .unwrap();
        let mode = fs::metadata(tmp.path().join("root/script.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    #[test]
    fn set_modified_sets_the_date_of_a_file_and_a_folder() {
        let (tmp, safe) = root();
        fs::create_dir_all(tmp.path().join("root/dir")).unwrap();
        fs::write(tmp.path().join("root/file.txt"), "x").unwrap();
        let when = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_625_134_200);

        safe.set_modified(Path::new("file.txt"), when).unwrap();
        safe.set_modified(Path::new("dir"), when).unwrap();

        let modified = |name: &str| {
            fs::metadata(tmp.path().join("root").join(name))
                .unwrap()
                .modified()
                .unwrap()
        };
        assert_eq!(modified("file.txt"), when);
        assert_eq!(modified("dir"), when);
    }

    #[test]
    fn set_modified_fails_for_a_missing_path() {
        let (_tmp, safe) = root();
        assert!(safe
            .set_modified(Path::new("missing.txt"), SystemTime::now())
            .is_err());
    }

    #[cfg(unix)]
    #[test]
    fn set_modified_does_not_follow_a_link_out_of_the_root() {
        let (tmp, safe) = root();
        let outside = tmp.path().join("outside.txt");
        fs::write(&outside, "x").unwrap();
        let before = fs::metadata(&outside).unwrap().modified().unwrap();
        std::os::unix::fs::symlink("../outside.txt", tmp.path().join("root/link.txt")).unwrap();

        let when = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        assert!(safe.set_modified(Path::new("link.txt"), when).is_err());
        assert_eq!(fs::metadata(&outside).unwrap().modified().unwrap(), before);
    }

    #[test]
    fn write_dated_sets_the_given_date_on_the_written_file() {
        let (tmp, safe) = root();
        let when = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_625_134_200);

        safe.write_dated(
            Path::new("dated.txt"),
            &mut &b"x"[..],
            1000,
            None,
            Some(when),
        )
        .unwrap();

        let modified = fs::metadata(tmp.path().join("root/dated.txt"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(modified, when);
    }

    #[test]
    fn write_dated_without_a_date_keeps_the_write_time() {
        let (tmp, safe) = root();
        let long_ago = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);

        safe.write_dated(Path::new("plain.txt"), &mut &b"x"[..], 1000, None, None)
            .unwrap();

        let modified = fs::metadata(tmp.path().join("root/plain.txt"))
            .unwrap()
            .modified()
            .unwrap();
        assert!(modified > long_ago);
    }

    #[test]
    fn write_file_keeps_a_file_named_like_its_work_file() {
        let (tmp, safe) = root();
        fs::write(tmp.path().join("root/.kept.txt.oryn-part"), "mine").unwrap();

        safe.write_file(Path::new("kept.txt"), &mut &b"fresh"[..], 1000, None)
            .unwrap();

        assert_eq!(
            fs::read_to_string(tmp.path().join("root/kept.txt")).unwrap(),
            "fresh"
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join("root/.kept.txt.oryn-part")).unwrap(),
            "mine"
        );
        assert_eq!(fs::read_dir(tmp.path().join("root")).unwrap().count(), 2);
    }

    #[test]
    fn write_file_recreates_a_folder_removed_after_an_earlier_write() {
        let (tmp, safe) = root();
        safe.write_file(Path::new("dir/first.txt"), &mut &b"1"[..], 1000, None)
            .unwrap();
        fs::remove_dir_all(tmp.path().join("root/dir")).unwrap();

        safe.write_file(Path::new("dir/second.txt"), &mut &b"2"[..], 1000, None)
            .unwrap();

        assert_eq!(
            fs::read_to_string(tmp.path().join("root/dir/second.txt")).unwrap(),
            "2"
        );
    }

    #[test]
    fn open_nonexistent_fails() {
        let non_existent = Path::new("this/path/does/not/exist/at/all");
        assert!(SafeRoot::open(non_existent).is_err());
    }

    #[test]
    fn create_dir_all_and_resolved_path() {
        let (tmp, safe) = root();
        let res_empty = safe.create_dir_all(Path::new("")).unwrap();
        assert_eq!(res_empty, tmp.path().join("root"));

        let res_nested = safe.create_dir_all(Path::new("./sub/nested")).unwrap();
        assert!(tmp.path().join("root/sub/nested").is_dir());
        assert_eq!(res_nested, tmp.path().join("root/sub/nested"));

        let resolved = safe
            .resolved_path(Path::new("./sub/nested/file.txt"))
            .unwrap();
        assert_eq!(resolved, tmp.path().join("root/sub/nested/file.txt"));
    }

    #[test]
    fn create_file_refuses_empty_path() {
        let (_tmp, safe) = root();
        assert!(safe.create_file(Path::new(""), None).is_err());
        assert!(safe.create_file(Path::new("."), None).is_err());
    }

    #[test]
    fn rejects_absolute_and_prefix_paths() {
        let (_tmp, safe) = root();
        #[cfg(windows)]
        {
            assert!(safe.create_file(Path::new(r"C:\test.txt"), None).is_err());
            assert!(safe.create_dir_all(Path::new(r"\\server\share")).is_err());
        }
        assert!(safe.create_file(Path::new("/root/test.txt"), None).is_err());
        assert!(safe.create_dir_all(Path::new("/var/log")).is_err());
    }
}
