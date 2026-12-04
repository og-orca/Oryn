use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
mod clone;
mod engine;
mod occupant;
pub mod sink;

pub use engine::{is_newer, CopyError, CopyStats, FileFailure, OverwritePolicy, MISMATCH};
use engine::{should_copy_instead_of_rename, CopyEngine};
use sink::ProgressSink;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferOut {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copied: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src_kept: Option<bool>,
    #[serde(skip)]
    pub failures: Vec<FileFailure>,
    #[serde(skip)]
    pub moved: Vec<(PathBuf, PathBuf)>,
}

impl TransferOut {
    pub fn success(stats: CopyStats) -> Self {
        Self {
            ok: true,
            cancelled: None,
            error: None,
            copied: Some(stats.copied + stats.symlinks),
            skipped: Some(stats.skipped_existing + stats.symlinks_skipped),
            src_kept: None,
            failures: Vec::new(),
            moved: Vec::new(),
        }
    }

    pub fn cancelled() -> Self {
        Self {
            ok: false,
            cancelled: Some(true),
            error: None,
            copied: None,
            skipped: None,
            src_kept: None,
            failures: Vec::new(),
            moved: Vec::new(),
        }
    }

    pub fn failed(error: String) -> Self {
        Self {
            ok: false,
            cancelled: None,
            error: Some(error),
            copied: None,
            skipped: None,
            src_kept: None,
            failures: Vec::new(),
            moved: Vec::new(),
        }
    }

    pub fn with_failures(mut self, failures: Vec<FileFailure>) -> Self {
        self.failures = failures;
        self
    }

    pub fn from_engine(result: Result<CopyStats, CopyError>) -> Self {
        match result {
            Ok(stats) => Self::success(stats),
            Err(CopyError::Aborted) => Self::cancelled(),
            Err(CopyError::Failed(error)) => Self::failed(error),
        }
    }
}

pub fn copy(
    sink: &dyn ProgressSink,
    src: &Path,
    dst: &Path,
    policy: OverwritePolicy,
) -> TransferOut {
    let (result, failures) = CopyEngine::new(sink, policy, src).run_detailed(src, dst);
    TransferOut::from_engine(result).with_failures(failures)
}

