use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use serde_json::json;
use ssh2::RenameFlags;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use super::mount;
use super::ops;
use super::session::RemoteSession;
use crate::batch::BatchReport;
use crate::clash::{compare, facts_of, whole_secs, Clash, Facts};
use crate::services::fs_size::path_size;
use crate::services::fs_transfer::sink::ProgressSink;
use crate::services::fs_transfer::{is_newer, OverwritePolicy};
use crate::ui::rename::numbered_name;
use crate::vfs::CLOSED;

const CHUNK: usize = 64 * 1024;

#[derive(Debug, Default)]
pub struct UploadOutcome {
    pub report: BatchReport,
    pub landed: Vec<PathBuf>,
    pub sent: Vec<Sent>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Sent {
    pub item: PathBuf,
    pub files: Vec<PathBuf>,
    pub folders: Vec<PathBuf>,
}

impl Sent {
    fn new(item: &Path) -> Self {
        Self {
            item: item.to_path_buf(),
            ..Self::default()
        }
    }

    pub fn remove(&self) -> Vec<String> {
        let mut failed = Vec::new();
        for file in &self.files {
            if let Err(e) = std::fs::remove_file(file) {
                failed.push(format!("{}: {e}", file.display()));
            }
        }
        for folder in &self.folders {
            match std::fs::remove_dir(folder) {
                Err(e) if e.kind() != std::io::ErrorKind::DirectoryNotEmpty => {
                    failed.push(format!("{}: {e}", folder.display()));
                }
                _ => {}
            }
        }
        failed
    }
}

type Names = HashMap<String, (bool, Option<u64>)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Sent,
    Skipped,
    Cancelled,
}

struct Uploader<'a> {
    session: Arc<Mutex<RemoteSession>>,
    policy: OverwritePolicy,
    sink: &'a dyn ProgressSink,
    report: BatchReport,
    item: String,
    item_clean: bool,
    trail: Vec<String>,
    sent: Sent,
}

pub fn conflicts(id: &str, dir: &str, names: &[String]) -> Result<Vec<String>> {
    let session = mount::session(id).ok_or_else(|| anyhow!(CLOSED))?;
    let guard = session.lock();
    let existing: HashSet<String> = ops::list_entries(&guard, dir)?
        .into_iter()
        .map(|entry| entry.item.base)
        .collect();
    Ok(names
        .iter()
        .filter(|name| existing.contains(name.as_str()))
        .cloned()
        .collect())
}

pub fn clashes(id: &str, dir: &str, sources: &[PathBuf]) -> Result<Vec<Clash>> {
    let session = mount::session(id).ok_or_else(|| anyhow!(CLOSED))?;
    let guard = session.lock();
    let existing: HashMap<String, Facts> = ops::list_entries(&guard, dir)?
        .into_iter()
        .map(|entry| {
            let facts = Facts {
                size: entry.item.size.unwrap_or(0),
                modified: entry.modified.map(|s| UNIX_EPOCH + Duration::from_secs(s)),
                is_dir: entry.item.is_dir,
                preview: None,
            };
            (entry.item.base, facts)
        })
        .collect();
    Ok(sources
        .iter()
        .filter_map(|src| {
            let name = name_of(src);
            let remote = existing.get(&name)?.clone();
            Some(compare(name, remote, facts_of(src, false)?))
        })
        .collect())
}

