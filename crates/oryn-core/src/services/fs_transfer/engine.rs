use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::services::fs_rename::same_entry;
use crate::services::fs_transfer::occupant::Occupant;
use crate::services::fs_transfer::sink::ProgressSink;
use crate::vfs::{VfsRouter, VirtualFileSystem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OverwritePolicy {
    #[default]
    Overwrite,
    Skip,
    KeepBoth,
    ReplaceIfNewer,
}

impl OverwritePolicy {
    pub fn keeps_existing(self) -> bool {
        self != OverwritePolicy::Overwrite
    }

    pub fn never_replaces(self) -> bool {
        matches!(self, OverwritePolicy::Skip | OverwritePolicy::KeepBoth)
    }

    pub fn keeps_path(self, src: &Path, dst: &Path) -> bool {
        let Ok(dst_meta) = fs::symlink_metadata(dst) else {
            return false;
        };
        if self != OverwritePolicy::ReplaceIfNewer {
            return self.keeps_existing();
        }
        let Ok(src_meta) = fs::symlink_metadata(src) else {
            return true;
        };
        if src_meta.is_dir() && dst_meta.is_dir() {
            return false;
        }
        !is_newer(src_meta.modified().ok(), dst_meta.modified().ok())
    }
}

pub fn is_newer(incoming: Option<SystemTime>, existing: Option<SystemTime>) -> bool {
    matches!((incoming, existing), (Some(new), Some(old)) if new > old)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CopyStats {
    pub copied: u64,
    pub skipped_existing: u64,
    pub symlinks: u64,
    pub symlinks_skipped: u64,
}

impl CopyStats {
    pub fn is_complete(&self) -> bool {
        self.skipped_existing == 0 && self.symlinks_skipped == 0
    }
}

#[derive(Debug)]
pub enum CopyError {
    Aborted,
    Failed(String),
}

impl std::fmt::Display for CopyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CopyError::Aborted => write!(f, "aborted"),
            CopyError::Failed(msg) => write!(f, "{msg}"),
        }
    }
}

