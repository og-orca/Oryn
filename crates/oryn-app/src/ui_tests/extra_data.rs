#![cfg(unix)]

use std::os::unix::fs::MetadataExt;

use super::hidden_flag::replace_all;
use super::*;

#[cfg(target_os = "macos")]
const TAGS: &str = "com.apple.metadata:_kMDItemUserTags";
#[cfg(not(target_os = "macos"))]
const TAGS: &str = "user.xdg.tags";

#[gpui_kit::test]
fn replace_text_keeps_the_tags_and_the_hard_link_of_a_file(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let notes = a.join("notes.txt");
    xattr::set(&notes, TAGS, b"red").unwrap();
    std::fs::hard_link(&notes, b.join("twin.txt")).unwrap();
    let (window, ws) = open(cx, &a, &b);

    replace_all(cx, window, &ws, "hello", "bye");

    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "bye");
    assert_eq!(std::fs::read_to_string(b.join("twin.txt")).unwrap(), "bye");
    let (one, two) = (
        std::fs::metadata(&notes).unwrap(),
        std::fs::metadata(b.join("twin.txt")).unwrap(),
    );
    assert_eq!((one.ino(), one.nlink()), (two.ino(), 2));
    assert_eq!(
        xattr::get(&notes, TAGS).unwrap().as_deref(),
        Some(&b"red"[..])
    );
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
fn a_move_to_another_disk_keeps_the_tags_and_the_resource_fork(cx: &mut TestAppContext) {
    let _serial = serial();
    let (tmp, a, _b) = dirs();
    let disk = super::space_check::SecondDisk::new(tmp.path());
    let b = disk.path().to_path_buf();
    let notes = a.join("notes.txt");
    xattr::set(&notes, TAGS, b"red").unwrap();
    xattr::set(&notes, "com.apple.ResourceFork", b"fork bytes").unwrap();
    let (window, ws) = open(cx, &a, &b);

    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::MoveToOther);
    dispatch_now(cx, window, crate::actions::ConfirmPrompt);
    cx.run_until_parked();

    let moved = b.join("notes.txt");
    assert!(!notes.exists());
    assert_eq!(std::fs::read_to_string(&moved).unwrap(), "hello");
    assert_eq!(
        xattr::get(&moved, TAGS).unwrap().as_deref(),
        Some(&b"red"[..])
    );
    assert_eq!(
        xattr::get(&moved, "com.apple.ResourceFork")
            .unwrap()
            .as_deref(),
        Some(&b"fork bytes"[..])
    );
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
fn replace_text_on_a_full_disk_leaves_the_file_as_it_was(cx: &mut TestAppContext) {
    let _serial = serial();
    let (tmp, _a, b) = dirs();
    let disk = super::space_check::SecondDisk::new(tmp.path());
    let a = disk.path().to_path_buf();
    let before = "x".repeat(200_000);
    std::fs::write(a.join("notes.txt"), &before).unwrap();
    use std::io::Write;
    let free = oryn_core::disk_space::disk_space(&a).unwrap().free;
    std::fs::File::create(a.join("ballast.bin"))
        .unwrap()
        .write_all(&vec![0; (free - 32 * 1024) as usize])
        .unwrap();
    let (window, ws) = open(cx, &a, &b);

    replace_all(cx, window, &ws, "x", "yy");

    assert_eq!(
        std::fs::read_to_string(a.join("notes.txt")).unwrap(),
        before
    );
}
