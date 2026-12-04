#![cfg(not(windows))]

use super::*;
use oryn_core::disk_space::disk_space;
#[cfg(target_os = "macos")]
use std::process::Command;

const GIB: u64 = 1024 * 1024 * 1024;

#[cfg(target_os = "macos")]
fn ends_well(command: &mut Command, limit: Duration) -> bool {
    let mut child = command.spawn().unwrap();
    let start = std::time::Instant::now();
    let ended = loop {
        let late = start.elapsed() >= limit;
        let ended = child.try_wait().unwrap();
        if ended.is_some() || late {
            break ended;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = child.kill();
    let _ = child.wait();
    ended.is_some_and(|status| status.success())
}

#[cfg(target_os = "macos")]
fn hdiutil(args: &[&str], paths: &[&Path]) {
    let done = (0..5).any(|_| {
        let mut command = Command::new("hdiutil");
        command.args(args).args(paths);
        let ok = ends_well(&mut command, Duration::from_secs(60));
        if !ok {
            std::thread::sleep(Duration::from_secs(2));
        }
        ok
    });
    assert!(done, "hdiutil {args:?} failed 5 times");
}

#[cfg(target_os = "macos")]
#[test]
fn a_program_that_never_ends_is_stopped() {
    let start = std::time::Instant::now();
    let limit = Duration::from_millis(200);
    assert!(!ends_well(Command::new("sleep").arg("60"), limit));
    assert!(start.elapsed() < Duration::from_secs(10));
    assert!(ends_well(
        &mut Command::new("true"),
        Duration::from_secs(10)
    ));
    assert!(!ends_well(
        &mut Command::new("false"),
        Duration::from_secs(10)
    ));
}

#[cfg(target_os = "macos")]
pub(super) struct SecondDisk {
    mount: PathBuf,
}

#[cfg(target_os = "macos")]
impl SecondDisk {
    pub(super) fn new(root: &Path) -> Self {
        let image = root.join("second.dmg");
        let mount = root.join("second");
        std::fs::create_dir(&mount).unwrap();
        hdiutil(
            &[
                "create",
                "-size",
                "8m",
                "-fs",
                "HFS+",
                "-volname",
                "oryn-space",
                "-ov",
            ],
            &[&image],
        );
        hdiutil(
            &[
                "attach",
                "-nobrowse",
                "-noverify",
                "-noautoopen",
                "-mountpoint",
            ],
            &[&mount, &image],
        );
        Self { mount }
    }

    pub(super) fn path(&self) -> &Path {
        &self.mount
    }
}

#[cfg(target_os = "macos")]
impl Drop for SecondDisk {
    fn drop(&mut self) {
        let _ = Command::new("hdiutil")
            .args(["detach", "-force"])
            .arg(&self.mount)
            .output();
    }
}

#[cfg(target_os = "linux")]
pub(super) struct SecondDisk {
    dir: tempfile::TempDir,
}

#[cfg(target_os = "linux")]
impl SecondDisk {
    pub(super) fn new(root: &Path) -> Self {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir_in("/dev/shm").expect("a second disk at /dev/shm");
        let device = |p: &Path| std::fs::metadata(p).unwrap().dev();
        assert_ne!(
            device(dir.path()),
            device(root),
            "/dev/shm is the temp disk"
        );
        Self { dir }
    }

    pub(super) fn path(&self) -> &Path {
        self.dir.path()
    }
}

fn sparse(path: &Path, len: u64) {
    std::fs::File::create(path).unwrap().set_len(len).unwrap();
}

fn larger_than_the_disk(disk: &Path) -> u64 {
    disk_space(disk).expect("disk space").free + GIB
}

#[gpui_kit::test]
fn a_copy_to_a_disk_that_is_too_small_writes_nothing_and_says_how_much_is_needed(
    cx: &mut TestAppContext,
) {
    let _serial = serial();
    let (tmp, a, _b) = dirs();
    let disk = SecondDisk::new(tmp.path());
    let b = disk.path().to_path_buf();
    sparse(&a.join("big.bin"), larger_than_the_disk(&b));
    let (window, ws) = open(cx, &a, &b);
    start_copy(cx, window, &ws, "big.bin");
    cx.run_until_parked();

    let lines = failed_lines(cx, &ws).expect("the failed list is shown");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains(" needs "), "{lines:?}");
    assert!(lines[0].ends_with(" free on the target disk"), "{lines:?}");
    assert!(!b.join("big.bin").exists());
}

#[gpui_kit::test]
fn retry_runs_the_copy_without_the_check_once_the_file_is_small_enough(cx: &mut TestAppContext) {
    let _serial = serial();
    let (tmp, a, _b) = dirs();
    let disk = SecondDisk::new(tmp.path());
    let b = disk.path().to_path_buf();
    sparse(&a.join("big.bin"), larger_than_the_disk(&b));
    let (window, ws) = open(cx, &a, &b);
    start_copy(cx, window, &ws, "big.bin");
    cx.run_until_parked();
    assert!(failed_lines(cx, &ws).is_some());

    std::fs::File::options()
        .write(true)
        .open(a.join("big.bin"))
        .unwrap()
        .set_len(5)
        .unwrap();
    click(cx, window, "job-retry");
    cx.run_until_parked();

    assert_eq!(failed_lines(cx, &ws), None);
    assert_eq!(std::fs::metadata(b.join("big.bin")).unwrap().len(), 5);
}

#[gpui_kit::test]
fn a_move_on_the_same_disk_is_never_refused(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    sparse(&a.join("big.bin"), larger_than_the_disk(&b));
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "big.bin");
    send(cx, window, crate::actions::MoveToOther);
    dispatch_now(cx, window, crate::actions::ConfirmPrompt);
    cx.run_until_parked();

    assert_eq!(failed_lines(cx, &ws), None);
    assert!(b.join("big.bin").exists());
    assert!(!a.join("big.bin").exists());
}

#[gpui_kit::test]
fn an_item_already_at_the_target_that_is_skipped_does_not_count(cx: &mut TestAppContext) {
    let _serial = serial();
    let (tmp, a, _b) = dirs();
    let disk = SecondDisk::new(tmp.path());
    let b = disk.path().to_path_buf();
    sparse(&a.join("big.bin"), larger_than_the_disk(&b));
    std::fs::write(b.join("big.bin"), "old").unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "big.bin");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(cx.update(|cx| ws.read(cx).dialog_kind()), Some("transfer"));
    click(cx, window, "dialog-Keep existing");
    cx.run_until_parked();

    assert_eq!(failed_lines(cx, &ws), None);
    assert_eq!(std::fs::read_to_string(b.join("big.bin")).unwrap(), "old");
}