impl From<std::io::Error> for CopyError {
    fn from(e: std::io::Error) -> Self {
        CopyError::Failed(e.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFailure {
    pub src: PathBuf,
    pub dst: PathBuf,
    pub error: String,
}

pub type Moved = (
    Result<CopyStats, CopyError>,
    Vec<FileFailure>,
    Vec<(PathBuf, PathBuf)>,
);

pub const MISMATCH: &str = "the copy does not match the original";
const STAYED: &str =
    "Stayed in the source: it was not copied in this move, or it changed after its copy started.";
const SPECIAL: &str = "Cannot copy a special file such as a pipe or a socket.";
const TAKEN: &str =
    "Another item in this move already went to this name, so this one stays in the source.";

type Touched = Option<(u64, i64, i64)>;

fn touched(meta: &fs::Metadata) -> Touched {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (meta.nlink() == 1).then(|| (meta.ino(), meta.ctime(), meta.ctime_nsec()))
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

struct Copied {
    path: PathBuf,
    dst: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    touched: Touched,
}

impl Copied {
    fn new(path: &Path, dst: &Path, meta: &fs::Metadata) -> Self {
        Self {
            path: path.to_path_buf(),
            dst: dst.to_path_buf(),
            len: meta.len(),
            modified: meta.modified().ok(),
            touched: touched(meta),
        }
    }

    fn unchanged(&self) -> bool {
        fs::symlink_metadata(&self.path).is_ok_and(|now| {
            now.len() == self.len
                && now.modified().ok() == self.modified
                && (self.touched.is_none() || touched(&now) == self.touched)
        })
    }
}

pub struct CopyEngine<'a> {
    sink: &'a dyn ProgressSink,
    policy: OverwritePolicy,
    rel_base: PathBuf,
    stats: CopyStats,
    failures: Vec<FileFailure>,
    claimed: HashMap<String, Vec<PathBuf>>,
    dirs: Vec<PathBuf>,
    copied: Vec<Copied>,
    kept: Vec<PathBuf>,
    released: Vec<(PathBuf, PathBuf)>,
    whole_folders: bool,
}

impl<'a> CopyEngine<'a> {
    pub fn new(sink: &'a dyn ProgressSink, policy: OverwritePolicy, rel_base: &Path) -> Self {
        Self {
            sink,
            policy,
            rel_base: rel_base.to_path_buf(),
            stats: CopyStats::default(),
            failures: Vec::new(),
            claimed: HashMap::new(),
            dirs: Vec::new(),
            copied: Vec::new(),
            kept: Vec::new(),
            released: Vec::new(),
            whole_folders: false,
        }
    }

    pub fn run_detailed(
        mut self,
        src: &Path,
        dst: &Path,
    ) -> (Result<CopyStats, CopyError>, Vec<FileFailure>) {
        self.whole_folders = true;
        let result = Self::guard_dst_not_inside_src(src, dst)
            .and_then(|_| self.copy_tree(src, dst))
            .map(|_| self.stats);
        (result, self.failures)
    }

    pub fn run_move(mut self, src: &Path, dst: &Path) -> Moved {
        let copied =
            Self::guard_dst_not_inside_src(src, dst).and_then(|_| self.copy_tree(src, dst));
        if copied.is_ok() {
            self.release_source(src, dst);
        }
        let stats = self.stats;
        (copied.map(|_| stats), self.failures, self.released)
    }

    fn release_source(&mut self, src: &Path, dst: &Path) {
        for copied in std::mem::take(&mut self.copied) {
            if copied.unchanged() {
                match fs::remove_file(&copied.path) {
                    Ok(()) => self.released.push((copied.path, copied.dst)),
                    Err(error) => self.failures.push(FileFailure {
                        src: copied.path,
                        dst: copied.dst,
                        error: format!("Copied, but could not be removed from the source: {error}"),
                    }),
                }
            }
        }
        for dir in self.dirs.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
        let mut reported: HashSet<PathBuf> = self.failures.iter().map(|f| f.src.clone()).collect();
        reported.extend(self.kept.iter().cloned());
        self.report_stayed(src, dst, &mut reported);
    }

    fn report_stayed(&mut self, from: &Path, to: &Path, reported: &mut HashSet<PathBuf>) {
        let Ok(meta) = fs::symlink_metadata(from) else {
            return;
        };
        if meta.is_dir() {
            if reported.contains(from) {
                return;
            }
            for name in child_names(from).unwrap_or_default() {
                self.report_stayed(&from.join(&name), &to.join(&name), reported);
            }
            return;
        }
        if reported.insert(from.to_path_buf()) {
            self.failures.push(FileFailure {
                src: from.to_path_buf(),
                dst: to.to_path_buf(),
                error: STAYED.into(),
            });
        }
    }

    fn claim(&mut self, dst: &Path, folder: bool) -> Result<(), CopyError> {
        let written = self
            .claimed
            .entry(dst.to_string_lossy().to_lowercase())
            .or_default();
        let merges = |earlier: &Path| {
            folder && fs::symlink_metadata(earlier).is_ok_and(|meta| meta.is_dir())
        };
        if written
            .iter()
            .any(|earlier| same_entry(earlier, dst) && !merges(earlier))
        {
            return Err(CopyError::Failed(TAKEN.into()));
        }
        written.push(dst.to_path_buf());
        Ok(())
    }

    fn guard_dst_not_inside_src(src: &Path, dst: &Path) -> Result<(), CopyError> {
        let is_real_dir = fs::symlink_metadata(src)
            .map(|m| m.file_type().is_dir())
            .unwrap_or(false);
        if !is_real_dir {
            return Ok(());
        }
        let Ok(src_can) = fs::canonicalize(src) else {
            return Ok(());
        };
        let mut probe = dst.to_path_buf();
        let dst_can = loop {
            if let Ok(resolved) = fs::canonicalize(&probe) {
                break resolved;
            }
            if !probe.pop() {
                return Ok(());
            }
        };
        if dst_can.starts_with(&src_can) {
            return Err(CopyError::Failed(
                "Cannot copy or move a folder into itself or one of its own subfolders.".into(),
            ));
        }
        Ok(())
    }

    fn check_abort(&self) -> Result<(), CopyError> {
        self.sink.wait_if_paused();
        if self.sink.is_aborted() {
            return Err(CopyError::Aborted);
        }
        Ok(())
    }

    fn rel_of(&self, path: &Path) -> String {
        path.strip_prefix(&self.rel_base)
            .unwrap_or(path)
            .to_string_lossy()
            .to_string()
    }

    fn name_of(path: &Path) -> String {
        path.file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    fn copy_tree(&mut self, src: &Path, dst: &Path) -> Result<(), CopyError> {
        self.check_abort()?;

        if same_file(src, dst) {
            return Err(CopyError::Failed("Cannot copy an item onto itself.".into()));
        }

        if is_archive_inner_path(src) {
            return self.extract_from_archive(src, dst);
        }

        let meta = fs::symlink_metadata(src)?;
        let ft = meta.file_type();

        if ft.is_symlink() {
            return self.copy_symlink(src, dst, &meta);
        }
        if ft.is_file() {
            return self.copy_file_checked(src, dst, &meta);
        }
        if !ft.is_dir() {
            return Err(CopyError::Failed(SPECIAL.into()));
        }

        let occupant = Occupant::at(dst);
        if occupant == Occupant::Link && self.policy.keeps_path(src, dst) {
            self.keep(src);
            return Ok(());
        }
        self.claim(dst, true)?;
        if self.whole_folders
            && !self.sink.verify_copies()
            && self.clone_folder_as_a_whole(src, dst, &meta)
        {
            return Ok(());
        }

        if occupant == Occupant::Link {
            occupant.clear(dst)?;
        }
        fs::create_dir_all(dst)?;
        self.dirs.push(src.to_path_buf());
        for name in child_names(src)? {
            let (from, to) = (src.join(&name), dst.join(&name));
            match self.copy_tree(&from, &to) {
                Err(CopyError::Failed(error)) => self.failures.push(FileFailure {
                    src: from,
                    dst: to,
                    error,
                }),
                other => other?,
            }
        }
        if occupant != Occupant::Folder {
            preserve_metadata(&meta, dst);
        }
        Ok(())
    }

    fn place(&self, staged: &Path, dst: &Path) -> std::io::Result<bool> {
        if !self.policy.never_replaces() {
            return put_in_place(staged, dst).map(|()| true);
        }
        match crate::no_replace::rename_to_free_name(staged, dst) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            placed => placed.map(|()| true),
        }
    }

    fn keep(&mut self, src: &Path) {
        self.stats.skipped_existing += 1;
        self.kept.push(src.to_path_buf());
        self.sink
            .emit(json!({"type": "skip", "path": self.rel_of(src)}));
    }

    fn extract_from_archive(&mut self, src: &Path, dst: &Path) -> Result<(), CopyError> {
        VfsRouter::new()
            .extract_to(&src.to_string_lossy(), dst)
            .map_err(|e| CopyError::Failed(e.to_string()))?;
        self.stats.copied += 1;
        self.sink
            .emit(json!({"type": "done", "path": Self::name_of(src)}));
        Ok(())
    }

    fn copy_symlink(
        &mut self,
        src: &Path,
        dst: &Path,
        meta: &fs::Metadata,
    ) -> Result<(), CopyError> {
        let target = fs::read_link(src)?;
        if self.policy.keeps_path(src, dst) {
            self.keep(src);
            return Ok(());
        }
        self.claim(dst, false)?;
        Occupant::at(dst).clear(dst)?;

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&target, dst)?;
            self.stats.symlinks += 1;
            self.copied.push(Copied::new(src, dst, meta));
            self.sink
                .emit(json!({"type": "done", "path": Self::name_of(src)}));
        }
        #[cfg(not(unix))]
        {
            let _ = (target, meta);
            self.stats.symlinks_skipped += 1;
            self.sink
                .emit(json!({"type": "skip", "path": self.rel_of(src), "reason": "symlink"}));
        }
        Ok(())
    }

    fn copy_file_checked(
        &mut self,
        src: &Path,
        dst: &Path,
        meta: &fs::Metadata,
    ) -> Result<(), CopyError> {
        if self.policy.keeps_path(src, dst) {
            self.keep(src);
            return Ok(());
        }
        self.claim(dst, false)?;
        if !self.sink.verify_copies() && self.clone_file_as_is(src, dst, meta) {
            return Ok(());
        }

        let staged = staged_path(dst);
        let swapped = self
            .copy_file_with_progress(src, &staged)
            .map(|_| self.sink.copied(&staged))
            .and_then(|_| self.verify(src, &staged))
            .and_then(|_| {
                keep_extra_data(src, &staged);
                preserve_metadata(meta, &staged);
                self.place(&staged, dst).map_err(CopyError::from)
            });
        match swapped {
            Err(error) => {
                remove_staged(&staged);
                return Err(error);
            }
            Ok(false) => {
                remove_staged(&staged);
                self.keep(src);
                return Ok(());
            }
            Ok(true) => {}
        }
        self.stats.copied += 1;
        self.copied.push(Copied::new(src, dst, meta));
        self.sink
            .emit(json!({"type": "done", "path": Self::name_of(src)}));
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn clone_folder_as_a_whole(&mut self, src: &Path, dst: &Path, meta: &fs::Metadata) -> bool {
        if fs::symlink_metadata(dst).is_ok() {
            return false;
        }
        let Some(tree) = super::clone::plan(src, dst, meta, super::clone::LIMIT) else {
            return false;
        };
        if !super::clone::folder(src, dst, &tree) {
            return false;
        }
        self.record_cloned(&tree);
        true
    }

    #[cfg(not(target_os = "macos"))]
    fn clone_folder_as_a_whole(&mut self, src: &Path, dst: &Path, meta: &fs::Metadata) -> bool {
        let _ = (src, dst, meta);
        false
    }

    #[cfg(target_os = "macos")]
    fn record_cloned(&mut self, tree: &super::clone::Tree) {
        for item in &tree.files {
            self.stats.copied += 1;
            self.sink.copied(&item.dst);
            self.report_file_done(&item.src, item.len);
        }
        for item in &tree.links {
            self.stats.symlinks += 1;
            self.sink
                .emit(json!({"type": "done", "path": Self::name_of(&item.src)}));
        }
    }

    #[cfg(target_os = "macos")]
    fn clone_file_as_is(&mut self, src: &Path, dst: &Path, meta: &fs::Metadata) -> bool {
        if !super::clone::file(src, dst, meta) {
            return false;
        }
        self.stats.copied += 1;
        self.copied.push(Copied::new(src, dst, meta));
        self.sink.copied(dst);
        self.report_file_done(src, meta.len());
        true
    }

    #[cfg(not(target_os = "macos"))]
    fn clone_file_as_is(&mut self, src: &Path, dst: &Path, meta: &fs::Metadata) -> bool {
        let _ = (src, dst, meta);
        false
    }

    #[cfg(target_os = "macos")]
    fn report_file_done(&self, src: &Path, len: u64) {
        let name = Self::name_of(src);
        self.sink.emit(json!({
            "type": "file",
            "path": name,
            "bytes": len,
            "total": len,
            "file": src.to_string_lossy().to_string(),
            "rel": self.rel_of(src),
        }));
        self.sink.emit(json!({"type": "done", "path": name}));
    }

    fn verify(&self, src: &Path, dst: &Path) -> Result<(), CopyError> {
        if !self.sink.verify_copies() {
            return Ok(());
        }
        self.sink
            .emit(json!({"type": "verify", "path": Self::name_of(src)}));
        let sums = self.sha256(src).and_then(|a| Ok((a, self.sha256(dst)?)));
        self.sink.emit(json!({"type": "verified"}));
        let (original, copy) = sums?;
        if original == copy {
            return Ok(());
        }
        Err(CopyError::Failed(MISMATCH.to_string()))
    }

    fn sha256(&self, path: &Path) -> Result<String, CopyError> {
        let mut file = fs::File::open(path)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            self.check_abort()?;
            let read = file.read(&mut buf)?;
            if read == 0 {
                return Ok(hex::encode(hasher.finalize()));
            }
            hasher.update(&buf[..read]);
        }
    }

    fn copy_file_with_progress(&self, src: &Path, dst: &Path) -> Result<(), CopyError> {
        self.check_abort()?;

        let parent = dst
            .parent()
            .ok_or_else(|| CopyError::Failed("no parent".to_string()))?;
        fs::create_dir_all(parent)?;
        let name = Self::name_of(src);
        let rel = self.rel_of(src);
        let total = fs::metadata(src)?.len();

        if try_clone_file(src, dst) {
            self.sink.emit(json!({
                "type": "file",
                "path": name,
                "bytes": total,
                "total": total,
                "file": src.to_string_lossy().to_string(),
                "rel": rel,
            }));
            return Ok(());
        }

        #[cfg(windows)]
        {
            let mut last_emit = std::time::Instant::now();
            let mut on_bytes = |done: u64| {
                let done = done.min(total);
                if self.check_abort().is_err() {
                    return false;
                }
                if done == total || last_emit.elapsed() >= PROGRESS_INTERVAL {
                    last_emit = std::time::Instant::now();
                    self.emit_progress(src, &name, &rel, done, total);
                }
                true
            };
            match next_after_system_copy(try_system_copy(src, dst, &mut on_bytes)) {
                Next::Done => return Ok(()),
                Next::Cancel => return Err(CopyError::Aborted),
                Next::Fail(error) => return Err(error.into()),
                Next::Stream => remove_staged(dst),
            }
        }

        self.copy_file_buffered(src, dst, parent, &name, &rel, total)
    }

    fn emit_progress(&self, src: &Path, name: &str, rel: &str, done: u64, total: u64) {
        self.sink.emit(json!({
            "type": "file",
            "path": name,
            "bytes": done,
            "total": total,
            "file": src.to_string_lossy().to_string(),
            "rel": rel,
        }));
    }

    pub(crate) fn copy_file_buffered(
        &self,
        src: &Path,
        dst: &Path,
        parent: &Path,
        name: &str,
        rel: &str,
        total: u64,
    ) -> Result<(), CopyError> {
        let dst_name = dst
            .file_name()
            .ok_or_else(|| CopyError::Failed("no file name".to_string()))?;

        let mut reader = fs::File::open(src)?;
        let root =
            crate::fs_safe::SafeRoot::open(parent).map_err(|e| CopyError::Failed(e.to_string()))?;
        let mut writer = root
            .create_file(Path::new(dst_name), None)
            .map_err(|e| CopyError::Failed(e.to_string()))?;
        let streamed = self.stream(&mut reader, &mut writer, src, name, rel, total);
        if streamed.is_err() {
            drop(writer);
            let _ = fs::remove_file(dst);
        }
        streamed
    }

    fn stream(
        &self,
        reader: &mut fs::File,
        writer: &mut impl Write,
        src: &Path,
        name: &str,
        rel: &str,
        total: u64,
    ) -> Result<(), CopyError> {
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0u64;

        let mut last_emit = std::time::Instant::now();

        loop {
            self.check_abort()?;
            let read = reader.read(&mut buf)?;
            if read == 0 {
                break;
            }
            writer.write_all(&buf[..read])?;
            done += read as u64;

            let should_emit = done == total || last_emit.elapsed() >= PROGRESS_INTERVAL;
            if should_emit {
                last_emit = std::time::Instant::now();
                self.emit_progress(src, name, rel, done, total);
            }
        }

        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn try_clone_file(src: &Path, dst: &Path) -> bool {
    if dst.symlink_metadata().is_ok() {
        let _ = std::fs::remove_file(dst);
    }
    super::clone::clonefile(src, dst)
}

#[cfg(not(target_os = "macos"))]
fn try_clone_file(_src: &Path, _dst: &Path) -> bool {
    false
}

const PROGRESS_INTERVAL: std::time::Duration = std::time::Duration::from_millis(60);

#[cfg(any(windows, test))]
enum SystemCopy {
    Copied,
    Cancelled,
    Failed { wrote: bool, error: std::io::Error },
}

#[cfg(any(windows, test))]
enum Next {
    Done,
    Cancel,
    Stream,
    Fail(std::io::Error),
}

#[cfg(any(windows, test))]
fn next_after_system_copy(outcome: SystemCopy) -> Next {
    match outcome {
        SystemCopy::Copied => Next::Done,
        SystemCopy::Cancelled => Next::Cancel,
        SystemCopy::Failed { wrote: false, .. } => Next::Stream,
        SystemCopy::Failed { wrote: true, error } => Next::Fail(error),
    }
}

#[cfg(windows)]
struct Relay<'a> {
    on_bytes: &'a mut dyn FnMut(u64) -> bool,
    wrote: bool,
    cancelled: bool,
}

#[cfg(windows)]
unsafe extern "system" fn relay_progress(
    _total: i64,
    transferred: i64,
    _stream_size: i64,
    _stream_done: i64,
    _stream: u32,
    _reason: windows::Win32::Storage::FileSystem::LPPROGRESS_ROUTINE_CALLBACK_REASON,
    _source: windows::Win32::Foundation::HANDLE,
    _target: windows::Win32::Foundation::HANDLE,
    data: *const std::ffi::c_void,
) -> windows::Win32::Storage::FileSystem::COPYPROGRESSROUTINE_PROGRESS {
    use windows::Win32::Storage::FileSystem::{PROGRESS_CANCEL, PROGRESS_CONTINUE};
    let relay = unsafe { &mut *(data as *mut Relay) };
    relay.wrote |= transferred > 0;
    if (relay.on_bytes)(transferred as u64) {
        PROGRESS_CONTINUE
    } else {
        relay.cancelled = true;
        PROGRESS_CANCEL
    }
}

#[cfg(windows)]
fn try_system_copy(src: &Path, dst: &Path, on_bytes: &mut dyn FnMut(u64) -> bool) -> SystemCopy {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{CopyFileExW, COPY_FILE_FAIL_IF_EXISTS};

    fn wide(path: &Path) -> std::io::Result<Vec<u16>> {
        let full = std::path::absolute(path)?;
        let units: Vec<u16> = full.as_os_str().encode_wide().collect();
        Ok(crate::no_replace::long_form(&units)
            .into_iter()
            .chain([0])
            .collect())
    }

    let (from, to) = match (wide(src), wide(dst)) {
        (Ok(from), Ok(to)) => (from, to),
        (Err(error), _) | (_, Err(error)) => {
            return SystemCopy::Failed {
                wrote: false,
                error,
            };
        }
    };

    let mut relay = Relay {
        on_bytes,
        wrote: false,
        cancelled: false,
    };
    let result = unsafe {
        CopyFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            Some(relay_progress),
            Some(&mut relay as *mut Relay as *const std::ffi::c_void),
            None,
            COPY_FILE_FAIL_IF_EXISTS,
        )
    };
    if relay.cancelled {
        return SystemCopy::Cancelled;
    }
    match result {
        Ok(()) => SystemCopy::Copied,
        Err(error) => SystemCopy::Failed {
            wrote: relay.wrote,
            error: std::io::Error::from_raw_os_error((error.code().0 as u32 & 0xFFFF) as i32),
        },
    }
}

fn remove_staged(path: &Path) {
    clear_read_only(path);
    let _ = fs::remove_file(path);
}

#[cfg(windows)]
fn clear_read_only(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path) {
        let mut open = meta.permissions();
        open.set_readonly(false);
        let _ = fs::set_permissions(path, open);
    }
}