pub fn upload(
    id: &str,
    sources: &[PathBuf],
    dir: &str,
    policy: OverwritePolicy,
    renames: &[(PathBuf, String)],
    sink: &dyn ProgressSink,
) -> UploadOutcome {
    let mut outcome = UploadOutcome::default();
    let Some(session) = mount::session(id) else {
        outcome.report.failed.push((dir.to_string(), CLOSED.into()));
        return outcome;
    };
    let summaries: Vec<_> = sources.iter().map(|s| path_size(s)).collect();
    sink.emit(json!({
        "type": "start",
        "files": summaries.iter().map(|s| s.files.max(1)).sum::<u64>(),
        "bytes": summaries.iter().map(|s| s.bytes).sum::<u64>(),
    }));
    let mut up = Uploader {
        session,
        policy,
        sink,
        report: BatchReport::default(),
        item: String::new(),
        item_clean: true,
        trail: Vec::new(),
        sent: Sent::default(),
    };
    let mut names = match up.list(dir) {
        Ok(names) => names,
        Err(err) => {
            up.report.failed.push((dir.to_string(), err));
            outcome.report = up.report;
            return outcome;
        }
    };
    for src in sources {
        sink.wait_if_paused();
        if sink.is_aborted() {
            up.report.cancelled = true;
            break;
        }
        let name = name_of(src);
        let target = renames
            .iter()
            .find(|(path, _)| path == src)
            .map_or_else(|| name.clone(), |(_, new)| new.clone());
        up.item = name.clone();
        up.item_clean = true;
        up.sent = Sent::new(src);
        sink.emit(json!({ "path": name }));
        match up.place(src, dir, &mut names, &target) {
            Ok(Step::Cancelled) => {
                up.report.cancelled = true;
                break;
            }
            Ok(Step::Sent) if up.item_clean => {
                up.report.done += 1;
                outcome.landed.push(src.clone());
                outcome.sent.push(std::mem::take(&mut up.sent));
            }
            Ok(Step::Sent | Step::Skipped) => {}
            Err(err) => up.report.failed.push((name, err)),
        }
    }
    outcome.report = up.report;
    outcome
}

pub fn remove(id: &str, paths: &[String]) -> Vec<(String, String)> {
    let Some(session) = mount::session(id) else {
        return vec![(id.to_string(), CLOSED.into())];
    };
    let mut failed = Vec::new();
    for path in paths {
        let guard = session.lock();
        let result = match guard.sftp().lstat(Path::new(path)) {
            Ok(stat) if stat.is_dir() => ops::delete_dir_recursive(&guard, path),
            Ok(_) => ops::delete_file(&guard, path),
            Err(err) => Err(err.into()),
        };
        if let Err(err) = result {
            failed.push((path.clone(), err.to_string()));
        }
    }
    failed
}