#[cfg(test)]
thread_local! {
    pub(crate) static REFUSE_RENAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static APPEARS_BEFORE_RENAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn rename_path(src: &Path, dst: &Path, policy: OverwritePolicy) -> std::io::Result<()> {
    #[cfg(test)]
    if REFUSE_RENAME.with(std::cell::Cell::get) {
        #[cfg(unix)]
        return Err(std::io::Error::from_raw_os_error(libc::EXDEV));
        #[cfg(windows)]
        return Err(std::io::Error::from_raw_os_error(17));
    }
    #[cfg(test)]
    if APPEARS_BEFORE_RENAME.with(std::cell::Cell::get) {
        fs::write(dst, "other program")?;
    }
    if policy.never_replaces() {
        return crate::no_replace::rename_to_free_name(src, dst);
    }
    fs::rename(src, dst)
}

pub fn move_path(
    sink: &dyn ProgressSink,
    src: &Path,
    dst: &Path,
    policy: OverwritePolicy,
) -> TransferOut {
    move_path_then(sink, src, dst, policy, &|| {})
}

pub fn move_path_then(
    sink: &dyn ProgressSink,
    src: &Path,
    dst: &Path,
    policy: OverwritePolicy,
    before_copy: &dyn Fn(),
) -> TransferOut {
    let dst_exists = fs::symlink_metadata(dst).is_ok();
    if dst_exists && policy.keeps_path(src, dst) {
        return kept_in_source();
    }

    match rename_path(src, dst, policy) {
        Ok(()) => {
            return TransferOut::success(CopyStats {
                copied: 1,
                ..CopyStats::default()
            })
        }
        Err(error)
            if error.kind() == std::io::ErrorKind::AlreadyExists && policy.never_replaces() =>
        {
            return kept_in_source();
        }
        Err(error) if !should_copy_instead_of_rename(&error) && !dst_exists => {
            return TransferOut::failed(error.to_string());
        }
        Err(_) => {}
    }

    before_copy();
    let (result, failures, moved) = CopyEngine::new(sink, policy, src).run_move(src, dst);
    let mut out = TransferOut::from_engine(result).with_failures(failures);
    out.moved = moved;
    if out.ok && fs::symlink_metadata(src).is_ok() {
        out.src_kept = Some(true);
    }
    out
}

fn kept_in_source() -> TransferOut {
    let mut out = TransferOut::success(CopyStats {
        skipped_existing: 1,
        ..CopyStats::default()
    });
    out.src_kept = Some(true);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_onto_a_filled_folder_copies_then_removes_the_source() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("new.txt"), "new").unwrap();
        fs::write(dst.join("old.txt"), "old").unwrap();
        let out = move_path(&TransferControlSink, &src, &dst, OverwritePolicy::Overwrite);
        assert!(out.ok && out.src_kept.is_none() && out.failures.is_empty());
        assert!(!src.exists());
        assert_eq!(fs::read_to_string(dst.join("new.txt")).unwrap(), "new");
        assert_eq!(fs::read_to_string(dst.join("old.txt")).unwrap(), "old");
    }

    struct TransferControlSink;

    impl ProgressSink for TransferControlSink {
        fn emit(&self, _: serde_json::Value) {}
        fn is_aborted(&self) -> bool {
            false
        }
    }

    #[test]
    fn test_transfer_out_states() {
        let success = TransferOut::success(CopyStats {
            copied: 5,
            symlinks: 1,
            skipped_existing: 2,
            symlinks_skipped: 1,
        });
        assert!(success.ok);
        assert_eq!(success.copied, Some(6));
        assert_eq!(success.skipped, Some(3));
        assert!(success.cancelled.is_none());

        let cancelled = TransferOut::cancelled();
        assert!(!cancelled.ok);
        assert_eq!(cancelled.cancelled, Some(true));

        let failed = TransferOut::failed("disk full".into());
        assert!(!failed.ok);
        assert_eq!(failed.error.as_deref(), Some("disk full"));

        let from_engine_aborted = TransferOut::from_engine(Err(CopyError::Aborted));
        assert_eq!(from_engine_aborted.cancelled, Some(true));

        let from_engine_failed =
            TransferOut::from_engine(Err(CopyError::Failed("io error".into())));
        assert_eq!(from_engine_failed.error.as_deref(), Some("io error"));
    }

    fn stamped(path: &Path, body: &str, secs: i64) {
        fs::write(path, body).unwrap();
        filetime::set_file_mtime(path, filetime::FileTime::from_unix_time(secs, 0)).unwrap();
    }

    #[test]
    fn move_with_replace_if_newer_moves_only_over_an_older_target() {
        let tmp = tempfile::tempdir().unwrap();
        let sink = crate::batch::Progress::default();
        let dst = tmp.path().join("dst.txt");

        let newer = tmp.path().join("newer.txt");
        stamped(&newer, "incoming", 2_000);
        stamped(&dst, "existing", 1_000);
        let moved = move_path(&sink, &newer, &dst, OverwritePolicy::ReplaceIfNewer);
        assert_eq!(moved.copied, Some(1));
        assert!(!newer.exists());
        assert_eq!(fs::read_to_string(&dst).unwrap(), "incoming");

        let older = tmp.path().join("older.txt");
        stamped(&older, "stale", 500);
        let kept = move_path(&sink, &older, &dst, OverwritePolicy::ReplaceIfNewer);
        assert_eq!(kept.skipped, Some(1));
        assert_eq!(kept.src_kept, Some(true));
        assert!(older.exists());
        assert_eq!(fs::read_to_string(&dst).unwrap(), "incoming");
    }

    #[test]
    fn move_with_replace_if_newer_merges_folders_per_file() {
        let tmp = tempfile::tempdir().unwrap();
        let sink = crate::batch::Progress::default();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        stamped(&src.join("a.txt"), "incoming-a", 3_000);
        stamped(&src.join("b.txt"), "incoming-b", 1_000);
        stamped(&dst.join("a.txt"), "existing-a", 2_000);
        stamped(&dst.join("b.txt"), "existing-b", 2_000);

        let out = move_path(&sink, &src, &dst, OverwritePolicy::ReplaceIfNewer);

        assert_eq!(out.copied, Some(1));
        assert_eq!(out.skipped, Some(1));
        assert_eq!(out.src_kept, Some(true));
        assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "incoming-a");
        assert_eq!(fs::read_to_string(dst.join("b.txt")).unwrap(), "existing-b");
        assert!(src.join("b.txt").exists());
    }

    #[test]
    fn skip_and_keep_both_moves_never_replace_a_file_that_appears_before_the_rename() {
        for policy in [OverwritePolicy::Skip, OverwritePolicy::KeepBoth] {
            let tmp = tempfile::tempdir().unwrap();
            let (src, dst) = (tmp.path().join("a.txt"), tmp.path().join("b.txt"));
            fs::write(&src, "moved").unwrap();
            APPEARS_BEFORE_RENAME.with(|on| on.set(true));
            let out = move_path(&TransferControlSink, &src, &dst, policy);
            APPEARS_BEFORE_RENAME.with(|on| on.set(false));
            assert!(out.ok && out.skipped == Some(1) && out.src_kept == Some(true));
            assert_eq!(fs::read_to_string(&src).unwrap(), "moved");
            assert_eq!(fs::read_to_string(&dst).unwrap(), "other program");
        }
    }

    #[test]
    fn skip_and_keep_both_copies_never_replace_a_file_that_appears_during_the_copy() {
        for policy in [OverwritePolicy::Skip, OverwritePolicy::KeepBoth] {
            let tmp = tempfile::tempdir().unwrap();
            let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
            fs::create_dir_all(&src).unwrap();
            fs::write(src.join("a.txt"), "copy").unwrap();
            let late = dst.join("a.txt");
            let sink = crate::batch::Progress::default();
            sink.set_verify(true);
            let target = late.clone();
            sink.on_copied(move |_| fs::write(&target, "other program").unwrap());

            let out = copy(&sink, &src, &dst, policy);

            assert!(out.ok && out.skipped == Some(1) && out.copied == Some(0));
            assert_eq!(fs::read_to_string(&late).unwrap(), "other program");
            assert_eq!(fs::read_dir(&dst).unwrap().count(), 1);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_that_is_not_a_clone_keeps_the_extended_attributes() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("a.txt"), tmp.path().join("b.txt"));
        fs::write(&src, "tagged").unwrap();
        xattr::set(&src, "user.oryn.tags", b"red").unwrap();
        let sink = crate::batch::Progress::default();
        sink.set_verify(true);

        let out = copy(&sink, &src, &dst, OverwritePolicy::Overwrite);

        assert!(out.ok);
        let copied = xattr::get(&dst, "user.oryn.tags").unwrap();
        assert_eq!(copied.as_deref(), Some(&b"red"[..]));
    }

    struct HookSink<F: Fn() + Send + Sync>(F);

    impl<F: Fn() + Send + Sync> ProgressSink for HookSink<F> {
        fn emit(&self, _: serde_json::Value) {}
        fn is_aborted(&self) -> bool {
            false
        }
        fn copied(&self, _: &Path) {
            (self.0)()
        }
    }

    #[test]
    fn a_file_added_during_a_move_stays_in_the_source() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(dst.join("old.txt"), "old").unwrap();
        fs::write(src.join("a.txt"), "a").unwrap();
        let late = src.join("late.txt");
        let sink = HookSink(|| fs::write(&late, "late").unwrap());

        let out = move_path(&sink, &src, &dst, OverwritePolicy::Overwrite);

        assert_eq!(fs::read_to_string(&late).unwrap(), "late");
        assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "a");
        assert_eq!(out.src_kept, Some(true));
        assert!(out.failures.iter().any(|f| f.src == late));
    }

    fn edit_after_copy(root: &Path, new_body: &str, new_mtime: i64) -> TransferOut {
        let (src, dst) = (root.join("src"), root.join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(dst.join("old.txt"), "old").unwrap();
        stamped(&src.join("a.txt"), "old", 1_000);
        let file = src.join("a.txt");
        let sink = HookSink(|| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            fs::write(&file, new_body).unwrap();
            filetime::set_file_mtime(&file, filetime::FileTime::from_unix_time(new_mtime, 0))
                .unwrap();
        });

        let out = move_path(&sink, &src, &dst, OverwritePolicy::Overwrite);

        assert_eq!(fs::read_to_string(&file).unwrap(), new_body);
        assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "old");
        assert_eq!(out.src_kept, Some(true));
        assert!(out.failures.iter().any(|f| f.src == file));
        out
    }

    #[test]
    fn a_file_whose_size_changed_after_its_copy_stays_in_the_source() {
        let tmp = tempfile::tempdir().unwrap();
        edit_after_copy(tmp.path(), "new text", 1_000);
    }

    #[test]
    fn a_file_with_the_same_size_but_a_new_time_stays_in_the_source() {
        let tmp = tempfile::tempdir().unwrap();
        edit_after_copy(tmp.path(), "new", 2_000);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_edited_to_the_same_size_and_time_after_its_copy_stays_in_the_source() {
        let tmp = tempfile::tempdir().unwrap();
        edit_after_copy(tmp.path(), "new", 1_000);
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_stays_in_the_source_and_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(dst.join("old.txt"), "old").unwrap();
        fs::write(src.join("a.txt"), "a").unwrap();
        let pipe = src.join("pipe");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap();
        assert!(made.success());

        let out = move_path(&TransferControlSink, &src, &dst, OverwritePolicy::Overwrite);

        assert!(fs::symlink_metadata(&pipe).is_ok());
        assert!(!dst.join("pipe").exists());
        assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "a");
        assert_eq!(out.src_kept, Some(true));
        assert!(out.failures.iter().any(|f| f.src == pipe));
    }
}
