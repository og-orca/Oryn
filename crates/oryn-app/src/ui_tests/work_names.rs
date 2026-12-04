use std::io::Write;

use super::*;

fn verify_copies(cx: &mut TestAppContext, window: AnyWindowHandle) {
    VisualTestContext::from_window(window, cx).simulate_resize(size(px(1440.0), px(1800.0)));
    send(cx, window, crate::actions::OpenSettings);
    click(cx, window, "section-copy-move");
    click(cx, window, "settings-verify");
    click(cx, window, "btn-settings-done");
}

#[gpui_kit::test]
fn a_copy_of_a_file_with_a_name_of_two_hundred_fifty_bytes_lands_whole(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let name = format!("{}.txt", "\u{1F600}".repeat(61));
    assert_eq!(name.len(), 248);
    std::fs::write(a.join(&name), "wide").unwrap();
    let (window, ws) = open(cx, &a, &b);
    verify_copies(cx, window);

    cursor_to(cx, &ws, &name);
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    cx.run_until_parked();

    assert_eq!(std::fs::read_to_string(b.join(&name)).unwrap(), "wide");
    assert_eq!(std::fs::read_dir(&b).unwrap().count(), 1);
}

#[gpui_kit::test]
fn extract_writes_an_item_named_like_a_work_file_and_an_item_with_a_long_name(
    cx: &mut TestAppContext,
) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let long = "n".repeat(250);
    let names = ["a", ".a.oryn-part", long.as_str()];
    let mut writer = zip::ZipWriter::new(std::fs::File::create(a.join("pack.zip")).unwrap());
    for name in names {
        writer
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(name.as_bytes()).unwrap();
    }
    writer.finish().unwrap();
    let (window, ws) = open(cx, &a, &b);

    cursor_to(cx, &ws, "pack.zip");
    send(cx, window, crate::actions::ExtractHere);

    let out = a.join("pack");
    for name in names {
        assert_eq!(std::fs::read_to_string(out.join(name)).unwrap(), name);
    }
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 3);
}

#[gpui_kit::test]
fn replace_text_keeps_a_file_named_like_its_work_file(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::write(a.join(".notes.txt.oryn-replace"), "mine").unwrap();
    let (window, ws) = open(cx, &a, &b);

    super::hidden_flag::replace_all(cx, window, &ws, "hello", "bye");

    assert_eq!(std::fs::read_to_string(a.join("notes.txt")).unwrap(), "bye");
    assert_eq!(
        std::fs::read_to_string(a.join(".notes.txt.oryn-replace")).unwrap(),
        "mine"
    );
}