impl Uploader<'_> {
    fn list(&self, dir: &str) -> Result<Names, String> {
        let session = self.session.lock();
        let entries = ops::list_entries(&session, dir).map_err(|e| e.to_string())?;
        Ok(entries
            .into_iter()
            .map(|entry| (entry.item.base, (entry.item.is_dir, entry.modified)))
            .collect())
    }

    fn place(
        &mut self,
        src: &Path,
        dir: &str,
        names: &mut Names,
        name: &str,
    ) -> Result<Step, String> {
        if self.sink.is_aborted() {
            return Ok(Step::Cancelled);
        }
        let is_link = src
            .symlink_metadata()
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink();
        let meta = src.metadata().map_err(|e| e.to_string())?;
        let is_dir = meta.is_dir();
        if is_dir && is_link {
            return Err("links to folders are not uploaded".into());
        }
        if !is_dir && !meta.is_file() {
            return Err("not a file or folder".into());
        }

        let mut target = name.to_string();
        if let Some(&(existing_is_dir, remote_secs)) = names.get(name) {
            let merge = is_dir && existing_is_dir && self.policy != OverwritePolicy::KeepBoth;
            if !merge {
                let keep = match self.policy {
                    OverwritePolicy::Skip => true,
                    OverwritePolicy::ReplaceIfNewer => !is_newer(
                        meta.modified().ok().and_then(whole_secs),
                        remote_secs.map(|s| UNIX_EPOCH + Duration::from_secs(s)),
                    ),
                    OverwritePolicy::KeepBoth | OverwritePolicy::Overwrite => false,
                };
                if keep {
                    self.skip(name);
                    return Ok(Step::Skipped);
                }
                if self.policy == OverwritePolicy::KeepBoth {
                    target = numbered_name(name, is_dir, |n| names.contains_key(n));
                } else if existing_is_dir != is_dir {
                    self.clear(dir, name, existing_is_dir)?;
                    names.remove(name);
                }
            }
        }

        let remote = join(dir, &target);
        if is_dir {
            let fresh = !names.contains_key(&target);
            if fresh {
                self.mkdir(&remote)?;
            }
            names.insert(target.clone(), (true, None));
            let mut inside = if fresh {
                Names::new()
            } else {
                self.list(&remote)?
            };
            self.trail.push(target);
            let step = self.children(src, &remote, &mut inside);
            self.trail.pop();
            if matches!(step, Ok(Step::Sent)) {
                self.sent.folders.push(src.to_path_buf());
            }
            step
        } else {
            let step = self.stream(src, dir, &target)?;
            names.insert(target, (false, None));
            match step {
                Step::Sent => self.sent.files.push(src.to_path_buf()),
                Step::Skipped => self.skip(name),
                Step::Cancelled => {}
            }
            Ok(step)
        }
    }

    fn children(&mut self, src: &Path, remote: &str, names: &mut Names) -> Result<Step, String> {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(src)
            .map_err(|e| e.to_string())?
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .collect();
        paths.sort();
        for path in paths {
            let child = name_of(&path);
            match self.place(&path, remote, names, &child) {
                Ok(Step::Cancelled) => return Ok(Step::Cancelled),
                Ok(_) => {}
                Err(err) => {
                    self.item_clean = false;
                    let rel = self
                        .trail
                        .iter()
                        .map(String::as_str)
                        .chain([child.as_str()])
                        .collect::<Vec<_>>()
                        .join("/");
                    self.report
                        .failed
                        .push((self.item.clone(), format!("{rel}: {err}")));
                }
            }
        }
        Ok(Step::Sent)
    }

    fn skip(&mut self, name: &str) {
        self.report.skipped += 1;
        self.item_clean = false;
        self.sink.emit(json!({ "type": "skip", "path": name }));
    }

    fn stream(&self, src: &Path, dir: &str, name: &str) -> Result<Step, String> {
        let remote = join(dir, name);
        let mut local = File::open(src).map_err(|e| e.to_string())?;
        let total = local.metadata().map(|m| m.len()).unwrap_or(0);
        let session = self.session.lock();
        let sftp = session.sftp();
        let taken = |work: &str| sftp.lstat(Path::new(&join(dir, work))).is_ok();
        let part = join(
            dir,
            &crate::fs_safe::free_work_name(name, "oryn-part", taken),
        );
        let mut out = sftp.create(Path::new(&part)).map_err(|e| e.to_string())?;
        let written = self.copy_chunks(&mut local, &mut out, name, total);
        drop(out);
        let step = match written {
            Ok(Step::Sent) if self.policy.never_replaces() => place_new(sftp, &part, &remote),
            Ok(Step::Sent) => commit(sftp, &part, &remote).map(|()| Step::Sent),
            other => other,
        };
        if !matches!(step, Ok(Step::Sent)) {
            let _ = sftp.unlink(Path::new(&part));
        }
        if matches!(step, Ok(Step::Sent)) {
            self.sink.emit(json!({ "type": "done", "path": name }));
        }
        step
    }

    fn copy_chunks(
        &self,
        local: &mut File,
        out: &mut ssh2::File,
        name: &str,
        total: u64,
    ) -> Result<Step, String> {
        let mut buf = vec![0u8; CHUNK];
        let mut sent = 0u64;
        loop {
            self.sink.wait_if_paused();
            if self.sink.is_aborted() {
                return Ok(Step::Cancelled);
            }
            let n = local.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                return Ok(Step::Sent);
            }
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            sent += n as u64;
            self.sink
                .emit(json!({ "type": "file", "path": name, "bytes": sent, "total": total }));
        }
    }

    fn mkdir(&self, remote: &str) -> Result<(), String> {
        let session = self.session.lock();
        ops::mkdir(&session, remote).map_err(|e| e.to_string())
    }

    fn clear(&self, dir: &str, name: &str, is_dir: bool) -> Result<(), String> {
        let path = join(dir, name);
        let session = self.session.lock();
        if is_dir {
            ops::delete_dir_recursive(&session, &path)
        } else {
            ops::delete_file(&session, &path)
        }
        .map_err(|e| e.to_string())
    }
}

fn place_new(sftp: &ssh2::Sftp, part: &str, remote: &str) -> Result<Step, String> {
    sftp.rename(
        Path::new(part),
        Path::new(remote),
        Some(RenameFlags::empty()),
    )
    .map(|()| Step::Sent)
    .or_else(|e| {
        sftp.lstat(Path::new(remote))
            .map(|_| Step::Skipped)
            .map_err(|_| e.to_string())
    })
}