#[cfg(not(windows))]
fn clear_read_only(_path: &Path) {}

#[cfg(unix)]
fn keep_extra_data(src: &Path, dst: &Path) {
    let names = xattr::list(src).into_iter().flatten();
    let values = names.filter_map(|name| Some((xattr::get(src, &name).ok()??, name)));
    for (value, name) in values {
        let _ = xattr::set(dst, &name, &value);
    }
}

#[cfg(not(unix))]
fn keep_extra_data(_src: &Path, _dst: &Path) {}

pub(super) fn preserve_metadata(src_meta: &fs::Metadata, dst: &Path) {
    let _ = fs::set_permissions(dst, src_meta.permissions());
    let mtime = filetime::FileTime::from_last_modification_time(src_meta);
    let _ = filetime::set_file_mtime(dst, mtime);
}

fn staged_path(dst: &Path) -> PathBuf {
    static ATTEMPTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    dst.with_file_name(format!(
        ".{:.60}.{}-{}.oryn-part",
        CopyEngine::name_of(dst),
        std::process::id(),
        ATTEMPTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}

#[cfg(not(windows))]
fn put_in_place(staged: &Path, dst: &Path) -> std::io::Result<()> {
    fs::rename(staged, dst)
}

#[cfg(windows)]
fn put_in_place(staged: &Path, dst: &Path) -> std::io::Result<()> {
    let locked = fs::symlink_metadata(dst)
        .ok()
        .filter(|m| m.is_file() && m.permissions().readonly())
        .map(|m| m.permissions());
    let Some(locked) = locked else {
        return fs::rename(staged, dst);
    };
    let mut open = locked.clone();
    open.set_readonly(false);
    fs::set_permissions(dst, open)?;
    fs::rename(staged, dst).inspect_err(|_| {
        let _ = fs::set_permissions(dst, locked);
    })
}

#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(y) = fs::metadata(b) else {
        return false;
    };
    let Ok(x) = fs::metadata(a) else {
        return false;
    };
    if x.dev() != y.dev() || x.ino() != y.ino() {
        return false;
    }
    x.is_dir()
        || x.nlink() == 1
        || matches!(
            (fs::canonicalize(a), fs::canonicalize(b)),
            (Ok(p), Ok(q)) if p == q
        )
}

#[cfg(windows)]
fn same_file(a: &Path, b: &Path) -> bool {
    let Ok(target) = fs::canonicalize(b) else {
        return false;
    };
    fs::canonicalize(a).is_ok_and(|p| p == target)
}

fn child_names(dir: &Path) -> std::io::Result<Vec<std::ffi::OsString>> {
    fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect()
}

fn is_archive_inner_path(src: &Path) -> bool {
    crate::vfs::split_archive(&src.to_string_lossy()).is_some_and(|(_, inner)| !inner.is_empty())
}