pub fn commit(sftp: &ssh2::Sftp, part: &str, remote: &str) -> Result<(), String> {
    let atomic = RenameFlags::OVERWRITE | RenameFlags::ATOMIC | RenameFlags::NATIVE;
    if sftp
        .rename(Path::new(part), Path::new(remote), Some(atomic))
        .is_ok()
    {
        return Ok(());
    }
    let backup = format!("{remote}.oryn-old");
    let had_target = sftp.stat(Path::new(remote)).is_ok();
    if had_target {
        sftp.rename(Path::new(remote), Path::new(&backup), None)
            .map_err(|e| e.to_string())?;
    }
    let placed = sftp
        .rename(Path::new(part), Path::new(remote), None)
        .map_err(|e| e.to_string());
    settle(
        had_target,
        placed,
        || {
            let _ = sftp.unlink(Path::new(&backup));
        },
        || {
            let _ = sftp.rename(Path::new(&backup), Path::new(remote), None);
        },
    )
}

fn settle(
    had_target: bool,
    placed: Result<(), String>,
    drop_backup: impl FnOnce(),
    restore_backup: impl FnOnce(),
) -> Result<(), String> {
    match (had_target, placed) {
        (true, Ok(())) => {
            drop_backup();
            Ok(())
        }
        (false, Ok(())) => Ok(()),
        (true, Err(err)) => {
            restore_backup();
            Err(err)
        }
        (false, Err(err)) => Err(err),
    }
}

fn join(dir: &str, name: &str) -> String {
    format!("{}/{}", dir.trim_end_matches('/'), name)
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn record<'a>(log: &'a RefCell<Vec<&'static str>>, what: &'static str) -> impl FnOnce() + 'a {
        move || log.borrow_mut().push(what)
    }

    fn run(
        had_target: bool,
        placed: Result<(), String>,
    ) -> (Result<(), String>, Vec<&'static str>) {
        let log = RefCell::new(Vec::new());
        let out = settle(
            had_target,
            placed,
            record(&log, "drop"),
            record(&log, "restore"),
        );
        (out, log.into_inner())
    }

    #[test]
    fn removing_what_was_sent_keeps_files_that_arrived_later() {
        let tmp = tempfile::tempdir().unwrap();
        let tree = tmp.path().join("tree");
        std::fs::create_dir_all(tree.join("inner")).unwrap();
        std::fs::create_dir_all(tree.join("done")).unwrap();
        std::fs::write(tree.join("inner/sent.txt"), "sent").unwrap();
        std::fs::write(tree.join("done/sent.txt"), "sent").unwrap();
        std::fs::write(tree.join("inner/new.txt"), "new").unwrap();
        let sent = Sent {
            item: tree.clone(),
            files: vec![tree.join("inner/sent.txt"), tree.join("done/sent.txt")],
            folders: vec![tree.join("inner"), tree.join("done"), tree.clone()],
        };
        assert_eq!(sent.remove(), Vec::<String>::new());
        assert!(!tree.join("inner/sent.txt").exists());
        assert!(!tree.join("done").exists());
        assert_eq!(
            std::fs::read_to_string(tree.join("inner/new.txt")).unwrap(),
            "new"
        );
    }

    #[test]
    fn removing_what_was_sent_reports_what_could_not_go() {
        let tmp = tempfile::tempdir().unwrap();
        let gone = tmp.path().join("gone.txt");
        let sent = Sent {
            item: gone.clone(),
            files: vec![gone.clone()],
            folders: vec![tmp.path().join("no-folder")],
        };
        let failed = sent.remove();
        assert_eq!(failed.len(), 2, "{failed:?}");
        assert!(failed[0].starts_with(&gone.display().to_string()));
        assert_eq!(Sent::new(&gone).item, gone);
    }

    #[test]
    fn a_replace_that_lands_drops_the_old_copy() {
        assert_eq!(run(true, Ok(())), (Ok(()), vec!["drop"]));
    }

    #[test]
    fn a_first_upload_that_lands_has_no_backup_to_handle() {
        assert_eq!(run(false, Ok(())), (Ok(()), vec![]));
    }

    #[test]
    fn a_failed_replace_puts_the_old_copy_back_and_reports_why() {
        assert_eq!(
            run(true, Err("rename refused".into())),
            (Err("rename refused".to_string()), vec!["restore"])
        );
    }

    #[test]
    fn a_failed_first_upload_has_nothing_to_restore() {
        assert_eq!(
            run(false, Err("rename refused".into())),
            (Err("rename refused".to_string()), vec![])
        );
    }
}