pub(crate) fn should_copy_instead_of_rename(error: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        error.raw_os_error() == Some(libc::EXDEV)
    }

    #[cfg(windows)]
    {
        error.raw_os_error() == Some(17)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    #[derive(Default)]
    struct TestSink {
        aborted: AtomicBool,
        verify: AtomicBool,
        abort_on_verify: AtomicBool,
        events: Mutex<Vec<Value>>,
    }

    impl ProgressSink for TestSink {
        fn emit(&self, payload: Value) {
            if payload["type"] == "verify" && self.abort_on_verify.load(Ordering::SeqCst) {
                self.aborted.store(true, Ordering::SeqCst);
            }
            self.events.lock().unwrap().push(payload);
        }
        fn is_aborted(&self) -> bool {
            self.aborted.load(Ordering::SeqCst)
        }
        fn verify_copies(&self) -> bool {
            self.verify.load(Ordering::SeqCst)
        }
    }

    struct HoldAt {
        calls: std::sync::atomic::AtomicUsize,
        at: usize,
        reached: Mutex<std::sync::mpsc::Sender<()>>,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    impl ProgressSink for HoldAt {
        fn emit(&self, _: Value) {}
        fn is_aborted(&self) -> bool {
            false
        }
        fn wait_if_paused(&self) {
            if self.calls.fetch_add(1, Ordering::SeqCst) + 1 == self.at {
                self.reached.lock().unwrap().send(()).unwrap();
                self.release.lock().unwrap().recv().unwrap();
            }
        }
    }

    struct AbortAfter {
        checks: std::sync::atomic::AtomicUsize,
        limit: usize,
    }

    impl ProgressSink for AbortAfter {
        fn emit(&self, _: Value) {}
        fn is_aborted(&self) -> bool {
            self.checks.fetch_add(1, Ordering::SeqCst) >= self.limit
        }
    }

    fn run_copy(src: &Path, dst: &Path, policy: OverwritePolicy) -> CopyStats {
        let sink = TestSink::default();
        let (result, failures) = CopyEngine::new(&sink, policy, src).run_detailed(src, dst);
        assert!(failures.is_empty(), "{failures:?}");
        result.expect("copy should succeed")
    }

    #[test]
    fn copies_tree_with_contents() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"alpha").unwrap();
        fs::write(src.join("sub/b.txt"), b"beta").unwrap();

        let stats = run_copy(&src, &dst, OverwritePolicy::Overwrite);

        assert_eq!(stats.copied, 2);
        assert_eq!(fs::read(dst.join("a.txt")).unwrap(), b"alpha");
        assert_eq!(fs::read(dst.join("sub/b.txt")).unwrap(), b"beta");
    }

    #[test]
    fn skip_policy_keeps_existing_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("f.txt"), b"new").unwrap();
        fs::write(dst.join("f.txt"), b"old").unwrap();

        let stats = run_copy(&src, &dst, OverwritePolicy::Skip);

        assert_eq!(stats.skipped_existing, 1);
        assert_eq!(stats.copied, 0);
        assert_eq!(
            fs::read(dst.join("f.txt")).unwrap(),
            b"old",
            "must not clobber"
        );
        assert!(!stats.is_complete());
    }

    fn stamp(path: &Path, secs: i64) {
        filetime::set_file_mtime(path, filetime::FileTime::from_unix_time(secs, 0)).unwrap();
    }

    fn clash(src_secs: i64, dst_secs: i64) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("f.txt"), b"incoming").unwrap();
        fs::write(dst.join("f.txt"), b"existing").unwrap();
        stamp(&src.join("f.txt"), src_secs);
        stamp(&dst.join("f.txt"), dst_secs);
        (tmp, src, dst)
    }

    #[test]
    fn replace_if_newer_replaces_an_older_target() {
        let (_tmp, src, dst) = clash(2_000, 1_000);

        let stats = run_copy(&src, &dst, OverwritePolicy::ReplaceIfNewer);

        assert_eq!(stats.copied, 1);
        assert_eq!(stats.skipped_existing, 0);
        assert_eq!(fs::read(dst.join("f.txt")).unwrap(), b"incoming");
    }

    #[test]
    fn replace_if_newer_keeps_a_newer_target() {
        let (_tmp, src, dst) = clash(1_000, 2_000);

        let stats = run_copy(&src, &dst, OverwritePolicy::ReplaceIfNewer);

        assert_eq!(stats.copied, 0);
        assert_eq!(stats.skipped_existing, 1);
        assert_eq!(fs::read(dst.join("f.txt")).unwrap(), b"existing");
    }

    #[test]
    fn replace_if_newer_keeps_a_target_with_the_same_time() {
        let (_tmp, src, dst) = clash(1_500, 1_500);

        let stats = run_copy(&src, &dst, OverwritePolicy::ReplaceIfNewer);

        assert_eq!(stats.skipped_existing, 1);
        assert_eq!(fs::read(dst.join("f.txt")).unwrap(), b"existing");
    }

    #[test]
    fn replace_if_newer_decides_per_file_when_folders_merge() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::create_dir_all(dst.join("sub")).unwrap();
        for (root, name, body, secs) in [
            (&src, "old.txt", "incoming-old", 1_000),
            (&src, "new.txt", "incoming-new", 3_000),
            (&src, "sub/deep.txt", "incoming-deep", 3_000),
            (&dst, "old.txt", "existing-old", 2_000),
            (&dst, "new.txt", "existing-new", 2_000),
            (&dst, "sub/deep.txt", "existing-deep", 2_000),
            (&dst, "only-here.txt", "untouched", 2_000),
        ] {
            fs::write(root.join(name), body).unwrap();
            stamp(&root.join(name), secs);
        }
        stamp(&src, 9_000);
        stamp(&dst, 1);

        let stats = run_copy(&src, &dst, OverwritePolicy::ReplaceIfNewer);

        assert_eq!(stats.copied, 2);
        assert_eq!(stats.skipped_existing, 1);
        assert_eq!(fs::read(dst.join("old.txt")).unwrap(), b"existing-old");
        assert_eq!(fs::read(dst.join("new.txt")).unwrap(), b"incoming-new");
        assert_eq!(
            fs::read(dst.join("sub/deep.txt")).unwrap(),
            b"incoming-deep"
        );
        assert_eq!(fs::read(dst.join("only-here.txt")).unwrap(), b"untouched");
    }

    #[test]
    fn replace_if_newer_new_target_is_just_copied() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("f.txt");
        fs::write(&src, b"fresh").unwrap();

        let stats = run_copy(
            &src,
            &tmp.path().join("copy.txt"),
            OverwritePolicy::ReplaceIfNewer,
        );

        assert_eq!(stats.copied, 1);
        assert_eq!(fs::read(tmp.path().join("copy.txt")).unwrap(), b"fresh");
    }

    #[cfg(unix)]
    #[test]
    fn replace_if_newer_decides_for_symlinks_by_the_link_time() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        std::os::unix::fs::symlink("a.txt", src.join("link")).unwrap();
        std::os::unix::fs::symlink("b.txt", dst.join("link")).unwrap();
        filetime::set_symlink_file_times(
            src.join("link"),
            filetime::FileTime::from_unix_time(1_000, 0),
            filetime::FileTime::from_unix_time(1_000, 0),
        )
        .unwrap();
        filetime::set_symlink_file_times(
            dst.join("link"),
            filetime::FileTime::from_unix_time(2_000, 0),
            filetime::FileTime::from_unix_time(2_000, 0),
        )
        .unwrap();

        let kept = run_copy(&src, &dst, OverwritePolicy::ReplaceIfNewer);
        assert_eq!(kept.skipped_existing, 1);
        assert_eq!(fs::read_link(dst.join("link")).unwrap(), Path::new("b.txt"));

        filetime::set_symlink_file_times(
            dst.join("link"),
            filetime::FileTime::from_unix_time(500, 0),
            filetime::FileTime::from_unix_time(500, 0),
        )
        .unwrap();
        let replaced = run_copy(&src, &dst, OverwritePolicy::ReplaceIfNewer);
        assert_eq!(replaced.symlinks, 1);
        assert_eq!(fs::read_link(dst.join("link")).unwrap(), Path::new("a.txt"));
    }

    #[test]
    fn keeps_path_answers_for_every_policy() {
        let (tmp, src, dst) = clash(2_000, 1_000);
        let (s, d) = (src.join("f.txt"), dst.join("f.txt"));
        let missing = tmp.path().join("missing");

        assert!(!OverwritePolicy::Overwrite.keeps_path(&s, &d));
        assert!(OverwritePolicy::Skip.keeps_path(&s, &d));
        assert!(OverwritePolicy::KeepBoth.keeps_path(&s, &d));
        assert!(!OverwritePolicy::ReplaceIfNewer.keeps_path(&s, &d));
        assert!(!OverwritePolicy::Skip.keeps_path(&s, &missing));
        assert!(OverwritePolicy::ReplaceIfNewer.keeps_path(&missing, &d));
        assert!(!OverwritePolicy::ReplaceIfNewer.keeps_path(&src, &dst));
    }

    #[test]
    fn newer_needs_both_times_and_a_strict_gap() {
        let at = |s| Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(s));
        assert!(is_newer(at(2), at(1)));
        assert!(!is_newer(at(1), at(1)));
        assert!(!is_newer(at(1), at(2)));
        assert!(!is_newer(None, at(1)));
        assert!(!is_newer(at(1), None));
    }

    #[test]
    fn overwrite_policy_replaces_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("f.txt"), b"new").unwrap();
        fs::write(dst.join("f.txt"), b"old").unwrap();

        let stats = run_copy(&src, &dst, OverwritePolicy::Overwrite);

        assert_eq!(stats.copied, 1);
        assert_eq!(fs::read(dst.join("f.txt")).unwrap(), b"new");
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_recreated_not_dropped() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("real.txt"), b"data").unwrap();
        std::os::unix::fs::symlink("real.txt", src.join("link.txt")).unwrap();

        let stats = run_copy(&src, &dst, OverwritePolicy::Overwrite);

        assert_eq!(stats.symlinks, 1);
        let target = fs::read_link(dst.join("link.txt")).expect("must be a symlink");
        assert_eq!(target.to_str(), Some("real.txt"));
    }

    #[test]
    fn a_finished_system_copy_is_done() {
        assert!(matches!(
            next_after_system_copy(SystemCopy::Copied),
            Next::Done
        ));
    }

    #[test]
    fn a_cancelled_system_copy_is_cancelled() {
        assert!(matches!(
            next_after_system_copy(SystemCopy::Cancelled),
            Next::Cancel
        ));
    }

    #[test]
    fn a_system_copy_that_fails_before_any_byte_streams_instead() {
        let failed = SystemCopy::Failed {
            wrote: false,
            error: std::io::Error::other("denied"),
        };
        assert!(matches!(next_after_system_copy(failed), Next::Stream));
    }

    #[test]
    fn a_system_copy_that_fails_after_bytes_is_an_error() {
        let failed = SystemCopy::Failed {
            wrote: true,
            error: std::io::Error::other("disk full"),
        };
        assert!(matches!(
            next_after_system_copy(failed),
            Next::Fail(error) if error.to_string() == "disk full"
        ));
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_copy_keeps_the_read_only_state_and_the_modified_time() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        let f = src.join("locked.txt");
        fs::write(&f, b"data").unwrap();
        filetime::set_file_mtime(&f, filetime::FileTime::from_unix_time(1_600_000_000, 0)).unwrap();
        let mut locked = fs::metadata(&f).unwrap().permissions();
        locked.set_readonly(true);
        fs::set_permissions(&f, locked).unwrap();

        run_copy(&src, &dst, OverwritePolicy::Overwrite);

        let copy = dst.join("locked.txt");
        let out = fs::metadata(&copy).unwrap();
        assert!(out.permissions().readonly());
        let mtime = filetime::FileTime::from_last_modification_time(&out);
        assert_eq!(mtime.unix_seconds(), 1_600_000_000);

        for path in [&copy, &f] {
            let mut open = fs::metadata(path).unwrap().permissions();
            open.set_readonly(false);
            fs::set_permissions(path, open).unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_copy_keeps_the_alternate_streams() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        let f = src.join("download.exe");
        fs::write(&f, b"MZ").unwrap();
        let mark = b"[ZoneTransfer]\r\nZoneId=3\r\n";
        fs::write(format!("{}:Zone.Identifier", f.display()), mark).unwrap();

        run_copy(&src, &dst, OverwritePolicy::Overwrite);

        let copy = dst.join("download.exe");
        assert_eq!(
            fs::read(format!("{}:Zone.Identifier", copy.display())).unwrap(),
            mark
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_copy_from_a_path_over_260_characters_works() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        let folder = "a".repeat(200);
        let name = format!("{}.txt", "b".repeat(40));
        fs::create_dir_all(src.join(&folder)).unwrap();
        let f = src.join(&folder).join(&name);
        fs::write(&f, b"long").unwrap();
        assert!(f.as_os_str().len() > 260);

        run_copy(&src, &dst, OverwritePolicy::Overwrite);

        assert_eq!(fs::read(dst.join(&folder).join(&name)).unwrap(), b"long");
    }

    #[cfg(unix)]
    #[test]
    fn permissions_and_mtime_survive_the_copy() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        let f = src.join("script.sh");
        fs::write(&f, b"#!/bin/sh\n").unwrap();
        fs::set_permissions(&f, fs::Permissions::from_mode(0o755)).unwrap();
        filetime::set_file_mtime(&f, filetime::FileTime::from_unix_time(1_600_000_000, 0)).unwrap();

        run_copy(&src, &dst, OverwritePolicy::Overwrite);

        let out = fs::metadata(dst.join("script.sh")).unwrap();
        assert_eq!(out.permissions().mode() & 0o777, 0o755);
        let mtime = filetime::FileTime::from_last_modification_time(&out);
        assert_eq!(mtime.unix_seconds(), 1_600_000_000);
    }

    fn modified_secs(path: &Path) -> i64 {
        let meta = fs::symlink_metadata(path).unwrap();
        filetime::FileTime::from_last_modification_time(&meta).unix_seconds()
    }

    #[cfg(target_os = "macos")]
    struct Unlocked(Vec<PathBuf>);

    #[cfg(target_os = "macos")]
    impl Drop for Unlocked {
        fn drop(&mut self) {
            for path in &self.0 {
                let _ = std::process::Command::new("chflags")
                    .arg("nouchg")
                    .arg(path)
                    .status();
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_folder_to_a_free_name_keeps_links_times_modes_xattrs_and_locks() {
        use std::os::macos::fs::MetadataExt as _;
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;

        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"alpha").unwrap();
        fs::write(src.join("sub/inner.txt"), b"inner").unwrap();
        fs::write(src.join("sub/locked.txt"), b"locked").unwrap();
        std::os::unix::fs::symlink("a.txt", src.join("link")).unwrap();
        fs::set_permissions(src.join("a.txt"), fs::Permissions::from_mode(0o600)).unwrap();
        assert!(Command::new("xattr")
            .args(["-w", "user.note", "hello"])
            .arg(src.join("a.txt"))
            .status()
            .unwrap()
            .success());
        assert!(Command::new("chflags")
            .arg("uchg")
            .arg(src.join("sub/locked.txt"))
            .status()
            .unwrap()
            .success());
        let _unlock = Unlocked(vec![src.join("sub/locked.txt"), dst.join("sub/locked.txt")]);
        let times = [
            (src.join("a.txt"), 1_600_000_000),
            (src.join("sub/inner.txt"), 1_500_000_000),
            (src.join("sub"), 1_400_000_000),
            (src.clone(), 1_450_000_000),
        ];
        for (path, secs) in &times {
            filetime::set_file_mtime(path, filetime::FileTime::from_unix_time(*secs, 0)).unwrap();
        }

        let stats = run_copy(&src, &dst, OverwritePolicy::Overwrite);

        assert_eq!(stats.copied, 3);
        assert_eq!(stats.symlinks, 1);
        assert_eq!(fs::read(dst.join("sub/inner.txt")).unwrap(), b"inner");
        assert_eq!(fs::read_link(dst.join("link")).unwrap(), Path::new("a.txt"));
        let mode = fs::symlink_metadata(dst.join("a.txt"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o7777, 0o600);
        let note = Command::new("xattr")
            .args(["-p", "user.note"])
            .arg(dst.join("a.txt"))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&note.stdout).trim(), "hello");
        assert_ne!(
            fs::symlink_metadata(dst.join("sub/locked.txt"))
                .unwrap()
                .st_flags()
                & 0x2,
            0
        );
        for (path, _) in &times {
            let copy = dst.join(path.strip_prefix(&src).unwrap());
            assert_eq!(modified_secs(&copy), modified_secs(path));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_folder_copy_reports_each_file_and_link_once_with_its_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"alpha").unwrap();
        fs::write(src.join("sub/b.txt"), b"bet").unwrap();
        std::os::unix::fs::symlink("a.txt", src.join("link")).unwrap();
        let sink = TestSink::default();

        let (result, failures) =
            CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src).run_detailed(&src, &dst);

        assert!(failures.is_empty());
        assert_eq!(result.unwrap().copied, 2);
        let events = sink.events.lock().unwrap();
        let done = events.iter().filter(|e| e["type"] == "done").count();
        let bytes: u64 = events
            .iter()
            .filter(|e| e["type"] == "file")
            .map(|e| e["bytes"].as_u64().unwrap())
            .sum();
        assert_eq!(done, 3);
        assert_eq!(bytes, 8);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn verify_on_copies_a_folder_one_file_at_a_time() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"alpha").unwrap();
        fs::write(src.join("sub/b.txt"), b"beta").unwrap();
        let sink = TestSink::default();
        sink.verify.store(true, Ordering::SeqCst);

        let (result, failures) =
            CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src).run_detailed(&src, &dst);

        assert!(failures.is_empty());
        assert_eq!(result.unwrap().copied, 2);
        let verified = sink
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e["type"] == "verify")
            .count();
        assert_eq!(verified, 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_inside_a_folder_is_listed_and_the_rest_are_copied() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"alpha").unwrap();
        fs::write(src.join("sub/c.txt"), b"c").unwrap();
        assert!(std::process::Command::new("mkfifo")
            .arg(src.join("pipe"))
            .status()
            .unwrap()
            .success());
        let sink = TestSink::default();

        let (result, failures) =
            CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src).run_detailed(&src, &dst);

        assert_eq!(result.unwrap().copied, 2);
        assert_eq!(
            failures,
            vec![FileFailure {
                src: src.join("pipe"),
                dst: dst.join("pipe"),
                error: SPECIAL.into(),
            }]
        );
        assert_eq!(fs::read(dst.join("sub/c.txt")).unwrap(), b"c");
        assert!(fs::symlink_metadata(dst.join("pipe")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_file_in_a_folder_is_listed_once_and_the_rest_are_copied() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"alpha").unwrap();
        fs::write(src.join("sub/b.txt"), b"bravo").unwrap();
        fs::write(src.join("sub/c.txt"), b"charlie").unwrap();
        fs::set_permissions(src.join("sub/b.txt"), fs::Permissions::from_mode(0o000)).unwrap();
        let sink = TestSink::default();

        let (result, failures) =
            CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src).run_detailed(&src, &dst);

        assert_eq!(result.unwrap().copied, 2);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].src, src.join("sub/b.txt"));
        assert_eq!(names_in(&dst.join("sub")), ["c.txt"]);
        assert_eq!(fs::read(dst.join("a.txt")).unwrap(), b"alpha");
    }

    #[test]
    fn a_single_file_to_a_free_name_leaves_no_temporary_name() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a.txt");
        let out = tmp.path().join("out");
        fs::create_dir_all(&out).unwrap();
        fs::write(&src, b"alpha").unwrap();
        filetime::set_file_mtime(&src, filetime::FileTime::from_unix_time(1_600_000_000, 0))
            .unwrap();

        run_copy(&src, &out.join("a.txt"), OverwritePolicy::Overwrite);

        assert_eq!(fs::read(out.join("a.txt")).unwrap(), b"alpha");
        assert_eq!(names_in(&out), ["a.txt"]);
        assert_eq!(modified_secs(&out.join("a.txt")), 1_600_000_000);
    }

    #[cfg(unix)]
    #[test]
    fn a_single_file_copy_keeps_its_setuid_bit() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("tool");
        let dst = tmp.path().join("tool copy");
        fs::write(&src, b"run").unwrap();
        fs::set_permissions(&src, fs::Permissions::from_mode(0o4755)).unwrap();

        run_copy(&src, &dst, OverwritePolicy::Overwrite);

        let mode = fs::metadata(&dst).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o4755);
    }

    #[test]
    fn abort_stops_the_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("f.txt"), b"x").unwrap();

        let sink = TestSink::default();
        sink.aborted.store(true, Ordering::SeqCst);
        let err = CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src)
            .run_detailed(&src, &tmp.path().join("dst"))
            .0
            .unwrap_err();
        assert!(matches!(err, CopyError::Aborted));
    }

    #[test]
    fn test_throttled_copy_and_clonefile_behavior() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src_large.bin");
        let dst = tmp.path().join("dst_large.bin");

        let data = vec![0xABu8; 2 * 1024 * 1024];
        fs::write(&src, &data).unwrap();

        let sink = TestSink::default();
        let stats = CopyEngine::new(&sink, OverwritePolicy::Overwrite, tmp.path())
            .run_detailed(&src, &dst)
            .0
            .unwrap();

        assert_eq!(stats.copied, 1);
        assert_eq!(fs::read(&dst).unwrap(), data);

        let events = sink.events.lock().unwrap();
        assert!(!events.is_empty(), "Must emit progress events");
        let last_file_event = events
            .iter()
            .rfind(|e| e.get("type").and_then(|t| t.as_str()) == Some("file"));
        if let Some(ev) = last_file_event {
            assert_eq!(
                ev.get("bytes").and_then(|b| b.as_u64()),
                Some(2 * 1024 * 1024)
            );
        }
    }

    #[test]
    fn test_streaming_copy_cross_platform_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src_stream.bin");
        let dst = tmp.path().join("dst_stream.bin");

        let data = vec![0x3Cu8; 1024 * 1024 + 128];
        fs::write(&src, &data).unwrap();

        let sink = TestSink::default();
        let engine = CopyEngine::new(&sink, OverwritePolicy::Overwrite, tmp.path());
        engine
            .copy_file_buffered(
                &src,
                &dst,
                tmp.path(),
                "src_stream.bin",
                "src_stream.bin",
                data.len() as u64,
            )
            .unwrap();

        assert_eq!(fs::read(&dst).unwrap(), data);
        let events = sink.events.lock().unwrap();
        assert!(
            !events.is_empty(),
            "Must emit progress events during streaming"
        );
        let last_event = events
            .iter()
            .rfind(|e| e.get("type").and_then(|t| t.as_str()) == Some("file"));
        assert!(last_event.is_some());
        assert_eq!(
            last_event.unwrap().get("bytes").and_then(|b| b.as_u64()),
            Some(data.len() as u64)
        );
    }

    #[test]
    fn a_file_paused_mid_stream_keeps_a_partial_copy_until_resumed() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("big.bin");
        let dst = tmp.path().join("out.bin");
        let data: Vec<u8> = (0..4 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
        fs::write(&src, &data).unwrap();
        let (reached_tx, reached_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let sink = HoldAt {
            calls: Default::default(),
            at: 6,
            reached: Mutex::new(reached_tx),
            release: Mutex::new(release_rx),
        };
        std::thread::scope(|scope| {
            let copying = scope.spawn(|| {
                CopyEngine::new(&sink, OverwritePolicy::Overwrite, tmp.path())
                    .copy_file_buffered(
                        &src,
                        &dst,
                        tmp.path(),
                        "big.bin",
                        "big.bin",
                        data.len() as u64,
                    )
                    .unwrap();
            });
            reached_rx.recv().unwrap();
            let partial = fs::metadata(&dst).unwrap().len();
            assert!(partial > 0 && partial < data.len() as u64, "{partial}");
            release_tx.send(()).unwrap();
            copying.join().unwrap();
        });
        assert_eq!(fs::read(&dst).unwrap(), data);
    }

    #[test]
    fn a_copy_cut_short_leaves_no_partial_file() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("big.bin");
        let dst = tmp.path().join("out.bin");
        fs::write(&src, vec![7u8; 100 * 1024]).unwrap();
        let sink = AbortAfter {
            checks: Default::default(),
            limit: 1,
        };
        let err = CopyEngine::new(&sink, OverwritePolicy::Overwrite, tmp.path())
            .copy_file_buffered(&src, &dst, tmp.path(), "big.bin", "big.bin", 100 * 1024)
            .unwrap_err();
        assert!(matches!(err, CopyError::Aborted));
        assert!(!dst.exists());
    }

    #[test]
    fn a_failed_file_is_listed_and_the_rest_are_copied() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::create_dir_all(dst.join("sub/b.txt")).unwrap();
        for name in ["a.txt", "sub/b.txt", "sub/c.txt"] {
            fs::write(src.join(name), name).unwrap();
        }
        let sink = TestSink::default();
        let (result, failures) =
            CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src).run_detailed(&src, &dst);
        assert_eq!(result.unwrap().copied, 2);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].src, src.join("sub/b.txt"));
        assert_eq!(failures[0].dst, dst.join("sub/b.txt"));
        assert_eq!(fs::read(dst.join("sub/c.txt")).unwrap(), b"sub/c.txt");
        assert_eq!(names_in(&dst.join("sub")), ["b.txt", "c.txt"]);
    }

    #[test]
    fn verify_hashes_each_copied_file_and_says_so() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), b"alpha").unwrap();
        fs::write(src.join("empty.txt"), b"").unwrap();
        let sink = TestSink::default();
        sink.verify.store(true, Ordering::SeqCst);
        let (result, failures) =
            CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src).run_detailed(&src, &dst);
        assert_eq!(result.unwrap().copied, 2);
        assert!(failures.is_empty());
        let kinds: Vec<String> = sink
            .events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| e["type"].as_str().map(str::to_string))
            .filter(|t| t.starts_with("verif"))
            .collect();
        assert_eq!(kinds, ["verify", "verified", "verify", "verified"]);
    }

    #[test]
    fn a_cancel_during_verify_stops_the_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a.txt");
        fs::write(&src, b"alpha").unwrap();
        let sink = TestSink::default();
        sink.verify.store(true, Ordering::SeqCst);
        sink.abort_on_verify.store(true, Ordering::SeqCst);
        let (result, _) = CopyEngine::new(&sink, OverwritePolicy::Overwrite, tmp.path())
            .run_detailed(&src, &tmp.path().join("b.txt"));
        assert!(matches!(result, Err(CopyError::Aborted)));
    }

    struct CorruptOnVerify {
        dir: PathBuf,
    }

    impl ProgressSink for CorruptOnVerify {
        fn emit(&self, payload: Value) {
            if payload["type"] != "verify" {
                return;
            }
            for entry in fs::read_dir(&self.dir).unwrap() {
                let path = entry.unwrap().path();
                if path.file_name() != Some(std::ffi::OsStr::new("f.txt")) {
                    fs::write(path, b"garbage").unwrap();
                }
            }
        }
        fn is_aborted(&self) -> bool {
            false
        }
        fn verify_copies(&self) -> bool {
            true
        }
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    }

    fn cancelled_copy_keeps_the_old_file(limit: usize) {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("f.txt"), vec![7u8; 1024 * 1024]).unwrap();
        fs::write(dst.join("f.txt"), b"old").unwrap();
        let sink = AbortAfter {
            checks: Default::default(),
            limit,
        };

        let (result, _) = CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src)
            .run_detailed(&src.join("f.txt"), &dst.join("f.txt"));

        assert!(matches!(result, Err(CopyError::Aborted)));
        assert_eq!(fs::read(dst.join("f.txt")).unwrap(), b"old");
        assert_eq!(names_in(&dst), ["f.txt"]);
    }

    #[test]
    fn a_cancel_at_the_start_of_a_replace_keeps_the_old_file() {
        cancelled_copy_keeps_the_old_file(1);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_cancel_mid_stream_keeps_the_old_file_and_leaves_no_part() {
        cancelled_copy_keeps_the_old_file(3);
    }

    #[test]
    fn a_failed_verify_keeps_the_old_file_and_leaves_no_part() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("f.txt"), b"incoming").unwrap();
        fs::write(dst.join("f.txt"), b"old").unwrap();
        let sink = CorruptOnVerify { dir: dst.clone() };

        let (result, failures) =
            CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src).run_detailed(&src, &dst);

        assert!(result.is_ok());
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].error, MISMATCH);
        assert_eq!(fs::read(dst.join("f.txt")).unwrap(), b"old");
        assert_eq!(names_in(&dst), ["f.txt"]);
    }

    #[test]
    fn a_completed_replace_leaves_only_the_final_name() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("f.txt"), b"incoming").unwrap();
        fs::write(dst.join("f.txt"), b"old").unwrap();
        let sink = TestSink::default();
        sink.verify.store(true, Ordering::SeqCst);

        CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src)
            .run_detailed(&src, &dst)
            .0
            .unwrap();

        assert_eq!(fs::read(dst.join("f.txt")).unwrap(), b"incoming");
        assert_eq!(names_in(&dst), ["f.txt"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_copied_onto_itself_through_a_link_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        let alias = tmp.path().join("alias");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("f.txt"), b"keep me").unwrap();
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        let sink = TestSink::default();

        let (result, _) = CopyEngine::new(&sink, OverwritePolicy::Overwrite, &alias)
            .run_detailed(&alias.join("f.txt"), &real.join("f.txt"));

        assert!(matches!(result, Err(CopyError::Failed(_))));
        assert_eq!(fs::read(real.join("f.txt")).unwrap(), b"keep me");
    }

    #[cfg(unix)]
    #[test]
    fn a_hard_link_under_another_name_is_replaced_and_keeps_its_content() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("f.txt"), b"keep me").unwrap();
        fs::hard_link(dir.join("f.txt"), dir.join("hard.txt")).unwrap();
        let sink = TestSink::default();

        let (result, _) = CopyEngine::new(&sink, OverwritePolicy::Overwrite, dir)
            .run_detailed(&dir.join("hard.txt"), &dir.join("f.txt"));

        assert!(result.is_ok());
        assert_eq!(fs::read(dir.join("f.txt")).unwrap(), b"keep me");
        assert_eq!(fs::read(dir.join("hard.txt")).unwrap(), b"keep me");
        assert_eq!(names_in(dir), ["f.txt", "hard.txt"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_to_the_target_is_refused_and_keeps_the_content() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("f.txt"), b"keep me").unwrap();
        std::os::unix::fs::symlink("f.txt", dir.join("soft.txt")).unwrap();
        let sink = TestSink::default();

        let (result, _) = CopyEngine::new(&sink, OverwritePolicy::Overwrite, dir)
            .run_detailed(&dir.join("soft.txt"), &dir.join("f.txt"));

        assert!(matches!(result, Err(CopyError::Failed(_))));
        assert_eq!(fs::read(dir.join("f.txt")).unwrap(), b"keep me");
        assert!(fs::symlink_metadata(dir.join("soft.txt"))
            .unwrap()
            .file_type()
            .is_symlink());
    }

    fn copies_a_long_name(name: &str, replace: bool) {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join(name), b"incoming").unwrap();
        if replace {
            fs::write(dst.join(name), b"old").unwrap();
        }
        let sink = TestSink::default();

        let (result, failures) =
            CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src).run_detailed(&src, &dst);

        assert!(result.is_ok() && failures.is_empty(), "{failures:?}");
        assert_eq!(fs::read(dst.join(name)).unwrap(), b"incoming");
        assert_eq!(names_in(&dst), [name]);
    }

    #[test]
    fn a_250_letter_name_copies_fresh() {
        copies_a_long_name(&"a".repeat(250), false);
    }

    #[test]
    fn a_250_letter_name_replaces() {
        copies_a_long_name(&"a".repeat(250), true);
    }

    #[test]
    fn an_80_cyrillic_letter_name_copies_fresh() {
        copies_a_long_name(&"я".repeat(80), false);
    }

    #[test]
    fn an_80_cyrillic_letter_name_replaces() {
        copies_a_long_name(&"я".repeat(80), true);
    }

    #[test]
    fn a_250_byte_cyrillic_name_replaces() {
        copies_a_long_name(&"я".repeat(125), true);
    }

    #[test]
    fn a_read_only_target_is_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("f.txt"), b"incoming").unwrap();
        fs::write(dst.join("f.txt"), b"old").unwrap();
        let mut perms = fs::metadata(dst.join("f.txt")).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(dst.join("f.txt"), perms).unwrap();
        let sink = TestSink::default();

        let (result, _) = CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src)
            .run_detailed(&src.join("f.txt"), &dst.join("f.txt"));

        assert!(result.is_ok());
        assert_eq!(fs::read(dst.join("f.txt")).unwrap(), b"incoming");
        assert_eq!(names_in(&dst), ["f.txt"]);
    }

    #[cfg(windows)]
    #[test]
    fn a_read_only_target_in_use_stays_as_it_was() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("f.txt"), b"incoming").unwrap();
        fs::write(dst.join("f.txt"), b"old").unwrap();
        let mut perms = fs::metadata(dst.join("f.txt")).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(dst.join("f.txt"), perms).unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(dst.join("f.txt"))
            .unwrap();
        let sink = TestSink::default();

        let (result, _) = CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src)
            .run_detailed(&src.join("f.txt"), &dst.join("f.txt"));
        drop(held);

        assert!(matches!(result, Err(CopyError::Failed(_))));
        assert_eq!(fs::read(dst.join("f.txt")).unwrap(), b"old");
        assert!(fs::metadata(dst.join("f.txt"))
            .unwrap()
            .permissions()
            .readonly());
        assert_eq!(names_in(&dst), ["f.txt"]);
    }

    #[test]
    fn a_second_source_for_a_taken_name_stays_in_its_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b, dst) = (
            tmp.path().join("a"),
            tmp.path().join("b"),
            tmp.path().join("dst"),
        );
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("x.txt"), b"from a").unwrap();
        fs::write(b.join("x.txt"), b"from b").unwrap();
        let sink = TestSink::default();
        let mut engine = CopyEngine::new(&sink, OverwritePolicy::Overwrite, tmp.path());

        engine
            .copy_tree(&a.join("x.txt"), &dst.join("x.txt"))
            .unwrap();
        let second = engine.copy_tree(&b.join("x.txt"), &dst.join("x.txt"));

        assert!(matches!(second, Err(CopyError::Failed(_))));
        assert_eq!(fs::read(dst.join("x.txt")).unwrap(), b"from a");
        assert_eq!(fs::read(b.join("x.txt")).unwrap(), b"from b");
    }

    #[test]
    fn case_twins_are_refused_only_where_the_disk_ignores_case() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b, dst) = (
            tmp.path().join("a"),
            tmp.path().join("b"),
            tmp.path().join("dst"),
        );
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("Makefile"), b"upper").unwrap();
        fs::write(b.join("makefile"), b"lower").unwrap();
        fs::write(tmp.path().join("probe"), b"").unwrap();
        let ignores_case = tmp.path().join("PROBE").exists();
        let sink = TestSink::default();
        let mut engine = CopyEngine::new(&sink, OverwritePolicy::Overwrite, tmp.path());

        engine
            .copy_tree(&a.join("Makefile"), &dst.join("Makefile"))
            .unwrap();
        let second = engine.copy_tree(&b.join("makefile"), &dst.join("makefile"));

        assert_eq!(fs::read(dst.join("Makefile")).unwrap(), b"upper");
        assert_eq!(second.is_err(), ignores_case);
        let expected = ["lower", "upper"][usize::from(ignores_case)];
        assert_eq!(fs::read_to_string(dst.join("makefile")).unwrap(), expected);
    }

    #[cfg(unix)]
    #[test]
    fn a_hard_linked_target_under_another_name_is_replaced_for_each_name() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(dst.join("a.txt"), b"old").unwrap();
        fs::hard_link(dst.join("a.txt"), dst.join("b.txt")).unwrap();
        fs::write(src.join("a.txt"), b"new a").unwrap();
        fs::write(src.join("b.txt"), b"new b").unwrap();
        let sink = TestSink::default();

        let (result, failures) =
            CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src).run_detailed(&src, &dst);

        assert!(result.is_ok() && failures.is_empty(), "{failures:?}");
        assert_eq!(fs::read(dst.join("a.txt")).unwrap(), b"new a");
        assert_eq!(fs::read(dst.join("b.txt")).unwrap(), b"new b");
    }

    #[cfg(unix)]
    #[test]
    fn a_copied_item_that_cannot_be_removed_stays_and_is_reported() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(dst.join("old.txt"), b"old").unwrap();
        fs::write(src.join("a.txt"), b"alpha").unwrap();
        std::os::unix::fs::symlink("a.txt", src.join("link")).unwrap();
        fs::set_permissions(&src, fs::Permissions::from_mode(0o555)).unwrap();
        let sink = TestSink::default();

        let (result, failures, _) =
            CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src).run_move(&src, &dst);
        fs::set_permissions(&src, fs::Permissions::from_mode(0o755)).unwrap();

        assert!(result.is_ok());
        assert_eq!(fs::read(dst.join("a.txt")).unwrap(), b"alpha");
        assert_eq!(fs::read(src.join("a.txt")).unwrap(), b"alpha");
        assert!(fs::symlink_metadata(src.join("link")).is_ok());
        for name in ["a.txt", "link"] {
            let reported = failures.iter().any(|f| {
                f.src == src.join(name)
                    && f.error
                        .starts_with("Copied, but could not be removed from the source: ")
            });
            assert!(reported, "{name}: {failures:?}");
        }
    }

    #[test]
    fn a_move_into_its_own_folder_is_refused_and_keeps_every_file() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(src.join("inner")).unwrap();
        fs::write(src.join("a.txt"), b"alpha").unwrap();
        let sink = TestSink::default();

        let (result, failures, _) = CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src)
            .run_move(&src, &src.join("inner/src"));

        assert!(result.is_err() && failures.is_empty());
        assert_eq!(fs::read(src.join("a.txt")).unwrap(), b"alpha");
        assert_eq!(names_in(&src.join("inner")), Vec::<String>::new());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_cannot_replace_the_copy_of_a_folder_where_the_disk_ignores_case() {
        let tmp = tempfile::tempdir().unwrap();
        let (one, two, dst) = (
            tmp.path().join("one"),
            tmp.path().join("two"),
            tmp.path().join("dst"),
        );
        fs::create_dir_all(one.join("Docs")).unwrap();
        fs::create_dir_all(&two).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(one.join("Docs/a.txt"), "a").unwrap();
        std::os::unix::fs::symlink("elsewhere", two.join("docs")).unwrap();
        let sink = TestSink::default();
        let mut engine = CopyEngine::new(&sink, OverwritePolicy::Overwrite, tmp.path());
        engine
            .copy_tree(&one.join("Docs"), &dst.join("Docs"))
            .unwrap();
        let ignores_case = dst.join("DOCS").exists();
        let link = engine.copy_tree(&two.join("docs"), &dst.join("DOCS"));
        assert_eq!(link.is_err(), ignores_case);
        assert_eq!(fs::read_to_string(dst.join("Docs/a.txt")).unwrap(), "a");
    }

    #[test]
    fn a_name_taken_by_a_folder_is_refused_to_a_file_but_a_folder_may_merge() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::create_dir_all(dst.join("sub")).unwrap();
        fs::write(src.join("sub/a.txt"), "a").unwrap();
        fs::write(src.join("plain"), "p").unwrap();
        let sink = TestSink::default();
        let mut engine = CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src);
        engine
            .copy_tree(&src.join("sub"), &dst.join("sub"))
            .unwrap();
        engine
            .copy_tree(&src.join("sub"), &dst.join("sub"))
            .unwrap();
        assert!(matches!(
            engine.copy_tree(&src.join("plain"), &dst.join("sub")),
            Err(CopyError::Failed(_))
        ));
        assert_eq!(fs::read_to_string(dst.join("sub/a.txt")).unwrap(), "a");
    }

    #[test]
    fn staged_names_differ_for_each_attempt() {
        let dst = Path::new("/x/file.txt");
        let (first, second) = (staged_path(dst), staged_path(dst));
        assert_ne!(first, second);
        assert!(CopyEngine::name_of(&first).starts_with(".file.txt."));
        assert!(CopyEngine::name_of(&first).ends_with(".oryn-part"));
    }

    #[cfg(unix)]
    fn linked_subfolder() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst, outside) = (
            tmp.path().join("src"),
            tmp.path().join("dst"),
            tmp.path().join("outside"),
        );
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(src.join("sub/a.txt"), "new").unwrap();
        fs::write(src.join("sub/b.txt"), "added").unwrap();
        fs::write(outside.join("a.txt"), "outside").unwrap();
        std::os::unix::fs::symlink(&outside, dst.join("sub")).unwrap();
        (tmp, src, dst, outside)
    }

    #[cfg(unix)]
    fn outside_is_untouched(outside: &Path) {
        assert_eq!(
            fs::read_to_string(outside.join("a.txt")).unwrap(),
            "outside"
        );
        assert!(!outside.join("b.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_never_replaces_a_filled_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(dst.join("docs")).unwrap();
        fs::write(dst.join("docs/keep.txt"), "keep").unwrap();
        std::os::unix::fs::symlink("/tmp", src.join("docs")).unwrap();
        let sink = TestSink::default();
        let (result, failures) =
            CopyEngine::new(&sink, OverwritePolicy::Overwrite, &src).run_detailed(&src, &dst);
        result.unwrap();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].error, super::super::occupant::FOLDER_IN_THE_WAY);
        assert_eq!(
            fs::read_to_string(dst.join("docs/keep.txt")).unwrap(),
            "keep"
        );
        assert!(!fs::symlink_metadata(dst.join("docs"))
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_still_replaces_a_file_or_a_link() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        std::os::unix::fs::symlink("a", src.join("file")).unwrap();
        std::os::unix::fs::symlink("b", src.join("link")).unwrap();
        fs::write(dst.join("file"), "old").unwrap();
        std::os::unix::fs::symlink("old", dst.join("link")).unwrap();
        let stats = run_copy(&src, &dst, OverwritePolicy::Overwrite);
        assert_eq!(stats.symlinks, 2);
        assert_eq!(fs::read_link(dst.join("file")).unwrap(), Path::new("a"));
        assert_eq!(fs::read_link(dst.join("link")).unwrap(), Path::new("b"));
    }

    #[cfg(unix)]
    #[test]
    fn replace_swaps_a_linked_subfolder_for_a_real_one_and_leaves_its_target() {
        let (_tmp, src, dst, outside) = linked_subfolder();
        let stats = run_copy(&src, &dst, OverwritePolicy::Overwrite);
        assert_eq!(stats.copied, 2);
        outside_is_untouched(&outside);
        assert!(fs::symlink_metadata(dst.join("sub")).unwrap().is_dir());
        assert_eq!(fs::read_to_string(dst.join("sub/a.txt")).unwrap(), "new");
        assert_eq!(fs::read_to_string(dst.join("sub/b.txt")).unwrap(), "added");
    }

    #[cfg(unix)]
    #[test]
    fn skip_keeps_a_linked_subfolder_and_writes_nothing_through_it() {
        let (_tmp, src, dst, outside) = linked_subfolder();
        let stats = run_copy(&src, &dst, OverwritePolicy::Skip);
        assert_eq!((stats.copied, stats.skipped_existing), (0, 1));
        outside_is_untouched(&outside);
        assert_eq!(fs::read_link(dst.join("sub")).unwrap(), outside);
    }

    #[cfg(unix)]
    #[test]
    fn a_move_kept_by_a_linked_subfolder_stays_without_noise() {
        let (_tmp, src, dst, outside) = linked_subfolder();
        let sink = TestSink::default();
        let (result, failures, released) =
            CopyEngine::new(&sink, OverwritePolicy::Skip, &src).run_move(&src, &dst);
        assert_eq!(result.unwrap().skipped_existing, 1);
        assert!(failures.is_empty() && released.is_empty(), "{failures:?}");
        outside_is_untouched(&outside);
        assert!(src.join("sub/a.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_merge_leaves_the_mode_of_an_existing_folder_alone() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        fs::create_dir_all(src.join("private")).unwrap();
        fs::create_dir_all(src.join("fresh")).unwrap();
        fs::create_dir_all(dst.join("private")).unwrap();
        fs::set_permissions(src.join("private"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(src.join("fresh"), fs::Permissions::from_mode(0o750)).unwrap();
        fs::set_permissions(dst.join("private"), fs::Permissions::from_mode(0o700)).unwrap();
        for policy in [OverwritePolicy::Skip, OverwritePolicy::Overwrite] {
            run_copy(&src, &dst, policy);
            let mode =
                |name: &str| fs::metadata(dst.join(name)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode("private"), 0o700);
            assert_eq!(mode("fresh"), 0o750);
        }
    }
}
