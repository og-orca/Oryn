use std::path::Path;

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    Action, AnyWindowHandle, AppContext, Bounds, Entity, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Point, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, px, size,
};

use crate::pane::ViewMode;
use crate::tools::ToolKind;
use crate::tools::file_history::{FileHistoryTool, Tab};
use crate::workspace::Workspace;
use oryn_core::ui::arrange::{SortField, SortOrder};

static SERIAL: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

pub(crate) fn serial() -> parking_lot::MutexGuard<'static, ()> {
    let guard = SERIAL.lock();
    let data = data_dir();
    for name in [
        "settings.json",
        "settings.json.bad",
        "favorites.json",
        "favorites.json.bad",
        "tags.json",
        "tags.json.bad",
        "bookmarks.json",
        "saved_searches.json",
        "tag_defs.json",
        "folder_views.json",
        "recent.json",
        "shelf.json",
        "frecency.json",
        "closed_tabs.json",
        "pinned_tabs.json",
        "keymap.json",
        "keymap.json.bad",
    ] {
        let _ = std::fs::remove_file(data.join(name));
    }
    crate::opener::LAUNCHED.lock().clear();
    file_clipboard::reset();
    unsafe {
        std::env::set_var("ORYN_DATA_DIR", data);
    }
    guard
}

pub(crate) fn data_dir() -> &'static Path {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    DIR.get_or_init(|| tempfile::tempdir().unwrap()).path()
}

pub(crate) fn show_every_section_and_button() {
    std::fs::write(
        data_dir().join("settings.json"),
        r#"{"sidebarSections": ["bookmarks", "searches", "remote", "tags"], "toolbarButtons": ["sync", "flat", "remote", "shelf"]}"#,
    )
    .unwrap();
}

pub(crate) fn open(
    cx: &mut TestAppContext,
    left: &Path,
    right: &Path,
) -> (AnyWindowHandle, Entity<Workspace>) {
    open_with_watch(cx, left, right, false)
}

pub(crate) fn open_with_watch(
    cx: &mut TestAppContext,
    left: &Path,
    right: &Path,
    watch: bool,
) -> (AnyWindowHandle, Entity<Workspace>) {
    let data = data_dir();
    unsafe {
        std::env::set_var("ORYN_NO_UPDATE_CHECK", "1");
        if watch {
            std::env::remove_var("ORYN_NO_WATCH");
        } else {
            std::env::set_var("ORYN_NO_WATCH", "1");
        }
        std::env::set_var("ORYN_DATA_DIR", data);
    }
    cx.update(|cx| crate::install_globals(cx, 0));
    let (left, right) = (left.to_path_buf(), right.to_path_buf());
    let handle = cx.update(|cx| {
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1440.0), px(900.0)),
        };
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| Workspace::new(left, right, window, cx)),
        )
        .expect("open window")
    });
    cx.run_until_parked();
    cx.update(|cx| handle.1.update(cx, |w, _| w.drag_out = None));
    (handle.0, handle.1)
}

pub(crate) fn dirs() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    std::fs::write(a.join("notes.txt"), "hello").unwrap();
    (tmp, a, b)
}

pub(crate) fn send(cx: &mut TestAppContext, window: AnyWindowHandle, action: impl Action) {
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(action), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

pub(crate) fn overlays(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Vec<&'static str> {
    cx.update(|cx| ws.read(cx).open_overlays())
}

#[gpui_kit::test]
pub(crate) fn overlays_open_from_their_shortcuts(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    assert!(overlays(cx, &ws).is_empty());
    send(cx, window, crate::actions::OpenSettings);
    assert_eq!(overlays(cx, &ws), ["settings"]);
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::OpenPalette);
    assert_eq!(overlays(cx, &ws), ["palette"]);
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ShowSearch);
    assert_eq!(overlays(cx, &ws), ["tool"]);
}

#[gpui_kit::test]
pub(crate) fn quick_view_opens_on_a_file(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::MoveDown);
    send(cx, window, crate::actions::QuickLook);
    assert_eq!(overlays(cx, &ws), ["quick"]);
}

#[gpui_kit::test]
pub(crate) fn context_menu_opens_from_the_keyboard(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::OpenContextMenu);
    assert_eq!(overlays(cx, &ws), ["menu"]);
}

#[gpui_kit::test]
pub(crate) fn compress_and_extract_from_the_workspace(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, _ws) = open(cx, &a, &b);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.dispatch_action(Box::new(crate::actions::MoveDown), cx);
        window.dispatch_action(Box::new(crate::actions::CompressZip), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(a.join("notes.zip").is_file());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.dispatch_action(Box::new(crate::actions::MoveDown), cx);
        window.dispatch_action(Box::new(crate::actions::ExtractHere), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(a.join("notes").join("notes.txt")).unwrap(),
        "hello"
    );
}

pub(crate) fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
}

pub(crate) fn bounds_of(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    sel: &'static str,
) -> Bounds<gpui_kit::Pixels> {
    frame(cx, window);
    let mut v = VisualTestContext::from_window(window, cx);
    v.debug_bounds(sel)
        .unwrap_or_else(|| panic!("nothing on screen called {sel}"))
}

pub(crate) fn click(cx: &mut TestAppContext, window: AnyWindowHandle, sel: &'static str) {
    let at = bounds_of(cx, window, sel).center();
    let mut v = VisualTestContext::from_window(window, cx);
    v.simulate_click(at, Modifiers::none());
    v.run_until_parked();
}

pub(crate) fn double_click(cx: &mut TestAppContext, window: AnyWindowHandle, sel: &'static str) {
    let position = bounds_of(cx, window, sel).center();
    let mut v = VisualTestContext::from_window(window, cx);
    for click_count in 1..=2 {
        v.simulate_event(MouseDownEvent {
            position,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
        v.simulate_event(MouseUpEvent {
            position,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count,
        });
    }
    v.run_until_parked();
}

pub(crate) fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

pub(crate) fn pane_path(cx: &mut TestAppContext, ws: &Entity<Workspace>, side: usize) -> PathBuf {
    cx.update(|cx| ws.read(cx).pane_at(side).read(cx).path.clone())
}

pub(crate) fn cursor_to(cx: &mut TestAppContext, ws: &Entity<Workspace>, name: &str) {
    cursor_in(cx, ws, 0, name);
}

pub(crate) fn cursor_in(cx: &mut TestAppContext, ws: &Entity<Workspace>, side: usize, name: &str) {
    cx.update(|cx| {
        let pane = ws.read(cx).pane_at(side);
        pane.update(cx, |p, _| {
            p.cursor = Some(p.rows.iter().position(|r| r.name.as_ref() == name).unwrap());
        });
    });
}

pub(crate) fn favorites(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Vec<PathBuf> {
    cx.update(|cx| ws.read(cx).favorite_paths())
}

pub(crate) fn saved_favorites() -> oryn_core::favorites::Favorites {
    let text = std::fs::read_to_string(data_dir().join("favorites.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[gpui_kit::test]
pub(crate) fn favourites_are_added_from_the_plus_and_the_menu_then_removed(
    cx: &mut TestAppContext,
) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir(a.join("projects")).unwrap();
    let (window, ws) = open(cx, &a, &b);
    assert!(!favorites(cx, &ws).contains(&a));

    click(cx, window, "favorites-add");
    assert!(favorites(cx, &ws).contains(&a));
    assert!(saved_favorites().contains(&a));

    cursor_to(cx, &ws, "projects");
    send(cx, window, crate::actions::OpenContextMenu);
    assert!(cx.update(|cx| ws.read(cx).menu_has("Add to Favourites")));
    click(cx, window, "menu-Add to Favourites");
    let projects = a.join("projects");
    assert!(favorites(cx, &ws).contains(&projects));

    let ix = favorites(cx, &ws)
        .iter()
        .position(|p| p == &projects)
        .unwrap();
    click(cx, window, leak(format!("fav-{ix}")));
    assert_eq!(pane_path(cx, &ws, 0), projects);

    click(cx, window, leak(format!("fav-remove-{ix}")));
    assert!(!favorites(cx, &ws).contains(&projects));
    let ix = favorites(cx, &ws).iter().position(|p| p == &a).unwrap();
    click(cx, window, leak(format!("fav-remove-{ix}")));
    assert!(!favorites(cx, &ws).contains(&a));
    assert!(!saved_favorites().contains(&a));
}

#[gpui_kit::test]
pub(crate) fn files_open_with_enter_and_double_click(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::write(a.join("other.md"), "# hi").unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::OpenEntry);
    assert!(crate::opener::OPENED.lock().contains(&a.join("notes.txt")));
    double_click(cx, window, "row-other.md");
    assert!(crate::opener::OPENED.lock().contains(&a.join("other.md")));
    assert_eq!(pane_path(cx, &ws, 0), a);
}

pub(crate) fn make_zip(path: &Path) {
    use std::io::Write;
    let file = std::fs::File::create(path).unwrap();
    let mut w = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default();
    w.start_file("docs/guide.txt", opts).unwrap();
    w.write_all(b"inside").unwrap();
    w.start_file("top.txt", opts).unwrap();
    w.write_all(b"top").unwrap();
    w.finish().unwrap();
}

#[gpui_kit::test]
pub(crate) fn zip_archives_open_like_folders(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let zip = a.join("bundle.zip");
    make_zip(&zip);
    let (window, ws) = open(cx, &a, &b);
    double_click(cx, window, "row-bundle.zip");
    assert_eq!(pane_path(cx, &ws, 0), zip);
    let names: Vec<String> = cx.update(|cx| {
        ws.read(cx)
            .pane_at(0)
            .read(cx)
            .rows
            .iter()
            .map(|r| r.name.to_string())
            .collect()
    });
    assert!(names.contains(&"docs".to_string()));
    assert!(names.contains(&"top.txt".to_string()));

    cursor_to(cx, &ws, "top.txt");
    send(cx, window, crate::actions::OpenEntry);
    cx.run_until_parked();
    let opened = crate::opener::OPENED.lock().clone();
    let copy = opened
        .iter()
        .rev()
        .find(|p| p.file_name().is_some_and(|n| n == "top.txt"))
        .expect("the file inside the zip was opened");
    assert_eq!(std::fs::read_to_string(copy).unwrap(), "top");

    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(b.join("top.txt")).unwrap(), "top");

    send(cx, window, crate::actions::DeleteItems);
    assert!(zip.is_file());
    assert!(!overlays(cx, &ws).contains(&"dialog"));

    double_click(cx, window, "row-docs");
    assert_eq!(pane_path(cx, &ws, 0), zip.join("docs"));
    send(cx, window, crate::actions::GoParent);
    send(cx, window, crate::actions::GoParent);
    assert_eq!(pane_path(cx, &ws, 0), a);

    send(cx, window, crate::actions::GoToPath);
    let docs = zip.join("docs");
    cx.update_window(window, |_, w, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_dialog_value(docs.to_str().unwrap(), w, cx)
        })
    })
    .unwrap();
    click(cx, window, "dialog-Go");
    assert_eq!(pane_path(cx, &ws, 0), docs);

    send(cx, window, crate::actions::GoParent);
    cursor_to(cx, &ws, "docs");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(b.join("docs").join("guide.txt")).unwrap(),
        "inside"
    );
}

#[gpui_kit::test]
pub(crate) fn archive_rows_show_their_dates(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let zip = a.join("bundle.zip");
    make_zip(&zip);
    let (window, ws) = open(cx, &a, &b);
    double_click(cx, window, "row-bundle.zip");
    let dates: Vec<(String, String)> = cx.update(|cx| {
        ws.read(cx)
            .pane_at(0)
            .read(cx)
            .rows
            .iter()
            .filter(|r| r.name.as_ref() == "top.txt")
            .map(|r| {
                (
                    r.name.to_string(),
                    oryn_core::format::list_date_text(&r.mtime),
                )
            })
            .collect()
    });
    assert_eq!(dates.len(), 1);
    assert_ne!(dates[0].1, "\u{2014}");
}

#[gpui_kit::test]
pub(crate) fn sidebar_and_toolbar_controls_respond(cx: &mut TestAppContext) {
    let _serial = serial();
    show_every_section_and_button();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir(a.join("deep")).unwrap();
    let (window, ws) = open(cx, &a, &b);

    let before = cx.update(|cx| ws.read(cx).collapsed());
    click(cx, window, "section-tags");
    let after = cx.update(|cx| ws.read(cx).collapsed());
    assert_ne!(
        before.contains(&"tags".to_string()),
        after.contains(&"tags".to_string())
    );
    click(cx, window, "section-tags");

    click(cx, window, "tool-more");
    assert_eq!(overlays(cx, &ws), ["menu"]);
    click(cx, window, "menu-Grid View");
    assert!(overlays(cx, &ws).is_empty());
    assert_eq!(cx.update(|cx| ws.read(cx).view_mode(cx)), ViewMode::Grid);
    send(cx, window, crate::actions::ViewList);

    click(cx, window, "path-edit");
    assert_eq!(cx.update(|cx| ws.read(cx).dialog_kind()), Some("goto"));
    let deep = a.join("deep");
    cx.update_window(window, |_, w, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_dialog_value(deep.to_str().unwrap(), w, cx)
        })
    })
    .unwrap();
    click(cx, window, "dialog-Go");
    assert_eq!(pane_path(cx, &ws, 0), deep);

    click(cx, window, "remote-add");
    assert_eq!(
        cx.update(|cx| ws.read(cx).tool_kind()),
        Some(ToolKind::Sftp)
    );
    send(cx, window, crate::actions::CancelPrompt);
}

#[gpui_kit::test]
pub(crate) fn the_filter_clears_from_its_button(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::write(a.join("zeta.txt"), "z").unwrap();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::FocusSearch);
    let mut v = VisualTestContext::from_window(window, cx);
    v.simulate_input("zeta");
    v.run_until_parked();
    let count =
        |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).pane_at(0).read(cx).rows.len());
    assert_eq!(count(cx), 1);
    click(cx, window, "filter-clear");
    assert_eq!(count(cx), 2);
}

#[gpui_kit::test]
pub(crate) fn search_shows_an_error_for_a_bad_size_or_date(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ShowSearch);
    let search = cx.update(|cx| ws.read(cx).search_tool()).unwrap();
    let size = cx.update(|cx| search.read(cx).size_field());
    let modified = cx.update(|cx| search.read(cx).modified_field());
    let status =
        |cx: &mut TestAppContext| cx.update(|cx| search.read(cx).status_text().map(str::to_owned));

    cx.update_window(window, |_, w, cx| {
        size.update(cx, |s, cx| s.set_value(">10 XB".to_string(), w, cx))
    })
    .unwrap();
    click(cx, window, "search-go");
    assert_eq!(
        status(cx).as_deref(),
        Some("Size: Unknown size unit. Use B, kB, MB or GB.")
    );

    cx.update_window(window, |_, w, cx| {
        size.update(cx, |s, cx| s.set_value(String::new(), w, cx));
        modified.update(cx, |s, cx| s.set_value("7x".to_string(), w, cx))
    })
    .unwrap();
    click(cx, window, "search-go");
    assert!(status(cx).unwrap().starts_with("Modified: Use >2026-11-01"));
}

#[gpui_kit::test]
pub(crate) fn git_status_and_tags_show_in_the_list(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(&a)
            .output()
            .unwrap()
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "init"]);
    std::fs::write(a.join("notes.txt"), "changed").unwrap();
    std::fs::write(a.join("fresh.txt"), "new").unwrap();
    let mut tags = oryn_core::tools::tags::Tags::load();
    tags.toggle(&[a.join("fresh.txt")], "Blue");
    tags.save();
    let (window, ws) = open(cx, &a, &b);
    frame(cx, window);
    let (marks, tagged) = cx.update(|cx| {
        let pane = ws.read(cx).pane_at(0);
        let pane = pane.read(cx);
        (pane.git.clone(), pane.tags.clone())
    });
    assert_eq!(marks.get("notes.txt"), Some(&'M'));
    assert_eq!(marks.get("fresh.txt"), Some(&'?'));
    assert_eq!(tagged.get("fresh.txt"), Some(&vec!["Blue".to_string()]));
}

pub(crate) fn tags_tool_on(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    ws: &Entity<Workspace>,
    file: &str,
) {
    cursor_to(cx, ws, file);
    send(cx, window, crate::actions::ShowTags);
}

pub(crate) fn type_tag_name(cx: &mut TestAppContext, window: AnyWindowHandle, name: &str) {
    click(cx, window, "tag-name");
    VisualTestContext::from_window(window, cx).simulate_input(name);
    cx.run_until_parked();
}

#[gpui_kit::test]
pub(crate) fn custom_tags_are_added_renamed_recoloured_and_deleted(cx: &mut TestAppContext) {
    let _serial = serial();
    show_every_section_and_button();
    let (_tmp, a, b) = dirs();
    let file = a.join("notes.txt");
    let mut tags = oryn_core::tools::tags::Tags::load();
    tags.toggle(std::slice::from_ref(&file), "Red");
    tags.toggle(std::slice::from_ref(&file), "Blue");
    tags.save();
    let (window, ws) = open(cx, &a, &b);
    tags_tool_on(cx, window, &ws, "notes.txt");

    type_tag_name(cx, window, "Work");
    click(cx, window, "tag-add-color-8");
    click(cx, window, "tag-add");
    let defs = oryn_core::tools::tag_defs::TagDefs::load();
    assert_eq!(defs.list.last().unwrap().name, "Work");
    assert_eq!(defs.color("Work"), Some(0x64d2ff));
    bounds_of(cx, window, "tag-Work");

    click(cx, window, "tag-rename-0");
    click(cx, window, "tag-rename-save-0");
    assert_eq!(
        oryn_core::tools::tag_defs::TagDefs::load().list[0].name,
        "Red"
    );

    click(cx, window, "tag-rename-0");
    VisualTestContext::from_window(window, cx).simulate_keystrokes("backspace backspace backspace");
    VisualTestContext::from_window(window, cx).simulate_input("Urgent");
    cx.run_until_parked();
    click(cx, window, "tag-rename-save-0");
    let renamed = oryn_core::tools::tag_defs::TagDefs::load();
    assert_eq!(renamed.list[0].name, "Urgent");
    assert_eq!(renamed.list[0].color, 0xff453a);
    assert_eq!(
        oryn_core::tools::tags::Tags::load().of(&file),
        ["Urgent", "Blue"]
    );

    click(cx, window, "tag-dot-0");
    click(cx, window, "tag-color-0-11");
    assert_eq!(
        oryn_core::tools::tag_defs::TagDefs::load().color("Urgent"),
        Some(0x63e6be)
    );

    click(cx, window, "tag-delete-4");
    bounds_of(cx, window, "tag-delete-yes");
    click(cx, window, "tag-delete-yes");
    assert!(
        oryn_core::tools::tag_defs::TagDefs::load()
            .color("Blue")
            .is_none()
    );
    assert_eq!(oryn_core::tools::tags::Tags::load().of(&file), ["Urgent"]);
}

#[gpui_kit::test]
pub(crate) fn a_duplicate_tag_name_shows_an_error_and_is_not_added(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    tags_tool_on(cx, window, &ws, "notes.txt");

    type_tag_name(cx, window, "red");
    click(cx, window, "tag-add");
    bounds_of(cx, window, "tag-error");
    assert_eq!(oryn_core::tools::tag_defs::TagDefs::load().list.len(), 7);
}

#[gpui_kit::test]
pub(crate) fn properties_cut_paste_swap_and_hidden_files(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::write(a.join(".secret"), "s").unwrap();
    let (window, ws) = open(cx, &a, &b);

    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::ShowProperties);
    assert_eq!(cx.update(|cx| ws.read(cx).dialog_kind()), Some("info"));
    let rows = cx.update(|cx| ws.read(cx).dialog_rows());
    assert!(
        rows.iter()
            .any(|(k, v)| k == "Size" && v.contains("5 bytes"))
    );
    click(cx, window, "dialog-Close");
    assert!(overlays(cx, &ws).is_empty());

    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::CutItems);
    send(cx, window, crate::actions::SwitchPane);
    send(cx, window, crate::actions::PasteItems);
    cx.run_until_parked();
    assert!(b.join("notes.txt").is_file());
    assert!(!a.join("notes.txt").exists());

    send(cx, window, crate::actions::SwapPanes);
    assert_eq!(pane_path(cx, &ws, 0), b);
    assert_eq!(pane_path(cx, &ws, 1), a);

    let has_secret = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            ws.read(cx)
                .pane_at(1)
                .read(cx)
                .rows
                .iter()
                .any(|r| r.name.as_ref() == ".secret")
        })
    };
    let shown = has_secret(cx);
    send(cx, window, crate::actions::ToggleHidden);
    assert_ne!(has_secret(cx), shown);
    send(cx, window, crate::actions::ToggleHidden);
    assert_eq!(has_secret(cx), shown);
}

pub(crate) fn quick_media(
    cx: &mut TestAppContext,
    file: &str,
) -> (
    tempfile::TempDir,
    AnyWindowHandle,
    Entity<crate::quick_view::QuickView>,
    std::rc::Rc<crate::media::tests::Log>,
) {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::write(a.join(file), b"media").unwrap();
    let (window, ws) = open(cx, &a, tmp.path());
    let log = std::rc::Rc::new(crate::media::tests::Log::default());
    cx.update(|cx| cx.set_global(crate::media::tests::services(&log)));
    cursor_to(cx, &ws, file);
    send(cx, window, crate::actions::QuickLook);
    let view = cx
        .update(|cx| ws.read(cx).quick_view())
        .expect("quick view");
    (tmp, window, view, log)
}

#[gpui_kit::test]
pub(crate) fn audio_plays_pauses_and_seeks_in_quick_view(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, window, view, log) = quick_media(cx, "song.mp3");
    let panel = cx
        .update(|cx| view.read(cx).audio().cloned())
        .expect("audio panel");
    click(cx, window, "media-play");
    assert_eq!(log.take(), ["open", "play"]);
    assert!(cx.update(|cx| panel.read(cx).is_playing()));
    let bar = bounds_of(cx, window, "media-seek");
    let at = gpui_kit::point(
        bar.origin.x + bar.size.width * 0.75,
        bar.origin.y + bar.size.height / 2.0,
    );
    let mut v = VisualTestContext::from_window(window, cx);
    v.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    v.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    v.run_until_parked();
    assert_eq!(log.take(), ["seek 75"]);
    send(cx, window, crate::actions::SeekForward);
    send(cx, window, crate::actions::SeekForward);
    assert_eq!(log.take(), ["seek 80", "seek 85"]);
    send(cx, window, crate::actions::TogglePlayback);
    assert_eq!(log.take(), ["pause"]);
    assert!(!cx.update(|cx| panel.read(cx).is_playing()));
    assert_eq!(
        cx.update(|cx| panel.read(cx).position()),
        Duration::from_secs(85)
    );
}

#[gpui_kit::test]
pub(crate) fn audio_that_cannot_play_explains_why(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, window, view, log) = quick_media(cx, "broken.flac");
    let panel = cx
        .update(|cx| view.read(cx).audio().cloned())
        .expect("audio panel");
    click(cx, window, "media-play");
    assert!(log.take().is_empty());
    assert_eq!(
        cx.update(|cx| panel.read(cx).error().map(str::to_string)),
        Some("this audio format can't be played".into())
    );
}

#[gpui_kit::test]
pub(crate) fn video_shows_a_frame_and_plays_in_the_system_player(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, window, view, log) = quick_media(cx, "clip.mp4");
    let panel = cx
        .update(|cx| view.read(cx).video().cloned())
        .expect("video panel");
    let (frame, width) = cx.update(|cx| {
        let p = panel.read(cx);
        (
            p.frame().cloned(),
            p.info().and_then(|i| i.video.as_ref()).map(|v| v.width),
        )
    });
    assert_eq!(frame.unwrap().file_name().unwrap(), "clip.png");
    assert_eq!(width, Some(1280));
    click(cx, window, "media-play");
    send(cx, window, crate::actions::TogglePlayback);
    assert_eq!(log.take(), ["launch clip.mp4", "launch clip.mp4"]);
}

pub(crate) fn quick_doc(
    cx: &mut TestAppContext,
    file: &str,
    body: &[u8],
) -> (
    tempfile::TempDir,
    AnyWindowHandle,
    Entity<crate::quick_view::QuickView>,
) {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::write(a.join(file), body).unwrap();
    let (window, ws) = open(cx, &a, tmp.path());
    cx.update(|cx| cx.set_global(crate::document::tests::services()));
    cursor_to(cx, &ws, file);
    send(cx, window, crate::actions::QuickLook);
    let view = cx
        .update(|cx| ws.read(cx).quick_view())
        .expect("quick view");
    (tmp, window, view)
}

pub(crate) fn pdf_panel(
    cx: &mut TestAppContext,
    view: &Entity<crate::quick_view::QuickView>,
) -> Entity<crate::document::PdfPanel> {
    cx.run_until_parked();
    cx.update(|cx| view.read(cx).pdf().cloned())
        .expect("pdf panel")
}

pub(crate) fn show_pages(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    panel: &Entity<crate::document::PdfPanel>,
    range: std::ops::Range<usize>,
) {
    cx.update_window(window, |_, window, cx| {
        panel.update(cx, |p, cx| p.show(range, window, cx))
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
pub(crate) fn pdf_pages_are_drawn_as_they_come_into_view(cx: &mut TestAppContext) {
    use crate::document::pdf_panel::Slot;
    let _serial = serial();
    let (_tmp, window, view) = quick_doc(cx, "paper.pdf", b"%PDF");
    let panel = pdf_panel(cx, &view);
    assert_eq!(cx.update(|cx| panel.read(cx).page_count()), Some(40));
    show_pages(cx, window, &panel, 0..3);
    cx.update(|cx| {
        let p = panel.read(cx);
        assert!(p.error().is_none());
        assert!(matches!(p.slot(0), Some(Slot::Failed(e)) if e == "page 1 can't be drawn"));
        assert!(matches!(p.slot(1), Some(Slot::Failed(e)) if e == "this page can't be shown"));
        assert!(matches!(p.slot(2), Some(Slot::Ready(_))));
        assert!(matches!(p.slot(4), Some(Slot::Ready(_))));
    });
    cx.update_window(window, |_, window, cx| {
        panel.update(cx, |p, cx| {
            p.show(20..21, window, cx);
            p.show(36..37, window, cx);
            p.show(20..21, window, cx);
            p.show(20..21, window, cx);
        })
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        panel.update(cx, |p, cx| {
            p.show(38..40, window, cx);
            assert!(p.slot(37).is_some());
            assert!(p.slot(39).is_some());
            assert!(p.slot(40).is_none());
        })
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        panel.update(cx, |p, cx| {
            p.show(10..11, window, cx);
            p.show(30..32, window, cx);
            assert!(p.slot(0).is_none());
            assert!(p.slot(10).is_none());
            assert!(matches!(p.slot(31), Some(Slot::Waiting)));
        })
    })
    .unwrap();
    cx.run_until_parked();
    assert!(cx.update(|cx| matches!(panel.read(cx).slot(0), Some(Slot::Failed(_)))));
    cx.update(|cx| {
        cx.update_window(window, |_, _, cx| {
            view.update(cx, |v, cx| {
                v.load(std::path::PathBuf::from("/nowhere/x.txt"), cx)
            })
        })
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
pub(crate) fn a_damaged_pdf_says_so_in_quick_view(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, _window, view) = quick_doc(cx, "broken.pdf", b"nope");
    let panel = pdf_panel(cx, &view);
    assert_eq!(
        cx.update(|cx| panel.read(cx).error().map(str::to_string)),
        Some("this PDF is damaged or not a PDF".into())
    );
}

#[gpui_kit::test]
pub(crate) fn office_files_preview_their_text_or_explain_why_not(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, _window, view) = quick_doc(cx, "letter.rtf", b"{\\rtf1 Dear team,\\par Thanks}");
    let paragraphs = cx.update(|cx| view.read(cx).office().map(|d| d.paragraphs.clone()));
    assert_eq!(
        paragraphs,
        Some(vec!["Dear team,".to_string(), "Thanks".to_string()])
    );
    let (_tmp, _window, view) = quick_doc(cx, "old.doc", b"junk");
    let error = cx.update(|cx| view.read(cx).error().map(str::to_string));
    assert!(error.unwrap().contains("Office 97-2003"));
    let (_tmp, window, view) = quick_doc(cx, "blob.bin", &[0, 1, 2, 255, 0, 7]);
    cx.update(|cx| {
        let v = view.read(cx);
        assert!(v.office().is_none() && v.error().is_none() && v.pdf().is_none());
    });
    send(cx, window, crate::actions::ToggleHex);
}

#[gpui_kit::test]
pub(crate) fn markdown_switches_between_rendered_and_source(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, window, view) = quick_doc(cx, "notes.md", b"# Title\n\nSome **bold** text");
    let state = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let v = view.read(cx);
            (
                v.showing_source(),
                v.text_lines().map(|l| l.first().map(|s| s.to_string())),
            )
        })
    };
    assert_eq!(state(cx), (false, None));

    VisualTestContext::from_window(window, cx).simulate_keystrokes("r");
    assert_eq!(state(cx), (true, Some(Some("# Title".to_string()))));
    frame(cx, window);

    click(cx, window, "qv-preview");
    assert_eq!(state(cx), (false, None));
    click(cx, window, "qv-source");
    assert!(state(cx).0);
    click(cx, window, "qv-hex");
    click(cx, window, "qv-source");
    assert!(state(cx).0);
}

pub(crate) fn quick_text(
    cx: &mut TestAppContext,
    body: &[u8],
) -> (
    tempfile::TempDir,
    AnyWindowHandle,
    Entity<Workspace>,
    Entity<crate::quick_view::QuickView>,
) {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::write(a.join("notes.txt"), body).unwrap();
    let (window, ws) = open(cx, &a, tmp.path());
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::QuickLook);
    let view = cx
        .update(|cx| ws.read(cx).quick_view())
        .expect("quick view");
    (tmp, window, ws, view)
}

#[gpui_kit::test]
pub(crate) fn quick_view_edits_a_text_file_and_saves_it(cx: &mut TestAppContext) {
    let _serial = serial();
    let (tmp, window, _ws, view) = quick_text(cx, b"hello\n");
    VisualTestContext::from_window(window, cx).simulate_keystrokes("e");
    assert!(cx.update(|cx| view.read(cx).editing()));
    VisualTestContext::from_window(window, cx).simulate_input("Hi ");
    cx.run_until_parked();
    click(cx, window, "qv-save");
    let file = tmp.path().join("a").join("notes.txt");
    assert_eq!(std::fs::read_to_string(file).unwrap(), "Hi hello\n");
    cx.update(|cx| {
        let v = view.read(cx);
        assert!(!v.editing());
        assert_eq!(
            v.text_lines().map(|l| l[0].to_string()),
            Some("Hi hello".into())
        );
    });
}

#[gpui_kit::test]
pub(crate) fn closing_with_unsaved_edits_asks_first(cx: &mut TestAppContext) {
    let _serial = serial();
    let (tmp, window, ws, view) = quick_text(cx, b"hello\n");
    send(cx, window, crate::actions::EditText);
    VisualTestContext::from_window(window, cx).simulate_input("x");
    cx.run_until_parked();
    click(cx, window, "qv-close");
    assert_eq!(overlays(cx, &ws), ["quick"]);
    assert!(cx.update(|cx| view.read(cx).prompting()));
    click(cx, window, "qv-unsaved-keep");
    assert!(!cx.update(|cx| view.read(cx).prompting()));
    let mut v = VisualTestContext::from_window(window, cx);
    v.simulate_click(Point::new(px(5.0), px(5.0)), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(overlays(cx, &ws), ["quick"]);
    assert!(cx.update(|cx| view.read(cx).prompting()));
    click(cx, window, "qv-unsaved-discard");
    assert_eq!(overlays(cx, &ws), Vec::<&str>::new());
    let file = tmp.path().join("a").join("notes.txt");
    assert_eq!(std::fs::read_to_string(file).unwrap(), "hello\n");
}

#[gpui_kit::test]
pub(crate) fn escape_leaves_edit_mode_and_warns_first(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, window, ws, view) = quick_text(cx, b"hello\n");
    send(cx, window, crate::actions::EditText);
    VisualTestContext::from_window(window, cx).simulate_input("x");
    cx.run_until_parked();
    VisualTestContext::from_window(window, cx).simulate_keystrokes("escape");
    assert!(cx.update(|cx| view.read(cx).prompting()));
    assert!(cx.update(|cx| view.read(cx).editing()));
    click(cx, window, "qv-unsaved-discard");
    assert!(!cx.update(|cx| view.read(cx).editing()));
    assert_eq!(overlays(cx, &ws), ["quick"]);
    frame(cx, window);
    VisualTestContext::from_window(window, cx).simulate_keystrokes("escape");
    assert_eq!(overlays(cx, &ws), Vec::<&str>::new());
}

#[gpui_kit::test]
pub(crate) fn saving_keeps_windows_line_endings(cx: &mut TestAppContext) {
    let _serial = serial();
    let (tmp, window, _ws, view) = quick_text(cx, b"one\r\ntwo\r\n");
    send(cx, window, crate::actions::EditText);
    assert!(cx.update(|cx| view.read(cx).editing()));
    VisualTestContext::from_window(window, cx).simulate_input("zero ");
    cx.run_until_parked();
    click(cx, window, "qv-save");
    let file = tmp.path().join("a").join("notes.txt");
    assert_eq!(std::fs::read(file).unwrap(), b"zero one\r\ntwo\r\n");
}

#[gpui_kit::test]
pub(crate) fn a_file_that_is_not_utf8_does_not_open_for_editing(cx: &mut TestAppContext) {
    let _serial = serial();
    let (tmp, window, _ws, view) = quick_text(cx, &[0x61, 0xff, 0x62, 0x0a]);
    send(cx, window, crate::actions::EditText);
    assert!(!cx.update(|cx| view.read(cx).editing()));
    assert_eq!(
        cx.update(|cx| view.read(cx).edit_error().map(str::to_string)),
        Some("This file is not UTF-8 text, so it can't be edited here.".to_string())
    );
    let file = tmp.path().join("a").join("notes.txt");
    assert_eq!(std::fs::read(file).unwrap(), [0x61, 0xff, 0x62, 0x0a]);
}

#[gpui_kit::test]
pub(crate) fn only_text_files_offer_an_edit_button(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, window, _ws, _view) = quick_text(cx, b"hello\n");
    frame(cx, window);
    assert!(
        VisualTestContext::from_window(window, cx)
            .debug_bounds("qv-edit")
            .is_some()
    );
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::write(a.join("blob.bin"), [0u8, 1, 2, 255, 0, 7]).unwrap();
    let (window, ws) = open(cx, &a, tmp.path());
    cursor_to(cx, &ws, "blob.bin");
    send(cx, window, crate::actions::QuickLook);
    frame(cx, window);
    assert!(
        VisualTestContext::from_window(window, cx)
            .debug_bounds("qv-edit")
            .is_none()
    );
}

#[gpui_kit::test]
fn a_slow_folder_loads_in_the_background_and_the_newest_visit_wins(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir_all(a.join("slow")).unwrap();
    std::fs::write(a.join("slow").join("only_slow.txt"), "slow").unwrap();
    std::fs::create_dir_all(a.join("fast")).unwrap();
    std::fs::write(a.join("fast").join("only_fast.txt"), "fast").unwrap();
    let (window, ws) = open(cx, &a, &b);
    let release_slow = crate::pane::hold_listing(&a.join("slow"));
    let notice = |cx: &mut TestAppContext| {
        cx.update(|cx| ws.read(cx).pane_at(0).read(cx).notice.clone())
            .map(|s| s.to_string())
    };

    cursor_to(cx, &ws, "slow");
    send(cx, window, crate::actions::OpenEntry);
    assert_eq!(
        pane_path(cx, &ws, 0),
        a,
        "the old listing stays until the new one is ready"
    );
    assert!(row_names(cx, &ws).contains(&"notes.txt".to_string()));
    assert_eq!(notice(cx), None, "no Loading state before 150 ms");

    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(notice(cx).as_deref(), Some("Loading…"));

    cursor_to(cx, &ws, "notes.txt");
    let before = cx.update(|cx| ws.read(cx).pane_at(0).read(cx).cursor);
    send(cx, window, crate::actions::MoveUp);
    let after = cx.update(|cx| ws.read(cx).pane_at(0).read(cx).cursor);
    assert!(
        after < before,
        "keys still move the cursor while a folder loads"
    );
    assert_eq!(pane_path(cx, &ws, 0), a);

    cursor_to(cx, &ws, "fast");
    send(cx, window, crate::actions::OpenEntry);
    assert_eq!(pane_path(cx, &ws, 0), a.join("fast"));
    assert!(row_names(cx, &ws).contains(&"only_fast.txt".to_string()));
    assert_eq!(notice(cx), None);

    let _ = release_slow.send(());
    cx.run_until_parked();
    assert_eq!(pane_path(cx, &ws, 0), a.join("fast"));
    let names = row_names(cx, &ws);
    assert!(names.contains(&"only_fast.txt".to_string()));
    assert!(!names.contains(&"only_slow.txt".to_string()));
}

#[gpui_kit::test]
fn back_and_forward_skip_a_folder_that_was_superseded(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir_all(a.join("slow")).unwrap();
    std::fs::create_dir_all(a.join("fast")).unwrap();
    let (window, ws) = open(cx, &a, &b);
    let _release = crate::pane::hold_listing(&a.join("slow"));

    cursor_to(cx, &ws, "slow");
    send(cx, window, crate::actions::OpenEntry);
    cursor_to(cx, &ws, "fast");
    send(cx, window, crate::actions::OpenEntry);
    assert_eq!(pane_path(cx, &ws, 0), a.join("fast"));

    send(cx, window, crate::actions::GoBack);
    assert_eq!(pane_path(cx, &ws, 0), a);
    send(cx, window, crate::actions::GoForward);
    assert_eq!(pane_path(cx, &ws, 0), a.join("fast"));
}

#[gpui_kit::test]
fn a_refresh_of_a_slow_folder_keeps_the_rows_and_the_window_responsive(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::write(a.join("zz.txt"), "zz").unwrap();
    let (window, ws) = open(cx, &a, &b);
    let cursor = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).pane_at(0).read(cx).cursor);

    let release = crate::pane::hold_listing(&a);
    std::fs::write(a.join("later.txt"), "new").unwrap();
    cursor_to(cx, &ws, "zz.txt");
    send(cx, window, crate::actions::RefreshPanes);
    assert_eq!(row_names(cx, &ws), ["notes.txt", "zz.txt"]);

    let before = cursor(cx);
    send(cx, window, crate::actions::MoveUp);
    assert!(
        cursor(cx) < before,
        "keys still move the cursor during a refresh"
    );
    cursor_to(cx, &ws, "zz.txt");

    let _ = release.send(());
    cx.run_until_parked();
    assert_eq!(row_names(cx, &ws), ["later.txt", "notes.txt", "zz.txt"]);
    let kept = cx.update(|cx| {
        let pane = ws.read(cx).pane_at(0).read(cx);
        pane.row_at_cursor().unwrap().name.to_string()
    });
    assert_eq!(kept, "zz.txt", "the cursor stays on the same item");

    let release = crate::pane::hold_listing(&a);
    send(cx, window, crate::actions::RefreshPanes);
    cx.executor().advance_clock(Duration::from_secs(21));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| ws.read(cx).pane_at(0).read(cx).error.clone())
            .map(|s| s.to_string())
            .as_deref(),
        Some("Can't open this folder: timed out after 20 s")
    );
    drop(release);
}

#[gpui_kit::test]
fn a_refresh_does_not_replace_a_navigation_that_is_loading(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir_all(a.join("slow")).unwrap();
    let (window, ws) = open(cx, &a, &b);
    let release = crate::pane::hold_listing(&a.join("slow"));

    cursor_to(cx, &ws, "slow");
    send(cx, window, crate::actions::OpenEntry);
    send(cx, window, crate::actions::RefreshPanes);
    assert_eq!(pane_path(cx, &ws, 0), a, "the navigation is still loading");
    let _ = release.send(());
    cx.run_until_parked();
    assert_eq!(pane_path(cx, &ws, 0), a.join("slow"));
}

#[gpui_kit::test]
fn a_column_child_fills_in_when_its_read_finishes_and_the_newest_click_wins(
    cx: &mut TestAppContext,
) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    for dir in ["x", "y", "z", "w"] {
        std::fs::create_dir_all(a.join(dir)).unwrap();
        std::fs::write(a.join(dir).join(format!("{dir}1.txt")), "in").unwrap();
    }
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ViewColumns);
    let notice = |cx: &mut TestAppContext, ws: &Entity<Workspace>| {
        cx.update(|cx| ws.read(cx).pane_at(0).read(cx).notice.clone())
            .map(|s| s.to_string())
    };
    let shown = |cx: &mut TestAppContext, window: AnyWindowHandle, name: &'static str| {
        frame(cx, window);
        VisualTestContext::from_window(window, cx)
            .debug_bounds(name)
            .is_some()
    };

    let release_x = crate::pane::hold_listing(&a.join("x"));
    click(cx, window, "col-0-x");
    assert!(
        !shown(cx, window, "col-1-x1.txt"),
        "the child waits for its read"
    );
    click(cx, window, "col-0-y");
    assert!(shown(cx, window, "col-1-y1.txt"));
    let _ = release_x.send(());
    cx.run_until_parked();
    assert!(shown(cx, window, "col-1-y1.txt"));
    assert!(
        !shown(cx, window, "col-1-x1.txt"),
        "the older read is dropped"
    );

    let _release_z = crate::pane::hold_listing(&a.join("z"));
    click(cx, window, "col-0-z");
    cx.executor().advance_clock(Duration::from_secs(21));
    cx.run_until_parked();
    assert!(
        !shown(cx, window, "col-1-z1.txt"),
        "a read that never answers adds no column"
    );
    assert_eq!(
        notice(cx, &ws).as_deref(),
        Some("Can't open this folder: timed out after 20 s")
    );

    let release_w = crate::pane::hold_listing(&a.join("w"));
    click(cx, window, "col-0-w");
    std::fs::remove_dir_all(a.join("w")).unwrap();
    let _ = release_w.send(());
    cx.run_until_parked();
    assert!(
        !shown(cx, window, "col-1-w1.txt"),
        "a failed read adds no column"
    );
    assert!(
        notice(cx, &ws).is_some_and(|n| n.starts_with("Can't open this folder: ")),
        "a failed read reports its error"
    );
}

#[gpui_kit::test]
fn sorting_by_size_reorders_the_listing(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::remove_file(a.join("notes.txt")).unwrap();
    std::fs::write(a.join("alpha.txt"), "x".repeat(100)).unwrap();
    std::fs::write(a.join("beta.txt"), "x").unwrap();
    std::fs::write(a.join("gamma.txt"), "x".repeat(5)).unwrap();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::SortBySize);
    let names = row_names(cx, &ws);
    assert!(
        names == ["beta.txt", "gamma.txt", "alpha.txt"]
            || names == ["alpha.txt", "gamma.txt", "beta.txt"],
        "{names:?}"
    );
}

#[gpui_kit::test]
fn a_folder_that_fails_or_never_answers_shows_its_error(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir_all(a.join("stuck")).unwrap();
    let (window, ws) = open(cx, &a, &b);
    let error = |cx: &mut TestAppContext| {
        cx.update(|cx| ws.read(cx).pane_at(0).read(cx).error.clone())
            .map(|s| s.to_string())
    };

    let _release = crate::pane::hold_listing(&a.join("stuck"));
    cursor_to(cx, &ws, "stuck");
    send(cx, window, crate::actions::OpenEntry);
    cx.executor().advance_clock(Duration::from_secs(21));
    cx.run_until_parked();
    assert_eq!(
        error(cx).as_deref(),
        Some("Can't open this folder: timed out after 20 s")
    );
    assert_eq!(pane_path(cx, &ws, 0), a);

    send(cx, window, crate::actions::MoveDown);
    assert!(
        error(cx).is_some(),
        "the pane keeps its error while the window still takes keys"
    );

    navigate_pane(cx, &ws, 0, a.join("missing"));
    assert!(
        error(cx)
            .as_deref()
            .is_some_and(|e| e.starts_with("Can't open this folder: "))
    );
    assert_eq!(pane_path(cx, &ws, 0), a);
}

pub(crate) fn row_names(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Vec<String> {
    cx.update(|cx| {
        ws.read(cx)
            .pane_at(0)
            .read(cx)
            .rows
            .iter()
            .map(|r| r.name.to_string())
            .collect()
    })
}

#[gpui_kit::test]
pub(crate) fn folders_on_top_follows_the_setting_and_persists(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir(a.join("music")).unwrap();
    let (window, ws) = open(cx, &a, &b);
    assert_eq!(row_names(cx, &ws), ["music", "notes.txt"]);
    send(cx, window, crate::actions::OpenSettings);
    click(cx, window, "section-files");
    click(cx, window, "folders-Never");
    assert_eq!(row_names(cx, &ws), ["music", "notes.txt"]);
    std::fs::create_dir(a.join("zebra")).unwrap();
    cx.update(|cx| {
        ws.read(cx)
            .pane_at(0)
            .update(cx, |p, cx| p.refresh(None, cx));
    });
    cx.run_until_parked();
    assert_eq!(row_names(cx, &ws), ["music", "notes.txt", "zebra"]);
    click(cx, window, "folders-Except by date");
    assert_eq!(row_names(cx, &ws), ["music", "zebra", "notes.txt"]);
    let saved = std::fs::read_to_string(data_dir().join("settings.json")).unwrap();
    assert!(saved.contains(r#""foldersOnTop": "exceptDate""#));
    click(cx, window, "folders-Never");
    let (_window, ws) = open(cx, &a, &b);
    assert_eq!(row_names(cx, &ws), ["music", "notes.txt", "zebra"]);
}

struct FakeUpdates {
    plan: oryn_core::update::Plan,
    results: parking_lot::Mutex<Vec<Result<PathBuf, String>>>,
    opened: parking_lot::Mutex<Vec<String>>,
}

impl FakeUpdates {
    fn new(plan: oryn_core::update::Plan, results: Vec<Result<PathBuf, String>>) -> Self {
        Self {
            plan,
            results: parking_lot::Mutex::new(results),
            opened: parking_lot::Mutex::new(Vec::new()),
        }
    }
}

impl crate::update::UpdateSource for FakeUpdates {
    fn latest(&self) -> Option<oryn_core::update::Release> {
        Some(oryn_core::update::Release {
            version: "99.0.0".into(),
            url: "https://example.com/release".into(),
            assets: Vec::new(),
        })
    }

    fn plan(&self, _: &oryn_core::update::Release) -> oryn_core::update::Plan {
        self.plan.clone()
    }

    fn install(&self, _: &oryn_core::update::Release) -> anyhow::Result<PathBuf> {
        self.results.lock().remove(0).map_err(anyhow::Error::msg)
    }

    fn open_page(&self, url: &str) {
        self.opened.lock().push(url.to_string());
    }
}

pub(crate) fn automatic() -> oryn_core::update::Plan {
    oryn_core::update::Plan::Automatic(oryn_core::update::Target {
        asset: "a".into(),
        checksums: "s".into(),
        method: oryn_core::update::Method::Binary {
            exe: PathBuf::from("oryn"),
        },
    })
}

fn with_updates(
    cx: &mut TestAppContext,
    fake: std::sync::Arc<FakeUpdates>,
) -> (tempfile::TempDir, AnyWindowHandle, Entity<Workspace>) {
    let (tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cx.update(|cx| ws.update(cx, |w, cx| w.use_updates(fake, cx)));
    cx.run_until_parked();
    (tmp, window, ws)
}

pub(crate) fn prompt(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
) -> Option<(String, Option<String>)> {
    cx.update(|cx| ws.read(cx).update_prompt())
}

#[gpui_kit::test]
pub(crate) fn update_pill_offers_the_update_and_later_closes_it(cx: &mut TestAppContext) {
    let _serial = serial();
    let fake = std::sync::Arc::new(FakeUpdates::new(automatic(), Vec::new()));
    let (_tmp, window, ws) = with_updates(cx, fake.clone());
    click(cx, window, "update-pill");
    assert_eq!(prompt(cx, &ws).map(|p| p.0), Some("Offer".into()));
    click(cx, window, "dialog-Later");
    assert_eq!(cx.update(|cx| ws.read(cx).dialog_kind()), None);
    click(cx, window, "update-pill");
    click(cx, window, "dialog-Release notes");
    assert_eq!(cx.update(|cx| ws.read(cx).dialog_kind()), None);
    assert_eq!(*fake.opened.lock(), ["https://example.com/release"]);
}

#[gpui_kit::test]
pub(crate) fn a_failed_update_can_be_tried_again_and_then_restarts(cx: &mut TestAppContext) {
    let _serial = serial();
    let fake = std::sync::Arc::new(FakeUpdates::new(
        automatic(),
        vec![
            Err("no network".into()),
            Err("still no network".into()),
            Ok(PathBuf::from("/apps/oryn")),
        ],
    ));
    let (_tmp, window, ws) = with_updates(cx, fake.clone());
    click(cx, window, "update-pill");
    click(cx, window, "dialog-Update and restart");
    assert_eq!(
        prompt(cx, &ws),
        Some(("Failed".into(), Some("no network".into())))
    );
    click(cx, window, "dialog-Open release page");
    assert_eq!(fake.opened.lock().len(), 1);
    click(cx, window, "update-pill");
    assert_eq!(prompt(cx, &ws).map(|p| p.0), Some("Offer".into()));
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(prompt(cx, &ws).map(|p| p.0), Some("Failed".into()));
    frame(cx, window);
    click(cx, window, "dialog-Try again");
    assert!(fake.results.lock().is_empty());
    assert_eq!(prompt(cx, &ws).map(|p| p.0), Some("Working".into()));
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(cx.update(|cx| ws.read(cx).dialog_kind()), Some("update"));
    frame(cx, window);
    click(cx, window, "dialog-Hide");
    assert_eq!(prompt(cx, &ws), None);
}

#[gpui_kit::test]
pub(crate) fn a_manual_install_only_opens_the_release_page(cx: &mut TestAppContext) {
    let _serial = serial();
    let fake = std::sync::Arc::new(FakeUpdates::new(
        oryn_core::update::Plan::Manual("Use your package manager."),
        Vec::new(),
    ));
    let (_tmp, window, ws) = with_updates(cx, fake.clone());
    click(cx, window, "update-pill");
    assert_eq!(
        prompt(cx, &ws).map(|p| p.0),
        Some("Manual(\"Use your package manager.\")".into())
    );
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(prompt(cx, &ws), None);
    assert_eq!(*fake.opened.lock(), ["https://example.com/release"]);
}

#[derive(Default)]
struct RecordingChrome {
    calls: parking_lot::Mutex<Vec<&'static str>>,
}

impl RecordingChrome {
    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.calls.lock())
    }
}

impl crate::chrome::WindowChrome for RecordingChrome {
    fn app_drives_window(&self) -> bool {
        true
    }

    fn shows_captions(&self) -> bool {
        true
    }

    fn start_move(&self, _: &mut gpui_kit::Window) {
        self.calls.lock().push("move");
    }

    fn minimize(&self, _: &mut gpui_kit::Window) {
        self.calls.lock().push("minimize");
    }

    fn zoom(&self, _: &mut gpui_kit::Window) {
        self.calls.lock().push("zoom");
    }

    fn close(&self, _: &mut gpui_kit::Window, _: &mut gpui_kit::App) {
        self.calls.lock().push("close");
    }
}

fn with_chrome(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    AnyWindowHandle,
    Entity<Workspace>,
    std::rc::Rc<RecordingChrome>,
) {
    let (tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    let chrome = std::rc::Rc::new(RecordingChrome::default());
    cx.update(|cx| ws.update(cx, |w, cx| w.use_chrome(chrome.clone(), cx)));
    cx.run_until_parked();
    (tmp, window, ws, chrome)
}

pub(crate) fn press_and_drag(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    at: Point<gpui_kit::Pixels>,
) {
    let mut v = VisualTestContext::from_window(window, cx);
    v.simulate_mouse_move(at, None, Modifiers::none());
    v.simulate_event(MouseDownEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    v.simulate_mouse_move(
        at + Point::new(px(4.0), px(0.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    v.simulate_mouse_move(
        at + Point::new(px(8.0), px(0.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    v.simulate_event(MouseUpEvent {
        position: at + Point::new(px(8.0), px(0.0)),
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 1,
    });
    v.run_until_parked();
}

#[gpui_kit::test]
pub(crate) fn title_bar_buttons_take_clicks_instead_of_dragging_the_window(
    cx: &mut TestAppContext,
) {
    let _serial = serial();
    show_every_section_and_button();
    let (_tmp, window, _ws, chrome) = with_chrome(cx);

    for sel in [
        "btn-settings",
        "btn-add-tab",
        "tool-up",
        "btn-pane-toggle",
        "btn-remote",
        "tab-0",
        "sidebar-toggle",
        "win-min",
    ] {
        let at = bounds_of(cx, window, sel).center();
        press_and_drag(cx, window, at);
        assert!(!chrome.take().contains(&"move"), "{sel} dragged the window");
        send(cx, window, crate::actions::CancelPrompt);
    }

    let title = bounds_of(cx, window, "header-drag").center();
    press_and_drag(cx, window, title);
    assert_eq!(chrome.take(), ["move"]);
}

#[gpui_kit::test]
pub(crate) fn settings_open_from_the_title_bar_and_cover_the_drag_area(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, window, ws, chrome) = with_chrome(cx);
    click(cx, window, "btn-settings");
    assert_eq!(overlays(cx, &ws), ["settings"]);

    let title = bounds_of(cx, window, "header-drag").center();
    press_and_drag(cx, window, title);
    assert!(chrome.take().is_empty());
    assert!(overlays(cx, &ws).is_empty());

    click(cx, window, "btn-settings");
    click(cx, window, "section-files");
    click(cx, window, "folders-Never");
    let saved = std::fs::read_to_string(data_dir().join("settings.json")).unwrap();
    assert!(saved.contains(r#""foldersOnTop": "never""#));
}

#[gpui_kit::test]
pub(crate) fn window_buttons_and_double_click_drive_the_window(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, window, _ws, chrome) = with_chrome(cx);
    for sel in ["win-min", "win-max", "win-close"] {
        click(cx, window, sel);
    }
    assert_eq!(chrome.take(), ["minimize", "zoom", "close"]);

    double_click(cx, window, "header-drag");
    assert_eq!(chrome.take(), ["zoom"]);
}

#[gpui_kit::test]
pub(crate) fn settings_fit_a_small_window_and_scroll(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    VisualTestContext::from_window(window, cx).simulate_resize(size(px(900.0), px(560.0)));
    send(cx, window, crate::actions::OpenSettings);
    assert_eq!(overlays(cx, &ws), ["settings"]);
    let done = bounds_of(cx, window, "btn-settings-done");
    assert!(
        done.bottom() <= px(560.0),
        "Done sits off screen at {done:?}"
    );
    let header = bounds_of(cx, window, "header-drag");
    let body = bounds_of(cx, window, "settings-body");
    assert!(body.top() > header.bottom(), "settings cover the title bar");
    click(cx, window, "btn-settings-done");
    assert!(overlays(cx, &ws).is_empty());
}

#[gpui_kit::test]
pub(crate) fn long_settings_descriptions_wrap_inside_their_row(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, _ws) = open(cx, &a, &b);
    VisualTestContext::from_window(window, cx).simulate_resize(size(px(1440.0), px(1600.0)));
    send(cx, window, crate::actions::OpenSettings);
    click(cx, window, "section-window");
    let short = bounds_of(cx, window, "settings-dual-hint");
    for (section, row, hint) in [
        (
            "section-files",
            "settings-dimensions",
            "settings-dimensions-hint",
        ),
        (
            "section-copy-move",
            "settings-verify",
            "settings-verify-hint",
        ),
        ("section-files", "settings-length", "settings-length-hint"),
    ] {
        click(cx, window, section);
        let row = bounds_of(cx, window, row);
        let text = bounds_of(cx, window, hint);
        assert!(
            text.right() <= row.right() - px(48.0),
            "{hint} {text:?} {row:?}"
        );
        assert!(
            text.size.height >= short.size.height * 2.0,
            "{hint} {text:?}"
        );
    }
}

#[gpui_kit::test]
pub(crate) fn grid_cursor_stays_visible_after_mark_all(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::write(a.join("second.txt"), "x").unwrap();
    let (window, _ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ViewGrid);
    send(cx, window, crate::actions::MoveRight);
    send(cx, window, crate::actions::MarkAll);
    let (cursor_bg, cursor_border) = cx.update(|cx| {
        let p = crate::theme::palette(cx);
        (
            gpui_kit::Background::from(crate::theme::with_alpha(p.accent, 0.34)),
            crate::theme::with_alpha(p.accent, 0.6),
        )
    });
    let quads = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.painted_quads()
        })
        .unwrap();
    let cursor_tiles: Vec<_> = quads
        .iter()
        .filter(|q| q.background == cursor_bg)
        .map(|q| q.bounds)
        .collect();
    let borders: Vec<_> = quads
        .iter()
        .filter(|q| cursor_tiles.contains(&q.bounds) && q.border_widths.top.0 > 0.0)
        .map(|q| q.border_color)
        .collect();
    assert!(!borders.is_empty());
    assert!(borders.iter().all(|c| *c == cursor_border));
}

#[gpui_kit::test]
pub(crate) fn tooltip_view_renders_its_text(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let window = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            let view = crate::tooltip::tip("Back")(window, cx);
            cx.new(|_| Holder(view))
        })
        .expect("open window")
    });
    cx.update_window(window.0, |_, window, cx| window.render_frame(cx))
        .unwrap();
}

struct Holder(gpui_kit::AnyView);

impl gpui_kit::Render for Holder {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        self.0.clone()
    }
}

pub(crate) fn click_with(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    sel: &'static str,
    modifiers: Modifiers,
) {
    let at = bounds_of(cx, window, sel).center();
    let mut v = VisualTestContext::from_window(window, cx);
    v.simulate_click(at, modifiers);
    v.run_until_parked();
}

pub(crate) fn toggle_key() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::command()
    } else {
        Modifiers {
            control: true,
            ..Default::default()
        }
    }
}

pub(crate) fn shift_key() -> Modifiers {
    Modifiers {
        shift: true,
        ..Default::default()
    }
}

pub(crate) fn marked(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Vec<String> {
    cx.update(|cx| {
        let pane = ws.read(cx).pane_at(0).read(cx);
        if !pane.has_marks() {
            return Vec::new();
        }
        pane.targets()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    })
}

pub(crate) fn letters() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let (tmp, a, b) = dirs();
    for name in ["a1.txt", "b2.txt", "c3.txt", "d4.txt"] {
        std::fs::write(a.join(name), "x").unwrap();
    }
    (tmp, a, b)
}

#[gpui_kit::test]
pub(crate) fn shift_arrows_mark_a_range_in_the_list(cx: &mut TestAppContext) {
    use crate::actions::*;
    let _serial = serial();
    let (_tmp, a, b) = letters();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "a1.txt");

    VisualTestContext::from_window(window, cx).simulate_keystrokes("shift-down");
    assert_eq!(marked(cx, &ws), ["a1.txt", "b2.txt"]);
    send(cx, window, SelectDown);
    assert_eq!(marked(cx, &ws), ["a1.txt", "b2.txt", "c3.txt"]);
    send(cx, window, SelectUp);
    assert_eq!(marked(cx, &ws), ["a1.txt", "b2.txt"]);
    send(cx, window, SelectLeft);
    send(cx, window, SelectRight);
    assert_eq!(marked(cx, &ws), ["a1.txt", "b2.txt"]);

    send(cx, window, MoveDown);
    assert_eq!(marked(cx, &ws), ["a1.txt", "b2.txt"]);
    send(cx, window, SelectDown);
    assert_eq!(marked(cx, &ws), ["a1.txt", "b2.txt", "c3.txt", "d4.txt"]);
    send(cx, window, SelectHome);
    assert_eq!(marked(cx, &ws), ["a1.txt", "b2.txt", "c3.txt"]);
    send(cx, window, SelectEnd);
    assert_eq!(marked(cx, &ws).len(), 5);
    send(cx, window, SelectPageUp);
    assert_eq!(marked(cx, &ws), ["a1.txt", "b2.txt", "c3.txt"]);
    send(cx, window, SelectPageDown);
    assert_eq!(marked(cx, &ws).len(), 5);
    frame(cx, window);

    send(cx, window, MarkAll);
    assert!(marked(cx, &ws).is_empty());
    send(cx, window, MarkAll);
    assert_eq!(marked(cx, &ws).len(), 5);
    send(cx, window, ClearSelection);
    assert!(marked(cx, &ws).is_empty());
    send(cx, window, SelectLeft);
    send(cx, window, SelectRight);
    assert!(marked(cx, &ws).is_empty());

    cursor_to(cx, &ws, "a1.txt");
    send(cx, window, SelectDown);
    assert_eq!(marked(cx, &ws), ["a1.txt", "b2.txt"]);
    send(cx, window, InvertSelection);
    send(cx, window, SelectDown);
    assert_eq!(marked(cx, &ws), ["b2.txt", "c3.txt", "d4.txt", "notes.txt"]);
    send(cx, window, ClearSelection);

    for action in [
        Box::new(MoveUp) as Box<dyn Action>,
        Box::new(MoveLeft),
        Box::new(MoveRight),
        Box::new(PageUp),
        Box::new(PageDown),
        Box::new(MoveHome),
        Box::new(MoveEnd),
    ] {
        cx.update_window(window, |_, window, cx| window.dispatch_action(action, cx))
            .unwrap();
    }
    cx.run_until_parked();
    assert!(marked(cx, &ws).is_empty());
}

#[gpui_kit::test]
pub(crate) fn command_and_shift_clicks_build_a_selection(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = letters();
    let (window, ws) = open(cx, &a, &b);

    click(cx, window, "row-a1.txt");
    assert!(marked(cx, &ws).is_empty());
    click_with(cx, window, "row-c3.txt", toggle_key());
    assert_eq!(marked(cx, &ws), ["a1.txt", "c3.txt"]);
    click_with(cx, window, "row-a1.txt", toggle_key());
    assert_eq!(marked(cx, &ws), ["c3.txt"]);
    click_with(cx, window, "row-d4.txt", shift_key());
    assert_eq!(marked(cx, &ws), ["a1.txt", "b2.txt", "c3.txt", "d4.txt"]);
    click(cx, window, "row-b2.txt");
    assert!(marked(cx, &ws).is_empty());

    send(cx, window, crate::actions::ViewGrid);
    cursor_to(cx, &ws, "a1.txt");
    send(cx, window, crate::actions::SelectRight);
    assert_eq!(marked(cx, &ws), ["a1.txt", "b2.txt"]);
    send(cx, window, crate::actions::SelectLeft);
    assert_eq!(marked(cx, &ws), ["a1.txt"]);
    click_with(cx, window, "row-c3.txt", shift_key());
    assert_eq!(marked(cx, &ws), ["a1.txt", "b2.txt", "c3.txt"]);
}

#[gpui_kit::test]
pub(crate) fn columns_mark_items_in_the_focused_column(cx: &mut TestAppContext) {
    use crate::actions::*;
    let _serial = serial();
    let (_tmp, a, b) = letters();
    let sub = a.join("sub");
    std::fs::create_dir(&sub).unwrap();
    for name in ["x.txt", "y.txt", "z.txt"] {
        std::fs::write(sub.join(name), "abc").unwrap();
    }
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, ViewColumns);

    click(cx, window, "col-0-a1.txt");
    send(cx, window, SelectDown);
    assert_eq!(marked(cx, &ws), ["a1.txt", "b2.txt"]);
    frame(cx, window);
    send(cx, window, ToggleMark);
    assert_eq!(marked(cx, &ws), ["a1.txt"]);
    click_with(cx, window, "col-0-d4.txt", toggle_key());
    assert_eq!(marked(cx, &ws), ["a1.txt", "d4.txt"]);
    send(cx, window, SelectByExtension);
    assert_eq!(marked(cx, &ws).len(), 5);
    send(cx, window, InvertSelection);
    assert_eq!(marked(cx, &ws), ["sub"]);

    click(cx, window, "col-0-sub");
    assert!(marked(cx, &ws).is_empty());
    click(cx, window, "col-1-x.txt");
    send(cx, window, MarkAll);
    assert_eq!(marked(cx, &ws), ["x.txt", "y.txt", "z.txt"]);
    let summary = cx.update(|cx| ws.read(cx).pane_at(0).read(cx).marked_summary());
    assert_eq!(summary, (3, 9));
    frame(cx, window);

    cx.update(|cx| {
        ws.read(cx)
            .pane_at(0)
            .update(cx, |p, cx| p.refresh(None, cx))
    });
    assert_eq!(marked(cx, &ws), ["x.txt", "y.txt", "z.txt"]);

    click_with(cx, window, "col-1-y.txt", toggle_key());
    assert_eq!(marked(cx, &ws), ["x.txt", "z.txt"]);
    send(cx, window, ClearSelection);
    click(cx, window, "col-1-x.txt");
    click_with(cx, window, "col-1-z.txt", shift_key());
    assert_eq!(marked(cx, &ws), ["x.txt", "y.txt", "z.txt"]);
    let paths = cx.update(|cx| ws.read(cx).pane_at(0).read(cx).targets());
    assert_eq!(paths[0], sub.join("x.txt"));

    send(cx, window, MoveLeft);
    send(cx, window, SelectDown);
    assert_eq!(marked(cx, &ws), ["a1.txt", "sub"]);

    cx.update(|cx| ws.read(cx).pane_at(0).update(cx, |p, _| p.clear_marks()));
    assert!(marked(cx, &ws).is_empty());
}

pub(crate) fn run_git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

pub(crate) fn repo_with_first_commit(dir: &Path) {
    run_git(dir, &["init", "-q", "-b", "main"]);
    run_git(dir, &["config", "user.name", "T"]);
    run_git(dir, &["config", "user.email", "t@example.com"]);
    run_git(dir, &["config", "commit.gpgsign", "false"]);
    run_git(dir, &["add", "-A"]);
    run_git(dir, &["commit", "-q", "-m", "init"]);
}

pub(crate) fn file_history(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
) -> Entity<FileHistoryTool> {
    cx.update(|cx| ws.read(cx).tool_view::<FileHistoryTool>())
        .expect("File History is open")
}

#[gpui_kit::test]
pub(crate) fn file_history_switches_between_history_blame_and_changes(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::write(a.join("notes.txt"), "hello\n").unwrap();
    repo_with_first_commit(&a);
    std::fs::write(a.join("notes.txt"), "hello\nmore\n").unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::ShowFileHistory);
    assert_eq!(
        cx.update(|cx| ws.read(cx).tool_kind()),
        Some(ToolKind::FileHistory)
    );
    let tool = file_history(cx, &ws);

    assert_eq!(cx.update(|cx| tool.read(cx).tab()), Tab::History);
    bounds_of(cx, window, "file-history-log");
    assert_eq!(cx.update(|cx| tool.read(cx).commits().len()), 1);
    assert!(cx.update(|cx| tool.read(cx).shown().iter().any(|l| l.text == "hello")));

    click(cx, window, "file-history-tab-blame");
    assert_eq!(cx.update(|cx| tool.read(cx).tab()), Tab::Blame);
    bounds_of(cx, window, "file-history-blame");
    let blame = cx.update(|cx| {
        tool.read(cx)
            .blame_lines()
            .iter()
            .map(|l| (l.line_num, l.content.clone(), l.author.clone()))
            .collect::<Vec<_>>()
    });
    assert_eq!(blame.len(), 2);
    assert_eq!(blame[0], (1, "hello".to_string(), "T".to_string()));

    click(cx, window, "file-history-tab-changes");
    assert_eq!(cx.update(|cx| tool.read(cx).tab()), Tab::Changes);
    bounds_of(cx, window, "file-history-changes");
    assert!(cx.update(|cx| {
        tool.read(cx)
            .changes()
            .iter()
            .any(|l| l.kind == oryn_core::tools::repo::LineKind::Added && l.text == "more")
    }));

    click(cx, window, "file-history-tab-history");
    assert_eq!(cx.update(|cx| tool.read(cx).tab()), Tab::History);
    bounds_of(cx, window, "file-history-log");
}

#[gpui_kit::test]
pub(crate) fn file_history_explains_a_folder_a_file_outside_git_and_an_untracked_file(
    cx: &mut TestAppContext,
) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir(a.join("sub")).unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "sub");
    send(cx, window, crate::actions::ShowFileHistory);
    let tool = file_history(cx, &ws);
    assert_eq!(
        cx.update(|cx| tool.read(cx).message().map(str::to_string)),
        Some("This is a folder. File History works on one file.".to_string())
    );
    bounds_of(cx, window, "file-history-problem");

    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::ShowFileHistory);
    let tool = file_history(cx, &ws);
    assert_eq!(
        cx.update(|cx| tool.read(cx).message().map(str::to_string)),
        Some("This file isn't inside a Git repository.".to_string())
    );
    bounds_of(cx, window, "file-history-problem");

    let (_tmp, a, b) = dirs();
    repo_with_first_commit(&a);
    std::fs::write(a.join("fresh.txt"), "new").unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "fresh.txt");
    send(cx, window, crate::actions::ShowFileHistory);
    let tool = file_history(cx, &ws);
    assert_eq!(
        cx.update(|cx| tool.read(cx).message().map(str::to_string)),
        Some("This file is not in Git yet.".to_string())
    );
    click(cx, window, "file-history-tab-changes");
    assert_eq!(
        cx.update(|cx| tool.read(cx).message().map(str::to_string)),
        Some("This file is not in Git yet.".to_string())
    );
}

pub(crate) fn type_into_dialog(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    ws: &Entity<Workspace>,
    text: &str,
) {
    cx.update_window(window, |_, w, cx| {
        ws.update(cx, |ws, cx| ws.set_dialog_value(text, w, cx))
    })
    .unwrap();
}

pub(crate) fn dialog_error(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Option<String> {
    cx.update(|cx| ws.read(cx).dialog_error())
}

pub(crate) fn dialog_text(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> String {
    cx.update(|cx| ws.read(cx).dialog_input_value(cx))
}

#[gpui_kit::test]
pub(crate) fn copy_clash_can_keep_both(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::write(b.join("notes.txt"), "old").unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(cx.update(|cx| ws.read(cx).dialog_kind()), Some("transfer"));
    assert!(overlays(cx, &ws).contains(&"dialog"));

    click(cx, window, "dialog-Keep both");
    cx.run_until_parked();
    assert!(!overlays(cx, &ws).contains(&"dialog"));
    assert_eq!(std::fs::read_to_string(b.join("notes.txt")).unwrap(), "old");
    assert_eq!(
        std::fs::read_to_string(b.join("notes (2).txt")).unwrap(),
        "hello"
    );
}

fn stamp(path: &Path, secs: u64) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}

fn put(path: &Path, body: &str, secs: u64) {
    std::fs::write(path, body).unwrap();
    stamp(path, secs);
}

fn on_screen(cx: &mut TestAppContext, window: AnyWindowHandle, sel: &'static str) -> bool {
    frame(cx, window);
    let mut v = VisualTestContext::from_window(window, cx);
    v.debug_bounds(sel).is_some()
}

fn clashes(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Vec<oryn_core::clash::Clash> {
    cx.update(|cx| ws.read(cx).dialog_clashes())
}

fn ask_to_copy(cx: &mut TestAppContext, window: AnyWindowHandle) {
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
}

#[gpui_kit::test]
fn the_clash_dialog_shows_both_files_and_marks_the_newer_and_larger(cx: &mut TestAppContext) {
    use oryn_core::clash::Side;
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    put(&a.join("notes.txt"), "a longer and newer text", 2_000_000);
    put(&b.join("notes.txt"), "old", 1_000_000);
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    ask_to_copy(cx, window);

    let found = clashes(cx, &ws);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].existing.size, 3);
    assert_eq!(found[0].incoming.size, 23);
    assert_eq!(
        (found[0].newer, found[0].larger),
        (Side::Incoming, Side::Incoming)
    );
    assert_eq!(
        found[0].incoming.modified,
        Some(std::time::UNIX_EPOCH + Duration::from_secs(2_000_000))
    );
    for sel in [
        "conflict-existing",
        "conflict-incoming",
        "conflict-size-existing",
        "conflict-date-incoming",
        "conflict-newer-incoming",
        "conflict-larger-incoming",
        "conflict-replace-if-newer",
    ] {
        bounds_of(cx, window, sel);
    }
    assert!(!on_screen(cx, window, "conflict-newer-existing"));
    assert!(!on_screen(cx, window, "conflict-larger-existing"));
}

#[gpui_kit::test]
fn the_marks_follow_an_existing_file_that_is_newer_and_larger(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    put(&a.join("notes.txt"), "old", 1_000_000);
    put(&b.join("notes.txt"), "newer and larger", 2_000_000);
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    ask_to_copy(cx, window);

    bounds_of(cx, window, "conflict-newer-existing");
    bounds_of(cx, window, "conflict-larger-existing");
    assert!(!on_screen(cx, window, "conflict-newer-incoming"));
    assert!(!on_screen(cx, window, "conflict-larger-incoming"));
}

#[gpui_kit::test]
fn the_text_preview_shows_the_first_lines(cx: &mut TestAppContext) {
    use oryn_core::clash::Preview;
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let lines: Vec<String> = (1..=12).map(|n| format!("line {n}")).collect();
    put(&a.join("notes.txt"), &lines.join("\n"), 2_000_000);
    put(&b.join("notes.txt"), "just one", 1_000_000);
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    ask_to_copy(cx, window);

    let found = clashes(cx, &ws);
    assert_eq!(
        found[0].incoming.preview,
        Some(Preview::Text(lines[..8].join("\n")))
    );
    assert_eq!(
        found[0].existing.preview,
        Some(Preview::Text("just one".into()))
    );
    bounds_of(cx, window, "conflict-preview-incoming");
    bounds_of(cx, window, "conflict-preview-existing");
}

#[gpui_kit::test]
fn an_image_clash_shows_a_picture_preview(cx: &mut TestAppContext) {
    use oryn_core::clash::Preview;
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let png = |color: u8| {
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([color, 0, 0, 255]),
        ))
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
        bytes
    };
    std::fs::write(a.join("pic.png"), png(200)).unwrap();
    std::fs::write(b.join("pic.png"), png(10)).unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "pic.png");
    ask_to_copy(cx, window);

    let found = clashes(cx, &ws);
    assert_eq!(
        found[0].incoming.preview,
        Some(Preview::Image(a.join("pic.png")))
    );
    bounds_of(cx, window, "conflict-preview-incoming");
    bounds_of(cx, window, "conflict-preview-existing");
}

#[gpui_kit::test]
fn replace_if_newer_replaces_only_the_older_target(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    put(&a.join("notes.txt"), "incoming notes", 2_000_000);
    put(&b.join("notes.txt"), "old notes", 1_000_000);
    put(&a.join("report.txt"), "incoming report", 1_000_000);
    put(&b.join("report.txt"), "newer report", 2_000_000);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::MarkAll);
    ask_to_copy(cx, window);
    assert_eq!(clashes(cx, &ws).len(), 2);

    click(cx, window, "conflict-replace-if-newer");
    cx.run_until_parked();

    assert_eq!(dialog_kind_of(cx, &ws), None);
    assert_eq!(
        std::fs::read_to_string(b.join("notes.txt")).unwrap(),
        "incoming notes"
    );
    assert_eq!(
        std::fs::read_to_string(b.join("report.txt")).unwrap(),
        "newer report"
    );
}

#[gpui_kit::test]
fn one_choice_covers_every_clash_in_the_job_and_nothing_is_asked_again(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir_all(a.join("album")).unwrap();
    std::fs::create_dir_all(b.join("album")).unwrap();
    put(&a.join("notes.txt"), "incoming notes", 2_000_000);
    put(&b.join("notes.txt"), "old notes", 1_000_000);
    put(&a.join("album/fresh.txt"), "incoming fresh", 2_000_000);
    put(&b.join("album/fresh.txt"), "old fresh", 1_000_000);
    put(&a.join("album/stale.txt"), "incoming stale", 1_000_000);
    put(&b.join("album/stale.txt"), "kept stale", 2_000_000);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::MarkAll);
    ask_to_copy(cx, window);

    assert_eq!(clashes(cx, &ws).len(), 2);
    assert!(on_screen(cx, window, "conflict-0"));
    assert!(on_screen(cx, window, "conflict-1"));
    assert!(!on_screen(cx, window, "conflict-more"));
    let body = cx.update(|cx| ws.read(cx).dialog_subtitle());
    assert!(
        body.ends_with("Your choice applies to all 2 items."),
        "{body}"
    );

    click(cx, window, "conflict-replace-if-newer");
    cx.run_until_parked();

    assert_eq!(dialog_kind_of(cx, &ws), None);
    let read = |name: &str| std::fs::read_to_string(b.join(name)).unwrap();
    assert_eq!(read("notes.txt"), "incoming notes");
    assert_eq!(read("album/fresh.txt"), "incoming fresh");
    assert_eq!(read("album/stale.txt"), "kept stale");
}

#[gpui_kit::test]
fn a_long_list_of_clashes_shows_twenty_rows_and_a_count(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    for n in 0..23 {
        put(&a.join(format!("f{n:02}.txt")), "incoming", 2_000_000);
        put(&b.join(format!("f{n:02}.txt")), "old", 1_000_000);
    }
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::MarkAll);
    ask_to_copy(cx, window);

    assert_eq!(clashes(cx, &ws).len(), 23);
    assert!(on_screen(cx, window, "conflict-19"));
    assert!(!on_screen(cx, window, "conflict-20"));
    assert!(on_screen(cx, window, "conflict-more"));
    assert!(on_screen(cx, window, "conflict-0-newer-incoming"));
    assert!(on_screen(cx, window, "conflict-0-larger-incoming"));
}

#[gpui_kit::test]
fn compare_opens_the_diff_of_a_single_clash_and_keeps_the_dialog(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    put(&a.join("notes.txt"), "same\nnew line\n", 2_000_000);
    put(&b.join("notes.txt"), "same\nold line\n", 1_000_000);
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    ask_to_copy(cx, window);
    assert_eq!(cx.update(|cx| ws.read(cx).dialog_diff()), None);

    click(cx, window, "conflict-compare");
    assert_eq!(dialog_kind_of(cx, &ws), Some("transfer"));
    let diff = cx.update(|cx| ws.read(cx).dialog_diff()).unwrap();
    assert!(diff.iter().any(|l| l == "old line"), "{diff:?}");
    assert!(diff.iter().any(|l| l == "new line"), "{diff:?}");
    bounds_of(cx, window, "conflict-diff");
    assert_eq!(
        std::fs::read_to_string(b.join("notes.txt")).unwrap(),
        "same\nold line\n"
    );

    click(cx, window, "conflict-compare");
    assert_eq!(cx.update(|cx| ws.read(cx).dialog_diff()), None);
    assert!(!on_screen(cx, window, "conflict-diff"));
    click(cx, window, "conflict-replace-if-newer");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(b.join("notes.txt")).unwrap(),
        "same\nnew line\n"
    );
}

#[gpui_kit::test]
fn compare_reports_a_file_that_disappeared_and_keeps_the_dialog(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    put(&a.join("notes.txt"), "x", 2_000_000);
    put(&b.join("notes.txt"), "y", 1_000_000);
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    ask_to_copy(cx, window);
    std::fs::remove_file(b.join("notes.txt")).unwrap();

    click(cx, window, "conflict-compare");

    assert_eq!(dialog_kind_of(cx, &ws), Some("transfer"));
    let diff = cx.update(|cx| ws.read(cx).dialog_diff()).unwrap();
    assert_eq!(diff.len(), 1);
    assert!(!diff[0].is_empty());
}

#[gpui_kit::test]
fn a_closed_server_stops_the_copy_before_any_question(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::CopyToOther);
    let gone = oryn_core::services::remote::mount::remote_path("gone", "/");
    type_into_dialog(cx, window, &ws, &gone.to_string_lossy());
    send(cx, window, crate::actions::ConfirmPrompt);

    assert_eq!(dialog_kind_of(cx, &ws), Some("transfer"));
    assert_eq!(
        dialog_error(cx, &ws).as_deref(),
        Some(oryn_core::vfs::CLOSED)
    );
    assert!(clashes(cx, &ws).is_empty());
    assert_eq!(cx.update(|cx| ws.read(cx).dialog_diff()), None);
}

#[gpui_kit::test]
fn compare_says_when_the_two_files_hold_the_same_text(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    put(&a.join("notes.txt"), "same", 2_000_000);
    put(&b.join("notes.txt"), "same", 1_000_000);
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    ask_to_copy(cx, window);

    click(cx, window, "conflict-compare");
    assert_eq!(
        cx.update(|cx| ws.read(cx).dialog_diff()),
        Some(vec!["The two files have the same content.".to_string()])
    );
}

#[gpui_kit::test]
fn compare_is_not_offered_for_several_clashes(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    put(&a.join("notes.txt"), "x", 2_000_000);
    put(&b.join("notes.txt"), "y", 1_000_000);
    put(&a.join("more.txt"), "x", 2_000_000);
    put(&b.join("more.txt"), "y", 1_000_000);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::MarkAll);
    ask_to_copy(cx, window);

    assert_eq!(clashes(cx, &ws).len(), 2);
    assert!(!on_screen(cx, window, "conflict-compare"));
    assert!(on_screen(cx, window, "conflict-replace-if-newer"));
}

#[gpui_kit::test]
fn compare_is_not_offered_for_a_folder_clash(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir_all(a.join("album")).unwrap();
    std::fs::create_dir_all(b.join("album")).unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "album");
    ask_to_copy(cx, window);

    assert!(clashes(cx, &ws)[0].existing.is_dir);
    assert!(!on_screen(cx, window, "conflict-compare"));
    bounds_of(cx, window, "conflict-replace-if-newer");
}

#[gpui_kit::test]
pub(crate) fn copy_clash_can_rename_the_copy(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::write(b.join("notes.txt"), "old").unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);

    click(cx, window, "dialog-Rename\u{2026}");
    assert_eq!(
        cx.update(|cx| ws.read(cx).dialog_kind()),
        Some("transfer-rename")
    );
    assert_eq!(dialog_text(cx, &ws), "notes (2).txt");

    type_into_dialog(cx, window, &ws, "renamed.txt");
    click(cx, window, "dialog-Copy");
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| ws.read(cx).dialog_kind()), None);
    assert_eq!(
        std::fs::read_to_string(b.join("renamed.txt")).unwrap(),
        "hello"
    );
    assert_eq!(std::fs::read_to_string(b.join("notes.txt")).unwrap(), "old");
}

#[gpui_kit::test]
pub(crate) fn rename_step_rejects_an_invalid_name(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::write(b.join("notes.txt"), "old").unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    click(cx, window, "dialog-Rename\u{2026}");

    type_into_dialog(cx, window, &ws, "bad/name.txt");
    click(cx, window, "dialog-Copy");
    assert_eq!(
        cx.update(|cx| ws.read(cx).dialog_kind()),
        Some("transfer-rename")
    );
    assert_eq!(
        dialog_error(cx, &ws),
        Some(oryn_core::ui::rename::validate_name("bad/name.txt").unwrap_err())
    );
    assert!(!b.join("bad").exists());
    assert_eq!(std::fs::read_to_string(b.join("notes.txt")).unwrap(), "old");
}

#[gpui_kit::test]
pub(crate) fn rename_step_rejects_a_name_already_taken(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::write(b.join("notes.txt"), "old").unwrap();
    std::fs::write(b.join("taken.txt"), "other").unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    click(cx, window, "dialog-Rename\u{2026}");

    type_into_dialog(cx, window, &ws, "taken.txt");
    click(cx, window, "dialog-Copy");
    assert_eq!(
        cx.update(|cx| ws.read(cx).dialog_kind()),
        Some("transfer-rename")
    );
    assert_eq!(
        dialog_error(cx, &ws).as_deref(),
        Some("\u{201c}taken.txt\u{201d} already exists.")
    );
    assert_eq!(
        std::fs::read_to_string(b.join("taken.txt")).unwrap(),
        "other"
    );
    assert_eq!(std::fs::read_dir(&b).unwrap().count(), 2);
}

#[gpui_kit::test]
pub(crate) fn show_stats_opens_a_live_snapshot(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ShowStats);
    assert_eq!(
        cx.update(|cx| ws.read(cx).tool_kind()),
        Some(ToolKind::Stats)
    );
    let stats = cx.update(|cx| ws.read(cx).stats_tool()).unwrap();
    let v = VisualTestContext::from_window(window, cx);
    v.run_until_parked();
    assert!(cx.update(|cx| stats.read(cx).snapshot().is_some_and(|s| s.mem_total > 0)));
}

#[gpui_kit::test]
pub(crate) fn file_history_follows_the_cursor_not_the_marks(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::write(a.join("notes.txt"), "hello\n").unwrap();
    std::fs::write(a.join("other.txt"), "elsewhere\n").unwrap();
    repo_with_first_commit(&a);
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "other.txt");
    send(cx, window, crate::actions::ToggleMark);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::ShowFileHistory);
    cx.run_until_parked();
    let tool = file_history(cx, &ws);
    assert_eq!(
        cx.update(|cx| tool.read(cx).message().map(str::to_string)),
        None
    );
    assert!(cx.update(|cx| tool.read(cx).shown().iter().any(|l| l.text == "hello")));
    assert!(!cx.update(|cx| tool.read(cx).shown().iter().any(|l| l.text == "elsewhere")));
}

pub(crate) fn launched() -> Vec<(String, Vec<String>)> {
    crate::opener::LAUNCHED.lock().clone()
}

pub(crate) fn dialog_kind_of(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
) -> Option<&'static str> {
    cx.update(|cx| ws.read(cx).dialog_kind())
}

#[gpui_kit::test]
pub(crate) fn f4_opens_a_file_in_the_system_editor_and_skips_folders(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir_all(a.join("sub")).unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "sub");
    send(cx, window, crate::actions::OpenInEditor);
    assert!(launched().is_empty());
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::OpenInEditor);
    let expected = oryn_core::tools::launch::editor_command(
        "",
        &a.join("notes.txt"),
        oryn_core::tools::launch::Os::current(),
    )
    .unwrap();
    assert_eq!(launched(), vec![expected]);
}

#[gpui_kit::test]
pub(crate) fn a_custom_editor_is_saved_and_used_by_f4(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::SetEditor);
    assert_eq!(dialog_kind_of(cx, &ws), Some("set-editor"));
    assert_eq!(dialog_text(cx, &ws), "");
    type_into_dialog(cx, window, &ws, "myedit --wait");
    click(cx, window, "dialog-Save");
    assert_eq!(dialog_kind_of(cx, &ws), None);
    let saved =
        oryn_core::settings::Settings::load_from(&oryn_core::settings::Settings::path().unwrap());
    assert_eq!(saved.editor, "myedit --wait");
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::OpenInEditor);
    assert_eq!(
        launched(),
        vec![(
            "myedit".to_string(),
            vec![
                "--wait".to_string(),
                a.join("notes.txt").to_string_lossy().into_owned()
            ],
        )]
    );
}

#[gpui_kit::test]
pub(crate) fn set_editor_rejects_an_unclosed_quote(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::SetEditor);
    type_into_dialog(cx, window, &ws, "\"code -w");
    click(cx, window, "dialog-Save");
    assert_eq!(dialog_kind_of(cx, &ws), Some("set-editor"));
    assert_eq!(
        dialog_error(cx, &ws).as_deref(),
        Some("Missing closing quote.")
    );
    assert!(
        oryn_core::settings::Settings::load_from(&oryn_core::settings::Settings::path().unwrap())
            .editor
            .is_empty()
    );
}

#[gpui_kit::test]
pub(crate) fn open_with_shows_a_launch_error_and_keeps_the_dialog(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::OpenWith);
    assert_eq!(dialog_kind_of(cx, &ws), Some("open-with"));
    type_into_dialog(cx, window, &ws, "");
    click(cx, window, "dialog-Open");
    assert_eq!(dialog_kind_of(cx, &ws), Some("open-with"));
    assert_eq!(dialog_error(cx, &ws).as_deref(), Some("Enter an app name."));
    type_into_dialog(cx, window, &ws, "missing-app");
    click(cx, window, "dialog-Open");
    assert_eq!(dialog_kind_of(cx, &ws), Some("open-with"));
    assert!(
        dialog_error(cx, &ws)
            .unwrap()
            .starts_with("Could not start")
    );
    let attempt = oryn_core::tools::launch::open_with_command(
        "missing-app",
        &a.join("notes.txt"),
        oryn_core::tools::launch::Os::current(),
    )
    .unwrap();
    assert_eq!(launched().last(), Some(&attempt));
}

#[gpui_kit::test]
pub(crate) fn open_with_launches_remembers_the_app_and_offers_it_again(cx: &mut TestAppContext) {
    use oryn_core::tools::launch::{Os, open_with_command};
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let file = a.join("notes.txt");
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::OpenWith);
    type_into_dialog(cx, window, &ws, "otherapp");
    click(cx, window, "dialog-Open");
    assert_eq!(dialog_kind_of(cx, &ws), None);
    assert_eq!(
        launched(),
        vec![open_with_command("otherapp", &file, Os::current()).unwrap()]
    );

    send(cx, window, crate::actions::OpenWith);
    assert_eq!(dialog_text(cx, &ws), "otherapp");
    type_into_dialog(cx, window, &ws, "thirdapp");
    click(cx, window, "dialog-Open");
    send(cx, window, crate::actions::OpenWith);
    assert_eq!(dialog_text(cx, &ws), "thirdapp");
    click(cx, window, "dialog-otherapp");
    assert_eq!(dialog_kind_of(cx, &ws), None);
    assert_eq!(
        launched().last().cloned(),
        Some(open_with_command("otherapp", &file, Os::current()).unwrap())
    );
}

#[gpui_kit::test]
pub(crate) fn f4_inside_an_archive_asks_to_extract_first(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    make_zip(&a.join("bundle.zip"));
    let (window, ws) = open(cx, &a, &b);
    double_click(cx, window, "row-bundle.zip");
    cursor_to(cx, &ws, "top.txt");
    send(cx, window, crate::actions::OpenInEditor);
    cx.run_until_parked();
    assert!(launched().is_empty());
    let notice = cx.update(|cx| ws.read(cx).pane_at(0).read(cx).notice.clone());
    assert_eq!(
        notice.as_deref(),
        Some("Extract the file first to open it in another app.")
    );
}

#[gpui_kit::test]
pub(crate) fn sidebar_drive_rows_open_each_mounted_volume(cx: &mut TestAppContext) {
    let _serial = serial();
    let (tmp, a, b) = dirs();
    let one = tmp.path().join("one");
    let two = tmp.path().join("two");
    std::fs::create_dir_all(&one).unwrap();
    std::fs::create_dir_all(&two).unwrap();
    let (window, ws) = open(cx, &a, &b);
    let volume = |name: &str, mount: &PathBuf| oryn_core::stats::Volume {
        name: name.into(),
        mount: mount.clone(),
        total: 100,
        free: 40,
        removable: false,
        network: false,
    };
    let volumes = vec![volume("One", &one), volume("Two", &two)];
    cx.update(|cx| ws.update(cx, |w, cx| w.set_volumes_for_test(volumes, cx)));
    click(cx, window, "drive-1");
    assert_eq!(pane_path(cx, &ws, 0), two);
}

#[gpui_kit::test]
pub(crate) fn sidebar_shows_the_system_drive_without_volumes(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, _ws) = open(cx, &a, &b);
    let _ = bounds_of(cx, window, "system-drive");
}

#[gpui_kit::test]
pub(crate) fn a_text_file_inside_an_archive_is_not_editable(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    make_zip(&a.join("bundle.zip"));
    let (window, ws) = open(cx, &a, &b);
    double_click(cx, window, "row-bundle.zip");
    cursor_to(cx, &ws, "top.txt");
    send(cx, window, crate::actions::QuickLook);
    frame(cx, window);
    assert_eq!(overlays(cx, &ws), ["quick"]);
    assert!(
        VisualTestContext::from_window(window, cx)
            .debug_bounds("qv-edit")
            .is_none()
    );
}

pub(crate) struct HomeGuard {
    old: Option<std::ffi::OsString>,
    _dir: tempfile::TempDir,
}

impl HomeGuard {
    pub(crate) fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let old = std::env::var_os("HOME");
        unsafe { std::env::set_var("HOME", dir.path()) };
        Self { old, _dir: dir }
    }
}

impl Drop for HomeGuard {
    fn drop(&mut self) {
        unsafe {
            match &self.old {
                Some(home) => std::env::set_var("HOME", home),
                None => std::env::remove_var("HOME"),
            }
        }
    }
}

pub(crate) struct TestServer {
    child: std::process::Child,
    pub(crate) profile: oryn_core::services::remote::profile::RemoteProfile,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) fn keygen(dir: &Path, name: &str) -> PathBuf {
    let key = dir.join(name);
    let ok = std::process::Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&key)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    key
}

pub(crate) fn host_fingerprint(host_pub: &Path) -> String {
    let out = std::process::Command::new("ssh-keygen")
        .arg("-lf")
        .arg(host_pub)
        .args(["-E", "sha256"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .find_map(|t| t.strip_prefix("SHA256:"))
        .unwrap()
        .to_string()
}

pub(crate) fn test_server(dir: &Path) -> Option<TestServer> {
    use oryn_core::services::remote::profile::{AuthMethod, RemoteProfile};
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};
    let sshd = Path::new("/usr/sbin/sshd");
    if !sshd.exists()
        || std::process::Command::new("ssh-keygen")
            .arg("-V")
            .output()
            .is_err()
    {
        eprintln!("skipped: sshd or ssh-keygen is not available on this machine");
        return None;
    }
    let host = keygen(dir, "host");
    let user = keygen(dir, "user");
    std::fs::copy(dir.join("user.pub"), dir.join("auth")).unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let config = dir.join("sshd_config");
    std::fs::write(
        &config,
        format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nPidFile {}\nAuthorizedKeysFile {}\nStrictModes no\nUsePAM no\nPasswordAuthentication no\nSubsystem sftp internal-sftp\n",
            host.display(),
            dir.join("pid").display(),
            dir.join("auth").display(),
        ),
    )
    .unwrap();
    let child = std::process::Command::new(sshd)
        .arg("-D")
        .arg("-f")
        .arg(&config)
        .arg("-E")
        .arg(dir.join("sshd.log"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut server = TestServer {
        child,
        profile: RemoteProfile::default(),
    };
    let started = Instant::now();
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        let exited = server.child.try_wait().ok().flatten().is_some();
        if exited || started.elapsed() > Duration::from_secs(5) {
            eprintln!("skipped: sshd did not start within 5 seconds");
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let username = String::from_utf8_lossy(
        &std::process::Command::new("id")
            .arg("-un")
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_string();
    server.profile = RemoteProfile {
        id: "ui-server".into(),
        name: "Test server".into(),
        host: "127.0.0.1".into(),
        port,
        username,
        auth_type: AuthMethod::Key,
        key_path: Some(user.to_string_lossy().into_owned()),
        expected_fingerprint: Some(format!(
            "SHA256:{}",
            host_fingerprint(&dir.join("host.pub"))
        )),
        ..RemoteProfile::default()
    };
    Some(server)
}

const SERVER_BETWEEN_COPY: &str = "Copying between server folders is not supported yet.";
const SERVER_NO_CHANGES: &str =
    "This is a server folder. You can copy and move to and from it, but not change it here yet.";

pub(crate) fn notice_of(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
    side: usize,
) -> Option<String> {
    cx.update(|cx| {
        ws.read(cx)
            .pane_at(side)
            .read(cx)
            .notice
            .as_deref()
            .map(str::to_string)
    })
}

pub(crate) fn bookmarks(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
) -> Vec<oryn_core::bookmarks::Bookmark> {
    cx.update(|cx| ws.read(cx).bookmark_list())
}

pub(crate) fn saved_bookmarks() -> oryn_core::bookmarks::Bookmarks {
    oryn_core::bookmarks::Bookmarks::load_from(&data_dir().join("bookmarks.json"))
}

pub(crate) fn cursor_name(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> String {
    cx.update(|cx| {
        let pane = ws.read(cx).pane_at(0);
        let pane = pane.read(cx);
        pane.row_at_cursor()
            .map(|r| r.name.to_string())
            .unwrap_or_default()
    })
}

pub(crate) fn pane_notice(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Option<String> {
    cx.update(|cx| {
        ws.read(cx)
            .pane_at(0)
            .read(cx)
            .notice
            .as_deref()
            .map(str::to_string)
    })
}

pub(crate) fn navigate_pane(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
    side: usize,
    path: PathBuf,
) {
    cx.update(|cx| {
        ws.read(cx)
            .pane_at(side)
            .update(cx, |p, cx| p.navigate(path, cx));
    });
    settle(cx, ws, side);
}

fn settle(cx: &mut TestAppContext, ws: &Entity<Workspace>, side: usize) {
    for _ in 0..1000 {
        cx.run_until_parked();
        if !cx.update(|cx| ws.read(cx).pane_at(side).read(cx).is_loading()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the folder never finished loading");
}

#[gpui_kit::test]
pub(crate) fn a_server_folder_browses_and_copies_out_with_f5(cx: &mut TestAppContext) {
    let _serial = serial();
    let _home = HomeGuard::new();
    let (_tmp, a, b) = dirs();
    let Some(server) = test_server(_tmp.path()) else {
        return;
    };
    let served = a.join("served");
    std::fs::create_dir_all(served.join("docs")).unwrap();
    std::fs::write(served.join("hello.txt"), "hello server").unwrap();
    std::fs::write(served.join("docs/inner.txt"), "inner bytes").unwrap();
    let id = server.profile.id.clone();
    let session =
        oryn_core::services::remote::session::RemoteSession::connect(&server.profile).unwrap();
    oryn_core::services::remote::mount::mount(
        &id,
        &server.profile.name,
        std::sync::Arc::new(parking_lot::Mutex::new(session)),
    );

    let (window, ws) = open(cx, &a, &b);
    let folder = oryn_core::services::remote::mount::remote_path(&id, &served.to_string_lossy());
    #[cfg(unix)]
    std::os::unix::fs::symlink("docs", served.join("dirlink")).unwrap();
    navigate_pane(cx, &ws, 0, folder.clone());
    assert_eq!(pane_path(cx, &ws, 0), folder);
    #[cfg(unix)]
    assert_eq!(row_names(cx, &ws), vec!["dirlink", "docs", "hello.txt"]);
    #[cfg(unix)]
    {
        cursor_to(cx, &ws, "dirlink");
        send(cx, window, crate::actions::OpenEntry);
        assert_eq!(
            pane_path(cx, &ws, 0),
            oryn_core::services::remote::mount::remote_path(
                &id,
                &served.join("dirlink").to_string_lossy()
            )
        );
        assert_eq!(row_names(cx, &ws), vec!["inner.txt"]);
        send(cx, window, crate::actions::GoParent);
        assert_eq!(pane_path(cx, &ws, 0), folder);
    }
    assert!(cx.update(|cx| ws.read(cx).pane_at(0).read(cx).parent_path().is_some()));
    cursor_to(cx, &ws, "docs");
    #[cfg(unix)]
    {
        cx.update(|cx| {
            ws.read(cx)
                .pane_at(0)
                .update(cx, |p, cx| p.set_view(ViewMode::Columns, cx));
        });
        settle(cx, &ws, 0);
        let inner = oryn_core::services::remote::mount::remote_path(
            &id,
            &served.join("docs/inner.txt").to_string_lossy(),
        );
        assert!(cx.update(|cx| ws.read(cx).pane_at(0).read(cx).is_file_path(&inner)));
        cx.update(|cx| {
            ws.read(cx)
                .pane_at(0)
                .update(cx, |p, cx| p.set_view(ViewMode::List, cx));
        });
    }
    send(cx, window, crate::actions::OpenEntry);
    assert_eq!(
        pane_path(cx, &ws, 0),
        oryn_core::services::remote::mount::remote_path(
            &id,
            &served.join("docs").to_string_lossy()
        )
    );
    assert_eq!(row_names(cx, &ws), vec!["inner.txt"]);
    send(cx, window, crate::actions::GoParent);
    assert_eq!(pane_path(cx, &ws, 0), folder);

    cursor_to(cx, &ws, "hello.txt");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(
        std::fs::read_to_string(b.join("hello.txt")).unwrap(),
        "hello server"
    );

    cursor_to(cx, &ws, "docs");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(
        std::fs::read_to_string(b.join("docs/inner.txt")).unwrap(),
        "inner bytes"
    );

    cursor_to(cx, &ws, "hello.txt");
    send(cx, window, crate::actions::DeleteItems);
    let notice = cx.update(|cx| ws.read(cx).pane_at(0).read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some(SERVER_NO_CHANGES));
    assert!(served.join("hello.txt").exists());

    send(cx, window, crate::actions::MoveToOther);
    assert_eq!(dialog_kind_of(cx, &ws), Some("transfer"));
    send(cx, window, crate::actions::CancelPrompt);
    send(cx, window, crate::actions::RenameItem);
    assert_eq!(notice_of(cx, &ws, 0).as_deref(), Some(SERVER_NO_CHANGES));

    navigate_pane(cx, &ws, 1, b.clone());
    navigate_pane(cx, &ws, 0, folder.clone());
    cursor_to(cx, &ws, "hello.txt");
    send(cx, window, crate::actions::OpenWith);
    assert_eq!(cx.update(|cx| ws.read(cx).dialog_kind()), Some("open-with"));
    send(cx, window, crate::actions::CancelPrompt);
    navigate_pane(
        cx,
        &ws,
        0,
        oryn_core::services::remote::mount::remote_path(&id, "/"),
    );
    let (title, can_go_up) = cx.update(|cx| {
        let pane = ws.read(cx).pane_at(0);
        let pane = pane.read(cx);
        (pane.title().to_string(), pane.parent_path().is_some())
    });
    assert_eq!(title, "Test server");
    assert!(!can_go_up);
    navigate_pane(cx, &ws, 0, folder.clone());
    oryn_core::services::remote::mount::unmount(&id);
    send(cx, window, crate::actions::RefreshPanes);
    let error = cx.update(|cx| ws.read(cx).pane_at(0).read(cx).error.clone());
    assert!(
        error
            .as_deref()
            .unwrap_or_default()
            .contains("connection to this server was closed")
    );
}

#[gpui_kit::test]
pub(crate) fn a_bookmark_opens_its_folder_and_selects_its_item(cx: &mut TestAppContext) {
    let _serial = serial();
    show_every_section_and_button();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir(a.join("projects")).unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::AddBookmark);
    assert_eq!(
        cx.update(|cx| ws.read(cx).dialog_kind()),
        Some("add-bookmark")
    );
    assert_eq!(dialog_text(cx, &ws), "notes.txt");
    type_into_dialog(cx, window, &ws, "Notes");
    click(cx, window, "dialog-Add");
    assert!(!overlays(cx, &ws).contains(&"dialog"));
    assert_eq!(bookmarks(cx, &ws)[0].target(), a.join("notes.txt"));
    assert_eq!(saved_bookmarks().list, bookmarks(cx, &ws));

    double_click(cx, window, "row-projects");
    assert_eq!(pane_path(cx, &ws, 0), a.join("projects"));
    click(cx, window, "bookmark-0");
    assert_eq!(pane_path(cx, &ws, 0), a);
    assert_eq!(cursor_name(cx, &ws), "notes.txt");
}

#[gpui_kit::test]
pub(crate) fn bookmarks_are_renamed_and_removed_from_their_rows(cx: &mut TestAppContext) {
    let _serial = serial();
    show_every_section_and_button();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::AddBookmark);
    assert_eq!(dialog_text(cx, &ws), "a");
    type_into_dialog(cx, window, &ws, "Home");
    click(cx, window, "dialog-Add");

    click(cx, window, "bookmark-rename-0");
    assert_eq!(
        cx.update(|cx| ws.read(cx).dialog_kind()),
        Some("rename-bookmark")
    );
    assert_eq!(dialog_text(cx, &ws), "Home");
    type_into_dialog(cx, window, &ws, "Desk");
    click(cx, window, "dialog-Rename");
    assert_eq!(bookmarks(cx, &ws)[0].name, "Desk");
    assert_eq!(saved_bookmarks().list[0].name, "Desk");

    click(cx, window, "bookmark-remove-0");
    assert!(bookmarks(cx, &ws).is_empty());
    assert!(saved_bookmarks().list.is_empty());
}

#[gpui_kit::test]
pub(crate) fn a_bookmark_whose_folder_is_gone_reports_it_and_stays_put(cx: &mut TestAppContext) {
    let _serial = serial();
    show_every_section_and_button();
    let (_tmp, a, b) = dirs();
    let gone = a.join("gone");
    std::fs::create_dir(&gone).unwrap();
    let (window, ws) = open(cx, &a, &b);
    double_click(cx, window, "row-gone");
    assert_eq!(pane_path(cx, &ws, 0), gone);
    send(cx, window, crate::actions::AddBookmark);
    click(cx, window, "dialog-Add");
    send(cx, window, crate::actions::GoParent);
    assert_eq!(pane_path(cx, &ws, 0), a);
    std::fs::remove_dir(&gone).unwrap();

    click(cx, window, "bookmark-0");
    assert_eq!(pane_path(cx, &ws, 0), a);
    assert_eq!(
        pane_notice(cx, &ws),
        Some("The folder for \u{201c}gone\u{201d} is gone.".to_string())
    );
}

#[gpui_kit::test]
pub(crate) fn a_duplicate_bookmark_name_keeps_the_dialog_open(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::AddBookmark);
    type_into_dialog(cx, window, &ws, "Home");
    click(cx, window, "dialog-Add");

    send(cx, window, crate::actions::AddBookmark);
    type_into_dialog(cx, window, &ws, "home");
    click(cx, window, "dialog-Add");
    assert!(overlays(cx, &ws).contains(&"dialog"));
    assert_eq!(
        dialog_error(cx, &ws),
        Some("A bookmark named \u{201c}home\u{201d} already exists.".to_string())
    );
    assert_eq!(bookmarks(cx, &ws).len(), 1);
}

#[gpui_kit::test]
pub(crate) fn a_local_item_uploads_and_moves_into_a_server_folder(cx: &mut TestAppContext) {
    let _serial = serial();
    let _home = HomeGuard::new();
    let (_tmp, a, b) = dirs();
    let Some(server) = test_server(_tmp.path()) else {
        return;
    };
    let served = _tmp.path().join("served");
    std::fs::create_dir_all(served.join("sub")).unwrap();
    std::fs::write(served.join("hello.txt"), "hello server").unwrap();
    std::fs::write(served.join("clash.txt"), "server copy").unwrap();
    std::fs::write(a.join("up.txt"), "up bytes").unwrap();
    std::fs::write(a.join("move.txt"), "moved up").unwrap();
    std::fs::write(a.join("clash.txt"), "local copy").unwrap();
    std::fs::create_dir_all(a.join("folder/inner")).unwrap();
    std::fs::write(a.join("folder/inner/deep.txt"), "deep up").unwrap();
    let id = server.profile.id.clone();
    let session =
        oryn_core::services::remote::session::RemoteSession::connect(&server.profile).unwrap();
    oryn_core::services::remote::mount::mount(
        &id,
        &server.profile.name,
        std::sync::Arc::new(parking_lot::Mutex::new(session)),
    );
    let folder = oryn_core::services::remote::mount::remote_path(&id, &served.to_string_lossy());

    let (window, ws) = open(cx, &a, &b);
    navigate_pane(cx, &ws, 1, folder.clone());
    cursor_to(cx, &ws, "up.txt");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(
        std::fs::read_to_string(served.join("up.txt")).unwrap(),
        "up bytes"
    );
    assert!(a.join("up.txt").exists());

    cursor_to(cx, &ws, "folder");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(
        std::fs::read_to_string(served.join("folder/inner/deep.txt")).unwrap(),
        "deep up"
    );

    cursor_to(cx, &ws, "move.txt");
    send(cx, window, crate::actions::MoveToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(
        std::fs::read_to_string(served.join("move.txt")).unwrap(),
        "moved up"
    );
    assert!(!a.join("move.txt").exists());

    cursor_to(cx, &ws, "clash.txt");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(dialog_kind_of(cx, &ws), Some("transfer"));
    click(cx, window, "dialog-Keep existing");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(served.join("clash.txt")).unwrap(),
        "server copy"
    );
    assert!(a.join("clash.txt").exists());

    navigate_pane(cx, &ws, 0, b.clone());
    send(cx, window, crate::actions::SwitchPane);
    cursor_in(cx, &ws, 1, "hello.txt");
    send(cx, window, crate::actions::MoveToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(
        std::fs::read_to_string(b.join("hello.txt")).unwrap(),
        "hello server"
    );
    assert!(!served.join("hello.txt").exists());

    cursor_in(cx, &ws, 1, "clash.txt");
    send(cx, window, crate::actions::RenameItem);
    assert_eq!(notice_of(cx, &ws, 1).as_deref(), Some(SERVER_NO_CHANGES));
    send(cx, window, crate::actions::DeleteItems);
    assert_eq!(notice_of(cx, &ws, 1).as_deref(), Some(SERVER_NO_CHANGES));
    assert!(served.join("clash.txt").exists());

    navigate_pane(
        cx,
        &ws,
        0,
        oryn_core::services::remote::mount::remote_path(&id, &served.join("sub").to_string_lossy()),
    );
    cursor_in(cx, &ws, 1, "sub");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(notice_of(cx, &ws, 1).as_deref(), Some(SERVER_BETWEEN_COPY));
    assert!(!served.join("sub/sub").exists());
    oryn_core::services::remote::mount::unmount(&id);
}

#[gpui_kit::test]
pub(crate) fn pasting_local_items_into_a_server_folder_uploads_them(cx: &mut TestAppContext) {
    let _serial = serial();
    let _home = HomeGuard::new();
    let (_tmp, a, b) = dirs();
    let Some(server) = test_server(_tmp.path()) else {
        return;
    };
    let served = _tmp.path().join("served");
    std::fs::create_dir_all(&served).unwrap();
    std::fs::write(a.join("copied.txt"), "copied bytes").unwrap();
    std::fs::write(a.join("cut.txt"), "cut bytes").unwrap();
    let id = server.profile.id.clone();
    let session =
        oryn_core::services::remote::session::RemoteSession::connect(&server.profile).unwrap();
    oryn_core::services::remote::mount::mount(
        &id,
        &server.profile.name,
        std::sync::Arc::new(parking_lot::Mutex::new(session)),
    );
    let folder = oryn_core::services::remote::mount::remote_path(&id, &served.to_string_lossy());

    let (window, ws) = open(cx, &a, &b);
    navigate_pane(cx, &ws, 1, folder.clone());
    cursor_to(cx, &ws, "copied.txt");
    send(cx, window, crate::actions::CopyItems);
    send(cx, window, crate::actions::SwitchPane);
    send(cx, window, crate::actions::PasteItems);
    assert_eq!(
        std::fs::read_to_string(served.join("copied.txt")).unwrap(),
        "copied bytes"
    );
    assert!(a.join("copied.txt").exists());

    send(cx, window, crate::actions::SwitchPane);
    cursor_to(cx, &ws, "cut.txt");
    send(cx, window, crate::actions::CutItems);
    send(cx, window, crate::actions::SwitchPane);
    send(cx, window, crate::actions::PasteItems);
    assert_eq!(
        std::fs::read_to_string(served.join("cut.txt")).unwrap(),
        "cut bytes"
    );
    assert!(!a.join("cut.txt").exists());

    cursor_in(cx, &ws, 1, "copied.txt");
    send(cx, window, crate::actions::CopyItems);
    send(cx, window, crate::actions::PasteItems);
    assert_eq!(notice_of(cx, &ws, 1).as_deref(), Some(SERVER_NO_CHANGES));
    oryn_core::services::remote::mount::unmount(&id);
}

fn solid_png(path: &std::path::Path, w: u32, h: u32, rgb: [u8; 3]) {
    image::RgbaImage::from_pixel(w, h, image::Rgba([rgb[0], rgb[1], rgb[2], 255]))
        .save(path)
        .unwrap();
}

fn thumb_pixel(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
    path: &std::path::Path,
) -> Option<[u8; 4]> {
    cx.update(|cx| ws.read(cx).pane_at(0).read(cx).thumb_pixel(path))
}

fn grid_thumb_key(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
    path: &std::path::Path,
) -> oryn_core::thumbs::Key {
    let name = path.file_name().unwrap().to_string_lossy().to_string();
    let row = cx.update(|cx| {
        let pane = ws.read(cx).pane_at(0);
        let pane = pane.read(cx);
        pane.rows
            .iter()
            .find(|r| r.name.as_ref() == name)
            .cloned()
            .unwrap()
    });
    oryn_core::thumbs::Key {
        path: path.to_path_buf(),
        len: row.size.unwrap(),
        mtime_ms: row.mtime_ms,
        edge: crate::thumbs::grid_edge(oryn_core::folder_views::DEFAULT_ICON),
    }
}

#[gpui_kit::test]
fn grid_thumbnails_arrive_from_disk_cache_and_refresh_on_change(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let red = a.join("red.png");
    let blue = a.join("blue.png");
    solid_png(&red, 800, 600, [255, 0, 0]);
    solid_png(&blue, 640, 480, [0, 0, 255]);
    let tiny = a.join("tiny.png");
    solid_png(&tiny, 16, 16, [0, 255, 255]);
    let broken = a.join("broken.png");
    std::fs::write(&broken, b"not a picture").unwrap();
    let cache = oryn_core::thumbs::dir_under(data_dir());
    let cache_store = oryn_core::thumbs::Cache::new(&cache, oryn_core::thumbs::CAP_BYTES);

    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ViewGrid);
    frame(cx, window);
    cx.run_until_parked();
    frame(cx, window);
    assert_eq!(thumb_pixel(cx, &ws, &red), Some([255, 0, 0, 255]));
    assert_eq!(thumb_pixel(cx, &ws, &blue), Some([0, 0, 255, 255]));
    assert_eq!(thumb_pixel(cx, &ws, &tiny), Some([0, 255, 255, 255]));
    assert_eq!(thumb_pixel(cx, &ws, &broken), None);
    let red_key = grid_thumb_key(cx, &ws, &red);
    assert!(cache_store.path_of(&red_key).exists());
    assert!(
        cache_store
            .path_of(&grid_thumb_key(cx, &ws, &blue))
            .exists()
    );

    solid_png(&cache_store.path_of(&red_key), 4, 4, [0, 255, 0]);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ViewGrid);
    frame(cx, window);
    cx.run_until_parked();
    frame(cx, window);
    assert_eq!(thumb_pixel(cx, &ws, &red), Some([0, 255, 0, 255]));

    solid_png(&red, 300, 200, [255, 255, 0]);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ViewGrid);
    frame(cx, window);
    cx.run_until_parked();
    frame(cx, window);
    assert_eq!(thumb_pixel(cx, &ws, &red), Some([255, 255, 0, 255]));
    let new_key = grid_thumb_key(cx, &ws, &red);
    assert_ne!(new_key, red_key);
    assert!(cache_store.path_of(&new_key).exists());
}

fn undo_notice(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Option<String> {
    notice_of(cx, ws, 0)
}

fn dispatch_now(cx: &mut TestAppContext, window: AnyWindowHandle, action: impl Action) {
    cx.update_window(window, |_, w, cx| {
        w.dispatch_action(Box::new(action), cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn undo_and_redo_wait_while_a_job_runs(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::CopyToOther);
    dispatch_now(cx, window, crate::actions::ConfirmPrompt);
    dispatch_now(cx, window, crate::actions::Undo);
    assert_eq!(
        undo_notice(cx, &ws).as_deref(),
        Some("Wait for the current operation to finish.")
    );
    dispatch_now(cx, window, crate::actions::Redo);
    assert_eq!(
        undo_notice(cx, &ws).as_deref(),
        Some("Wait for the current operation to finish.")
    );
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(b.join("notes.txt")).unwrap(),
        "hello"
    );
}

#[gpui_kit::test]
fn a_duplicate_is_undone_and_redone(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::DuplicateItems);
    assert!(a.join("notes - Copy.txt").is_file());
    assert_eq!(
        cx.update(|cx| ws.read(cx).undo_label().map(str::to_string))
            .as_deref(),
        Some("Copy of 1 item")
    );
    send(cx, window, crate::actions::Undo);
    assert!(!a.join("notes - Copy.txt").exists());
    send(cx, window, crate::actions::Redo);
    assert_eq!(
        std::fs::read_to_string(a.join("notes - Copy.txt")).unwrap(),
        "hello"
    );
}

fn set_palette_query(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    ws: &Entity<Workspace>,
    text: &str,
) {
    let input = cx.update(|cx| ws.read(cx).palette_input()).unwrap();
    cx.update_window(window, |_, w, cx| {
        input.update(cx, |s, cx| s.set_value(text.to_string(), w, cx))
    })
    .unwrap();
}

#[gpui_kit::test]
fn undo_and_redo_run_from_the_command_palette(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::RenameItem);
    type_into_dialog(cx, window, &ws, "renamed.txt");
    click(cx, window, "dialog-Rename");
    cx.run_until_parked();

    send(cx, window, crate::actions::OpenPalette);
    frame(cx, window);
    set_palette_query(cx, window, &ws, "redo");
    frame(cx, window);
    set_palette_query(cx, window, &ws, "undo");
    frame(cx, window);
    cx.update_window(window, |_, w, cx| {
        ws.update(cx, |ws, cx| ws.run_palette_for_test(w, cx))
    })
    .unwrap();
    cx.run_until_parked();
    assert!(a.join("notes.txt").is_file());
    assert!(!a.join("renamed.txt").exists());

    send(cx, window, crate::actions::OpenPalette);
    set_palette_query(cx, window, &ws, "redo");
    cx.update_window(window, |_, w, cx| {
        ws.update(cx, |ws, cx| ws.run_palette_for_test(w, cx))
    })
    .unwrap();
    cx.run_until_parked();
    assert!(a.join("renamed.txt").is_file());
}

#[gpui_kit::test]
fn undo_with_nothing_to_undo_says_so(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::Undo);
    assert_eq!(undo_notice(cx, &ws).as_deref(), Some("Nothing to undo."));
    assert!(a.join("notes.txt").is_file());
}

#[gpui_kit::test]
fn rename_is_undone_and_redone_on_the_file_system(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::RenameItem);
    type_into_dialog(cx, window, &ws, "renamed.txt");
    click(cx, window, "dialog-Rename");
    cx.run_until_parked();
    assert!(a.join("renamed.txt").is_file());
    assert!(!a.join("notes.txt").exists());
    assert_eq!(
        cx.update(|cx| ws.read(cx).undo_label().map(str::to_string))
            .as_deref(),
        Some("Rename \"notes.txt\"")
    );

    send(cx, window, crate::actions::Undo);
    assert_eq!(
        std::fs::read_to_string(a.join("notes.txt")).unwrap(),
        "hello"
    );
    assert!(!a.join("renamed.txt").exists());
    assert_eq!(
        undo_notice(cx, &ws).as_deref(),
        Some("Undid Rename \"notes.txt\".")
    );

    send(cx, window, crate::actions::Redo);
    assert!(a.join("renamed.txt").is_file());
    assert!(!a.join("notes.txt").exists());
    assert_eq!(
        cx.update(|cx| ws.read(cx).redo_label().map(str::to_string)),
        None
    );
}

#[gpui_kit::test]
fn a_move_of_thirty_files_comes_back_in_one_undo(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    for i in 0..29 {
        std::fs::write(a.join(format!("f{i}.txt")), format!("{i}")).unwrap();
    }
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::MarkAll);
    send(cx, window, crate::actions::MoveToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    cx.run_until_parked();
    assert_eq!(std::fs::read_dir(&a).unwrap().count(), 0);
    assert_eq!(std::fs::read_dir(&b).unwrap().count(), 30);

    send(cx, window, crate::actions::Undo);
    assert_eq!(std::fs::read_dir(&a).unwrap().count(), 30);
    assert_eq!(std::fs::read_dir(&b).unwrap().count(), 0);
    assert_eq!(std::fs::read_to_string(a.join("f7.txt")).unwrap(), "7");
    assert_eq!(
        undo_notice(cx, &ws).as_deref(),
        Some("Undid Move of 30 items.")
    );

    send(cx, window, crate::actions::Redo);
    assert_eq!(std::fs::read_dir(&a).unwrap().count(), 0);
    assert_eq!(std::fs::read_dir(&b).unwrap().count(), 30);
}

#[gpui_kit::test]
fn copy_is_undone_by_removing_the_copies_and_redone_again(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(b.join("notes.txt")).unwrap(),
        "hello"
    );

    send(cx, window, crate::actions::Undo);
    assert!(!b.join("notes.txt").exists());
    assert!(a.join("notes.txt").is_file());

    send(cx, window, crate::actions::Redo);
    assert_eq!(
        std::fs::read_to_string(b.join("notes.txt")).unwrap(),
        "hello"
    );
    assert!(a.join("notes.txt").is_file());
}

#[gpui_kit::test]
fn a_new_folder_and_a_new_file_are_undone_and_redone(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::NewFolder);
    type_into_dialog(cx, window, &ws, "made");
    click(cx, window, "dialog-Create");
    cx.run_until_parked();
    assert!(a.join("made").is_dir());

    send(cx, window, crate::actions::Undo);
    assert!(!a.join("made").exists());
    send(cx, window, crate::actions::Redo);
    assert!(a.join("made").is_dir());

    send(cx, window, crate::actions::NewFile);
    type_into_dialog(cx, window, &ws, "made.txt");
    click(cx, window, "dialog-Create");
    cx.run_until_parked();
    assert!(a.join("made.txt").is_file());

    send(cx, window, crate::actions::Undo);
    assert!(!a.join("made.txt").exists());
    assert_eq!(
        undo_notice(cx, &ws).as_deref(),
        Some("Undid New file \"made.txt\".")
    );
    send(cx, window, crate::actions::Redo);
    assert!(a.join("made.txt").is_file());
}

#[gpui_kit::test]
fn an_edited_file_blocks_undo_and_nothing_changes(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::RenameItem);
    type_into_dialog(cx, window, &ws, "renamed.txt");
    click(cx, window, "dialog-Rename");
    cx.run_until_parked();

    std::fs::write(a.join("renamed.txt"), "edited by hand").unwrap();
    send(cx, window, crate::actions::Undo);
    let notice = undo_notice(cx, &ws).unwrap();
    assert!(notice.contains("changed"), "{notice}");
    assert_eq!(
        std::fs::read_to_string(a.join("renamed.txt")).unwrap(),
        "edited by hand"
    );
    assert!(!a.join("notes.txt").exists());
    assert_eq!(
        cx.update(|cx| ws.read(cx).undo_label().map(str::to_string))
            .as_deref(),
        Some("Rename \"notes.txt\"")
    );
}

#[gpui_kit::test]
fn a_taken_name_blocks_undo_and_nothing_changes(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::RenameItem);
    type_into_dialog(cx, window, &ws, "renamed.txt");
    click(cx, window, "dialog-Rename");
    cx.run_until_parked();

    std::fs::write(a.join("notes.txt"), "someone new").unwrap();
    send(cx, window, crate::actions::Undo);
    let notice = undo_notice(cx, &ws).unwrap();
    assert!(notice.contains("in the way"), "{notice}");
    assert_eq!(
        std::fs::read_to_string(a.join("notes.txt")).unwrap(),
        "someone new"
    );
    assert_eq!(
        std::fs::read_to_string(a.join("renamed.txt")).unwrap(),
        "hello"
    );
}

#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn a_move_to_trash_is_undone_and_redone(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::DeleteItems);
    send(cx, window, crate::actions::ConfirmPrompt);
    cx.run_until_parked();
    assert!(!a.join("notes.txt").exists());

    send(cx, window, crate::actions::Undo);
    assert_eq!(
        std::fs::read_to_string(a.join("notes.txt")).unwrap(),
        "hello"
    );

    send(cx, window, crate::actions::Redo);
    assert!(!a.join("notes.txt").exists());

    send(cx, window, crate::actions::Undo);
    assert_eq!(
        std::fs::read_to_string(a.join("notes.txt")).unwrap(),
        "hello"
    );
}

mod archive_paths;
mod batch_safe;
mod batch_undo;
mod extra_data;
mod keep_never_replaces;
mod tags;
mod tags_follow;

mod file_history;

mod git;

mod sftp;

mod stats;

mod quick_view;

mod long_menus;

mod sync;
mod trash;
fn run_command(cx: &mut TestAppContext, window: AnyWindowHandle, label: &str) {
    let make = crate::workspace::palette::COMMANDS
        .iter()
        .find(|c| c.1 == label)
        .unwrap_or_else(|| panic!("no palette command called {label}"))
        .3;
    cx.update_window(window, |_, w, cx| w.dispatch_action(make(), cx))
        .unwrap();
    cx.run_until_parked();
}

fn folder_view(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
    side: usize,
) -> (ViewMode, SortOrder) {
    cx.update(|cx| {
        let pane = ws.read(cx).pane_at(side);
        let p = pane.read(cx);
        (p.view, p.order)
    })
}

fn sort_in(cx: &mut TestAppContext, ws: &Entity<Workspace>, side: usize, field: SortField) {
    cx.update(|cx| {
        ws.read(cx)
            .pane_at(side)
            .update(cx, |p, cx| p.sort_by(field, cx));
    });
}

#[gpui_kit::test]
fn each_folder_keeps_its_own_view_and_sort_across_panes_and_a_restart(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let photos = a.join("photos");
    let code = b.join("code");
    std::fs::create_dir_all(photos.join("sub")).unwrap();
    std::fs::create_dir_all(&code).unwrap();
    let grid_by_date = (
        ViewMode::Grid,
        SortOrder {
            field: SortField::Date,
            ascending: false,
        },
    );
    let list_by_name_desc = (
        ViewMode::List,
        SortOrder {
            field: SortField::Name,
            ascending: false,
        },
    );
    let defaults = (ViewMode::List, SortOrder::default());

    let (window, ws) = open(cx, &photos, &code);
    settle(cx, &ws, 0);
    settle(cx, &ws, 1);

    send(cx, window, crate::actions::ViewGrid);
    sort_in(cx, &ws, 0, SortField::Date);
    sort_in(cx, &ws, 0, SortField::Date);
    assert_eq!(folder_view(cx, &ws, 0), grid_by_date);

    cx.update(|cx| {
        ws.read(cx)
            .pane_at(0)
            .update(cx, |p, cx| p.load(photos.clone(), None, cx));
    });
    settle(cx, &ws, 0);
    assert_eq!(folder_view(cx, &ws, 0), grid_by_date);

    send(cx, window, crate::actions::SwitchPane);
    sort_in(cx, &ws, 1, SortField::Name);
    assert_eq!(folder_view(cx, &ws, 1), list_by_name_desc);
    assert_eq!(folder_view(cx, &ws, 0), grid_by_date);

    navigate_pane(cx, &ws, 1, photos.clone());
    assert_eq!(folder_view(cx, &ws, 1), grid_by_date);
    navigate_pane(cx, &ws, 1, code.clone());
    assert_eq!(folder_view(cx, &ws, 1), list_by_name_desc);

    navigate_pane(cx, &ws, 1, photos.join("sub"));
    assert_eq!(folder_view(cx, &ws, 1), defaults);

    let (window, ws) = open(cx, &photos, &code);
    settle(cx, &ws, 0);
    settle(cx, &ws, 1);
    assert_eq!(folder_view(cx, &ws, 0), grid_by_date);
    assert_eq!(folder_view(cx, &ws, 1), list_by_name_desc);

    run_command(cx, window, "Reset View for This Folder");
    assert_eq!(folder_view(cx, &ws, 0), defaults);
    assert_eq!(folder_view(cx, &ws, 1), list_by_name_desc);

    navigate_pane(cx, &ws, 0, code.clone());
    navigate_pane(cx, &ws, 0, photos.clone());
    assert_eq!(folder_view(cx, &ws, 0), defaults);

    let (_window, ws) = open(cx, &photos, &code);
    settle(cx, &ws, 0);
    settle(cx, &ws, 1);
    assert_eq!(folder_view(cx, &ws, 0), defaults);
    assert_eq!(folder_view(cx, &ws, 1), list_by_name_desc);
}

fn instant_tree(a: &Path) {
    for d in 0..30 {
        let dir = a.join(format!("dir{d:02}"));
        std::fs::create_dir_all(&dir).unwrap();
        for f in 0..100 {
            std::fs::write(dir.join(format!("file{f:03}.txt")), "x").unwrap();
        }
    }
    std::fs::create_dir_all(a.join("dir05/deep")).unwrap();
    std::fs::write(a.join("dir05/deep/needle.rs"), "fn main() {}").unwrap();
}

fn wait_until(
    cx: &mut TestAppContext,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    for _ in 0..1000 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("never saw: {what}");
}

fn instant_ready(cx: &mut TestAppContext, ws: &Entity<Workspace>) {
    wait_until(cx, "the index to be built", |cx| {
        cx.update(|cx| matches!(ws.read(cx).instant_state(), Some((true, _, _))))
    });
}

fn instant_rows(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Vec<String> {
    cx.update(|cx| ws.read(cx).instant_rows())
}

fn type_search(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) {
    VisualTestContext::from_window(window, cx).simulate_input(text);
}

fn keys(cx: &mut TestAppContext, window: AnyWindowHandle, strokes: &str) {
    let mut v = VisualTestContext::from_window(window, cx);
    v.simulate_keystrokes(strokes);
    v.run_until_parked();
}

fn retype(cx: &mut TestAppContext, window: AnyWindowHandle, ws: &Entity<Workspace>, text: &str) {
    let len = cx.update(|cx| ws.read(cx).search_value(cx).chars().count());
    if len > 0 {
        keys(cx, window, &["backspace"; 64][..len].join(" "));
    }
    type_search(cx, window, text);
    cx.run_until_parked();
}

fn builds() -> usize {
    crate::workspace::instant_builds()
}

#[gpui_kit::test]
fn typing_narrows_instant_results_without_walking_again(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    instant_tree(&a);
    let (window, ws) = open(cx, &a, &b);
    let before = builds();
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "fi");
    instant_ready(cx, &ws);
    assert_eq!(instant_rows(cx, &ws).len(), 50);
    assert_eq!(builds(), before + 1);
    bounds_of(cx, window, "instant-results");
    bounds_of(cx, window, "instant-row-0");
    bounds_of(cx, window, "instant-row-49");

    type_search(cx, window, "le0");
    assert_eq!(instant_rows(cx, &ws).len(), 50);
    type_search(cx, window, "99.t");
    let narrowed = instant_rows(cx, &ws);
    assert_eq!(narrowed.len(), 30);
    assert!(narrowed.iter().all(|r| r.ends_with("file099.txt")));

    retype(cx, window, &ws, "needl");
    assert_eq!(instant_rows(cx, &ws), ["dir05/deep/needle.rs"]);
    type_search(cx, window, "zz");
    assert!(instant_rows(cx, &ws).is_empty());
    bounds_of(cx, window, "instant-empty");
    assert_eq!(builds(), before + 1);
}

#[gpui_kit::test]
fn the_dropdown_says_indexing_until_the_build_ends(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    instant_tree(&a);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::FocusSearch);
    cx.update_window(window, |_, w, cx| {
        ws.update(cx, |ws, cx| ws.type_for_test("file", w, cx))
    })
    .unwrap();
    assert_eq!(
        cx.update(|cx| ws.read(cx).instant_state()),
        Some((false, None, 0))
    );
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    let mut v = VisualTestContext::from_window(window, cx);
    assert!(v.debug_bounds("instant-indexing").is_some());
    cx.update(|cx| ws.update(cx, |ws, cx| ws.poll_instant_for_test(cx)));
    instant_ready(cx, &ws);
    frame(cx, window);
    assert_eq!(instant_rows(cx, &ws).len(), 50);
}

#[gpui_kit::test]
fn a_new_file_appears_once_the_watcher_sees_it(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    instant_tree(&a);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "fresh");
    instant_ready(cx, &ws);
    assert!(instant_rows(cx, &ws).is_empty());
    let before = builds();

    std::fs::write(a.join("dir07/fresh-start.txt"), "new").unwrap();
    wait_until(cx, "the new file in the dropdown", |cx| {
        cx.executor().advance_clock(Duration::from_millis(250));
        instant_rows(cx, &ws) == ["dir07/fresh-start.txt"]
    });

    std::fs::remove_file(a.join("dir07/fresh-start.txt")).unwrap();
    wait_until(cx, "the removed file to leave the dropdown", |cx| {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.poll_instant_for_test(cx)));
        instant_rows(cx, &ws).is_empty()
    });
    assert_eq!(builds(), before);
}

#[gpui_kit::test]
fn every_filter_narrows_the_dropdown(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir_all(a.join("pics")).unwrap();
    std::fs::write(a.join("pics/cat.png"), "p").unwrap();
    std::fs::write(a.join("Dog.PNG"), "p").unwrap();
    std::fs::write(a.join("cat.png.txt"), "p").unwrap();
    std::fs::write(a.join("big.bin"), vec![0u8; 4096]).unwrap();
    std::fs::write(a.join("old.log"), "o").unwrap();
    let old = std::time::UNIX_EPOCH + Duration::from_secs(1_262_304_000);
    std::fs::File::options()
        .write(true)
        .open(a.join("old.log"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "c");
    instant_ready(cx, &ws);

    let ask = |cx: &mut TestAppContext, text: &str| {
        retype(cx, window, &ws, text);
        instant_rows(cx, &ws)
    };
    assert_eq!(ask(cx, "ext:png"), ["Dog.PNG", "pics/cat.png"]);
    assert_eq!(ask(cx, "type:folder"), ["pics"]);
    assert_eq!(ask(cx, "'cat.png"), ["pics/cat.png"]);
    assert_eq!(ask(cx, "cat.png"), ["pics/cat.png", "cat.png.txt"]);
    assert_eq!(ask(cx, "size:>1kB"), ["big.bin"]);
    assert_eq!(ask(cx, "modified:<2015-01-01"), ["old.log"]);

    assert_eq!(ask(cx, "size:>10XB"), Vec::<String>::new());
    assert_eq!(
        cx.update(|cx| ws.read(cx).instant_state()),
        Some((
            true,
            Some("Size: Unknown size unit. Use B, kB, MB or GB.".to_string()),
            0
        ))
    );
    bounds_of(cx, window, "instant-error");
}

#[gpui_kit::test]
fn hidden_folders_stay_out_until_show_hidden_is_on(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir_all(a.join(".git")).unwrap();
    std::fs::write(a.join(".git/secret-ref"), "r").unwrap();
    std::fs::create_dir_all(a.join("node_modules/pkg")).unwrap();
    std::fs::write(a.join("node_modules/pkg/secret-lib.js"), "r").unwrap();
    std::fs::write(a.join("secret-plain.txt"), "r").unwrap();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ToggleHidden);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "secret");
    instant_ready(cx, &ws);
    assert_eq!(instant_rows(cx, &ws), ["secret-plain.txt"]);

    send(cx, window, crate::actions::ToggleHidden);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.poll_instant_for_test(cx)));
    instant_ready(cx, &ws);
    assert_eq!(
        instant_rows(cx, &ws),
        [
            ".git/secret-ref",
            "secret-plain.txt",
            "node_modules/pkg/secret-lib.js"
        ]
    );
}

#[gpui_kit::test]
fn folders_opened_often_rank_higher(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir_all(a.join("x")).unwrap();
    std::fs::create_dir_all(a.join("y")).unwrap();
    std::fs::write(a.join("x/log.txt"), "1").unwrap();
    std::fs::write(a.join("y/log.txt"), "1").unwrap();
    let (window, ws) = open(cx, &a, &b);
    navigate_pane(cx, &ws, 0, a.join("y"));
    navigate_pane(cx, &ws, 0, a.clone());
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "log");
    instant_ready(cx, &ws);
    assert_eq!(instant_rows(cx, &ws), ["y/log.txt", "x/log.txt"]);
    navigate_pane(cx, &ws, 0, a.join("x"));
    navigate_pane(cx, &ws, 0, a.clone());
    navigate_pane(cx, &ws, 0, a.join("x"));
    navigate_pane(cx, &ws, 0, a.clone());
    cx.update(|cx| ws.update(cx, |ws, cx| ws.poll_instant_for_test(cx)));
    instant_ready(cx, &ws);
    retype(cx, window, &ws, "log");
    assert_eq!(instant_rows(cx, &ws), ["x/log.txt", "y/log.txt"]);
}

#[gpui_kit::test]
fn the_index_follows_the_folder_while_the_box_is_open(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir_all(a.join("sub")).unwrap();
    std::fs::write(a.join("sub/inner.txt"), "i").unwrap();
    std::fs::write(a.join("outer.txt"), "i").unwrap();
    let (window, ws) = open(cx, &a, &b);
    let before = builds();
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "er.");
    instant_ready(cx, &ws);
    assert_eq!(instant_rows(cx, &ws), ["outer.txt", "sub/inner.txt"]);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.poll_instant_for_test(cx)));
    assert_eq!(builds(), before + 1);

    navigate_pane(cx, &ws, 0, a.join("sub"));
    cx.update(|cx| ws.update(cx, |ws, cx| ws.poll_instant_for_test(cx)));
    instant_ready(cx, &ws);
    assert_eq!(builds(), before + 2);
    assert_eq!(instant_rows(cx, &ws), ["inner.txt"]);
}

#[gpui_kit::test]
fn arrows_move_the_highlight_and_enter_opens_the_item_in_its_folder(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    instant_tree(&a);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "file00");
    instant_ready(cx, &ws);
    let highlight = |cx: &mut TestAppContext| {
        cx.update(|cx| ws.read(cx).instant_state().map(|s| s.2))
            .unwrap()
    };
    assert_eq!(highlight(cx), 0);
    keys(cx, window, "up");
    assert_eq!(highlight(cx), 0);
    keys(cx, window, "down down");
    assert_eq!(highlight(cx), 2);
    let target = instant_rows(cx, &ws)[2].clone();
    keys(cx, window, "enter");
    settle(cx, &ws, 0);
    let (dir, name) = target.rsplit_once('/').unwrap();
    assert_eq!(pane_path(cx, &ws, 0), a.join(dir));
    let cursor = cx.update(|cx| {
        let pane = ws.read(cx).pane_at(0).read(cx);
        pane.row_at_cursor().unwrap().name.to_string()
    });
    assert_eq!(cursor, name);
    assert_eq!(cx.update(|cx| ws.read(cx).search_value(cx)), "");
    assert!(instant_rows(cx, &ws).is_empty());

    keys(cx, window, "down");
    keys(cx, window, "enter");
    assert_eq!(pane_path(cx, &ws, 0), a.join(dir));
}

#[gpui_kit::test]
fn enter_on_a_folder_hit_focuses_the_folder_in_its_parent(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    instant_tree(&a);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "'deep");
    instant_ready(cx, &ws);
    assert_eq!(instant_rows(cx, &ws), ["dir05/deep"]);
    keys(cx, window, "enter");
    settle(cx, &ws, 0);
    assert_eq!(pane_path(cx, &ws, 0), a.join("dir05"));
    let cursor = cx.update(|cx| {
        let pane = ws.read(cx).pane_at(0).read(cx);
        pane.row_at_cursor().unwrap().name.to_string()
    });
    assert_eq!(cursor, "deep");
}

#[gpui_kit::test]
fn clicking_a_row_opens_it(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    instant_tree(&a);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "needle");
    instant_ready(cx, &ws);
    click(cx, window, "instant-row-0");
    settle(cx, &ws, 0);
    assert_eq!(pane_path(cx, &ws, 0), a.join("dir05/deep"));
}

#[gpui_kit::test]
fn escape_closes_the_box_and_returns_to_the_pane(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    instant_tree(&a);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "needle");
    instant_ready(cx, &ws);
    bounds_of(cx, window, "instant-results");
    keys(cx, window, "escape");
    assert_eq!(cx.update(|cx| ws.read(cx).search_value(cx)), "");
    assert!(instant_rows(cx, &ws).is_empty());
    let focused = cx
        .update_window(window, |_, w, cx| {
            ws.read(cx)
                .pane_at(0)
                .read(cx)
                .focus
                .contains_focused(w, cx)
        })
        .unwrap();
    assert!(focused);
    frame(cx, window);
    let mut v = VisualTestContext::from_window(window, cx);
    assert!(v.debug_bounds("instant-results").is_none());
}

#[gpui_kit::test]
fn clearing_the_text_closes_the_dropdown(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    instant_tree(&a);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "f");
    instant_ready(cx, &ws);
    assert_eq!(instant_rows(cx, &ws).len(), 50);
    keys(cx, window, "backspace");
    assert!(instant_rows(cx, &ws).is_empty());
    frame(cx, window);
    let mut v = VisualTestContext::from_window(window, cx);
    assert!(v.debug_bounds("instant-results").is_none());
    keys(cx, window, "enter");
    assert_eq!(pane_path(cx, &ws, 0), a);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.poll_instant_for_test(cx)));
    assert_eq!(
        cx.update(|cx| ws.read(cx).instant_state()),
        Some((true, None, 0))
    );
    navigate_pane(cx, &ws, 0, a.join("dir00"));
    cx.update(|cx| ws.update(cx, |ws, cx| ws.poll_instant_for_test(cx)));
    assert_eq!(cx.update(|cx| ws.read(cx).instant_state()), None);
    keys(cx, window, "down");
    keys(cx, window, "enter");
    assert_eq!(pane_path(cx, &ws, 0), a.join("dir00"));
}

struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        crate::workspace::set_instant_cap(oryn_core::name_index::MAX_ENTRIES);
    }
}

fn poll_instant(cx: &mut TestAppContext, ws: &Entity<Workspace>) {
    cx.update(|cx| ws.update(cx, |ws, cx| ws.poll_instant_for_test(cx)));
}

#[gpui_kit::test]
fn a_cleared_box_keeps_its_index_for_the_next_search(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    instant_tree(&a);
    let (window, ws) = open(cx, &a, &b);
    let before = builds();
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "needle");
    instant_ready(cx, &ws);
    keys(cx, window, "escape");
    poll_instant(cx, &ws);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "needle");
    assert_eq!(instant_rows(cx, &ws), ["dir05/deep/needle.rs"]);
    assert_eq!(builds(), before + 1);
}

#[gpui_kit::test]
fn every_way_of_opening_a_folder_counts_one_visit(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir_all(a.join("x")).unwrap();
    std::fs::create_dir_all(a.join("y")).unwrap();
    std::fs::write(a.join("y/log.txt"), "1").unwrap();
    let (_window, ws) = open(cx, &a, &b);
    settle(cx, &ws, 0);
    let visits = |cx: &mut TestAppContext, dir: &Path| cx.update(|cx| ws.read(cx).visits(dir));
    let (x, y) = (a.join("x"), a.join("y"));
    navigate_pane(cx, &ws, 0, x.clone());
    assert_eq!(visits(cx, &x), 1);
    cx.update(|cx| ws.read(cx).pane_at(0).update(cx, |p, cx| p.go_back(cx)));
    settle(cx, &ws, 0);
    cx.update(|cx| ws.read(cx).pane_at(0).update(cx, |p, cx| p.go_forward(cx)));
    settle(cx, &ws, 0);
    assert_eq!(visits(cx, &x), 2);
    cx.update(|cx| {
        ws.read(cx)
            .pane_at(0)
            .update(cx, |p, cx| p.reveal(&y.join("log.txt"), cx))
    });
    settle(cx, &ws, 0);
    assert_eq!(visits(cx, &y), 1);
    cx.update(|cx| {
        ws.read(cx)
            .pane_at(0)
            .update(cx, |p, cx| p.reveal(&y.join("log.txt"), cx))
    });
    settle(cx, &ws, 0);
    assert_eq!(visits(cx, &y), 1);
}

#[gpui_kit::test]
fn changes_made_while_indexing_reach_the_results(cx: &mut TestAppContext) {
    let _serial = serial();
    let _restore = Restore;
    let (_tmp, a, b) = dirs();
    instant_tree(&a);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::FocusSearch);
    cx.update_window(window, |_, w, cx| {
        ws.update(cx, |ws, cx| ws.type_for_test("latecomer", w, cx))
    })
    .unwrap();
    assert_eq!(
        cx.update(|cx| ws.read(cx).instant_state()),
        Some((false, None, 0))
    );
    std::fs::write(a.join("dir03/latecomer.txt"), "new").unwrap();
    for _ in 0..200 {
        if cx.update(|cx| ws.read(cx).instant_dirty()) > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(cx.update(|cx| ws.read(cx).instant_dirty()) > 0);
    instant_ready(cx, &ws);
    wait_until(cx, "the file in the dropdown", |cx| {
        cx.executor().advance_clock(Duration::from_millis(250));
        instant_rows(cx, &ws) == ["dir03/latecomer.txt"]
    });
}

#[gpui_kit::test]
fn a_folder_that_cannot_be_watched_says_results_may_be_stale(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let gone = a.join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    let (window, ws) = open(cx, &a, &b);
    navigate_pane(cx, &ws, 0, gone.clone());
    std::fs::remove_dir_all(&gone).unwrap();
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "x");
    instant_ready(cx, &ws);
    bounds_of(cx, window, "instant-stale");
    bounds_of(cx, window, "instant-incomplete");
    bounds_of(cx, window, "instant-empty");
}

#[gpui_kit::test]
fn a_removed_root_empties_the_results(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let sub = a.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("inner.txt"), "i").unwrap();
    let (window, ws) = open(cx, &a, &b);
    navigate_pane(cx, &ws, 0, sub.clone());
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "inner");
    instant_ready(cx, &ws);
    assert_eq!(instant_rows(cx, &ws), ["inner.txt"]);
    std::fs::remove_dir_all(&sub).unwrap();
    wait_until(cx, "the results to empty", |cx| {
        cx.executor().advance_clock(Duration::from_millis(250));
        instant_rows(cx, &ws).is_empty()
    });
}

#[gpui_kit::test]
fn a_cut_off_index_says_so(cx: &mut TestAppContext) {
    let _serial = serial();
    let _restore = Restore;
    let (_tmp, a, b) = dirs();
    instant_tree(&a);
    crate::workspace::set_instant_cap(100);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "file");
    instant_ready(cx, &ws);
    bounds_of(cx, window, "instant-truncated");
}

#[gpui_kit::test]
fn a_result_from_another_pane_is_not_opened_in_this_one(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    instant_tree(&a);
    std::fs::write(b.join("other.txt"), "o").unwrap();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "needle");
    instant_ready(cx, &ws);
    bounds_of(cx, window, "instant-row-0");
    send(cx, window, crate::actions::SwitchPane);
    click(cx, window, "instant-row-0");
    settle(cx, &ws, 1);
    assert_eq!(pane_path(cx, &ws, 1), b);
    assert_eq!(pane_path(cx, &ws, 0), a);
    instant_ready(cx, &ws);
    assert!(instant_rows(cx, &ws).is_empty());
}

#[gpui_kit::test]
fn the_highlighted_row_scrolls_into_view(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    instant_tree(&a);
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "file");
    instant_ready(cx, &ws);
    keys(cx, window, &["down"; 49].join(" "));
    frame(cx, window);
    frame(cx, window);
    let list = bounds_of(cx, window, "instant-results");
    let last = bounds_of(cx, window, "instant-row-49");
    assert!(last.bottom() <= list.bottom());
    assert!(last.top() >= list.top());
}

const ARCHIVE_REFUSED: &str =
    "This is inside an archive, so it can't be changed. Extract it first.";
const SAVE_FIRST_NOTICE: &str = "Copy the file to your computer first to open it in another app.";

pub(crate) fn mount_server(server: &TestServer) -> String {
    let session =
        oryn_core::services::remote::session::RemoteSession::connect(&server.profile).unwrap();
    oryn_core::services::remote::mount::mount(
        &server.profile.id,
        &server.profile.name,
        std::sync::Arc::new(parking_lot::Mutex::new(session)),
    );
    server.profile.id.clone()
}

#[gpui_kit::test]
fn the_tag_list_falls_back_to_the_built_in_tags(cx: &mut TestAppContext) {
    let tags = cx.update(|cx| crate::theme::tag_list(cx));
    assert_eq!(tags, oryn_core::tools::tag_defs::TagDefs::default().list);
}

#[gpui_kit::test]
fn going_up_from_a_server_root_stays_at_the_root(cx: &mut TestAppContext) {
    let _serial = serial();
    let _home = HomeGuard::new();
    let (_tmp, a, b) = dirs();
    let Some(server) = test_server(_tmp.path()) else {
        return;
    };
    let id = mount_server(&server);
    let (window, ws) = open(cx, &a, &b);
    let root = oryn_core::services::remote::mount::remote_path(&id, "/");
    navigate_pane(cx, &ws, 0, root.clone());
    send(cx, window, crate::actions::GoParent);
    assert_eq!(pane_path(cx, &ws, 0), root);
    oryn_core::services::remote::mount::unmount(&id);
}

#[gpui_kit::test]
fn the_system_drive_row_opens_the_root_when_no_volumes_are_listed(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    click(cx, window, "system-drive");
    let root = if cfg!(windows) {
        PathBuf::from("C:\\")
    } else {
        PathBuf::from("/")
    };
    assert_eq!(pane_path(cx, &ws, 0), root);
}

#[gpui_kit::test]
fn the_bookmarks_plus_button_starts_a_new_bookmark(cx: &mut TestAppContext) {
    let _serial = serial();
    show_every_section_and_button();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    click(cx, window, "bookmarks-add");
    assert_eq!(dialog_kind_of(cx, &ws), Some("add-bookmark"));
    assert_eq!(dialog_text(cx, &ws), "a");
    type_into_dialog(cx, window, &ws, "Work");
    click(cx, window, "dialog-Add");
    assert_eq!(bookmarks(cx, &ws)[0].name, "Work");
}

#[gpui_kit::test]
fn an_empty_bookmark_section_renders_its_hint(cx: &mut TestAppContext) {
    let _serial = serial();
    show_every_section_and_button();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    assert!(bookmarks(cx, &ws).is_empty());
    bounds_of(cx, window, "section-bookmarks");
}

#[gpui_kit::test]
fn a_watched_window_lists_the_drives_and_stops_when_closed(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, _ws) = open_with_watch(cx, &a, &b, true);
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    bounds_of(cx, window, "drive-0");
    cx.update_window(window, |_, w, _| w.remove_window())
        .unwrap();
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn clicking_outside_the_quick_view_closes_it(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::MoveDown);
    send(cx, window, crate::actions::QuickLook);
    assert_eq!(overlays(cx, &ws), ["quick"]);
    frame(cx, window);
    let mut v = VisualTestContext::from_window(window, cx);
    v.simulate_click(Point::new(px(5.0), px(5.0)), Modifiers::none());
    v.run_until_parked();
    assert!(overlays(cx, &ws).is_empty());
}

#[gpui_kit::test]
fn the_mask_dialog_selects_and_deselects_by_name(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::write(a.join("other.md"), "x").unwrap();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::SelectByMask);
    assert_eq!(dialog_kind_of(cx, &ws), Some("mask"));
    type_into_dialog(cx, window, &ws, "*.txt");
    click(cx, window, "dialog-Select");
    assert_eq!(marked(cx, &ws), vec!["notes.txt".to_string()]);
    send(cx, window, crate::actions::DeselectByMask);
    type_into_dialog(cx, window, &ws, "*.txt");
    click(cx, window, "dialog-Deselect");
    assert!(marked(cx, &ws).is_empty());
}

#[gpui_kit::test]
fn new_folder_and_new_file_dialogs_create_on_confirm(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::NewFolder);
    type_into_dialog(cx, window, &ws, "docs");
    click(cx, window, "dialog-Create");
    assert!(a.join("docs").is_dir());
    send(cx, window, crate::actions::NewFile);
    type_into_dialog(cx, window, &ws, "todo.md");
    click(cx, window, "dialog-Create");
    assert!(a.join("todo.md").is_file());
}

#[gpui_kit::test]
fn the_rename_dialog_button_renames_the_item(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::RenameItem);
    type_into_dialog(cx, window, &ws, "renamed.txt");
    click(cx, window, "dialog-Rename");
    assert!(a.join("renamed.txt").is_file());
    assert!(!a.join("notes.txt").exists());
}

#[gpui_kit::test]
fn delete_dialogs_name_their_action(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::DeleteItems);
    assert!(overlays(cx, &ws).contains(&"dialog"));
    bounds_of(cx, window, "dialog-Move to Trash");
    send(cx, window, crate::actions::CancelPrompt);
    assert!(!overlays(cx, &ws).contains(&"dialog"));

    send(cx, window, crate::actions::DeletePermanently);
    assert!(overlays(cx, &ws).contains(&"dialog"));
    bounds_of(cx, window, "dialog-Delete");
    send(cx, window, crate::actions::CancelPrompt);
    assert!(a.join("notes.txt").is_file());
}

#[gpui_kit::test]
fn a_server_name_clash_can_be_renamed_to_a_free_name(cx: &mut TestAppContext) {
    let _serial = serial();
    let _home = HomeGuard::new();
    let (_tmp, a, b) = dirs();
    let Some(server) = test_server(_tmp.path()) else {
        return;
    };
    let served = _tmp.path().join("served");
    std::fs::create_dir_all(&served).unwrap();
    std::fs::write(served.join("hello.txt"), "hello server").unwrap();
    std::fs::write(served.join("clash.txt"), "server copy").unwrap();
    std::fs::write(a.join("clash.txt"), "local copy").unwrap();
    let id = mount_server(&server);
    let folder = oryn_core::services::remote::mount::remote_path(&id, &served.to_string_lossy());

    let (window, ws) = open(cx, &a, &b);
    navigate_pane(cx, &ws, 1, folder);
    cursor_to(cx, &ws, "clash.txt");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(dialog_kind_of(cx, &ws), Some("transfer"));
    click(cx, window, "dialog-Rename\u{2026}");
    type_into_dialog(cx, window, &ws, "hello.txt");
    click(cx, window, "dialog-Copy");
    assert!(overlays(cx, &ws).contains(&"dialog"));
    assert_eq!(
        dialog_error(cx, &ws).as_deref(),
        Some("\u{201c}hello.txt\u{201d} already exists.")
    );
    assert_eq!(
        std::fs::read_to_string(served.join("hello.txt")).unwrap(),
        "hello server"
    );
    oryn_core::services::remote::mount::unmount(&id);
}

#[gpui_kit::test]
fn a_copy_to_a_server_that_has_closed_is_refused_with_its_error(cx: &mut TestAppContext) {
    let _serial = serial();
    let _home = HomeGuard::new();
    let (_tmp, a, b) = dirs();
    let Some(server) = test_server(_tmp.path()) else {
        return;
    };
    let served = _tmp.path().join("served");
    std::fs::create_dir_all(&served).unwrap();
    let id = mount_server(&server);
    let folder = oryn_core::services::remote::mount::remote_path(&id, &served.to_string_lossy());
    let (window, ws) = open(cx, &a, &b);
    navigate_pane(cx, &ws, 1, folder);
    oryn_core::services::remote::mount::unmount(&id);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(dialog_kind_of(cx, &ws), Some("transfer"));
    assert!(
        dialog_error(cx, &ws)
            .unwrap_or_default()
            .contains("connection to this server was closed")
    );
    assert!(!served.join("notes.txt").exists());
}

#[gpui_kit::test]
fn a_bookmark_whose_item_is_gone_opens_its_folder(cx: &mut TestAppContext) {
    let _serial = serial();
    show_every_section_and_button();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::AddBookmark);
    click(cx, window, "dialog-Add");
    navigate_pane(cx, &ws, 0, b.clone());
    std::fs::remove_file(a.join("notes.txt")).unwrap();
    click(cx, window, "bookmark-0");
    assert_eq!(pane_path(cx, &ws, 0), a);
    assert_eq!(pane_notice(cx, &ws), None);
}

#[gpui_kit::test]
fn a_renamed_bookmark_clashing_with_another_keeps_the_dialog_open(cx: &mut TestAppContext) {
    let _serial = serial();
    show_every_section_and_button();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::AddBookmark);
    type_into_dialog(cx, window, &ws, "Home");
    click(cx, window, "dialog-Add");
    send(cx, window, crate::actions::AddBookmark);
    type_into_dialog(cx, window, &ws, "Desk");
    click(cx, window, "dialog-Add");
    click(cx, window, "bookmark-rename-1");
    type_into_dialog(cx, window, &ws, "home");
    click(cx, window, "dialog-Rename");
    assert!(overlays(cx, &ws).contains(&"dialog"));
    assert_eq!(
        dialog_error(cx, &ws),
        Some("A bookmark named \u{201c}home\u{201d} already exists.".to_string())
    );
    let names: Vec<String> = bookmarks(cx, &ws).into_iter().map(|b| b.name).collect();
    assert_eq!(names, vec!["Home".to_string(), "Desk".to_string()]);
}

#[gpui_kit::test]
fn add_bookmark_is_refused_inside_an_archive(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    make_zip(&a.join("bundle.zip"));
    let (window, ws) = open(cx, &a, &b);
    double_click(cx, window, "row-bundle.zip");
    send(cx, window, crate::actions::AddBookmark);
    assert!(!overlays(cx, &ws).contains(&"dialog"));
    assert_eq!(pane_notice(cx, &ws).as_deref(), Some(ARCHIVE_REFUSED));
    assert!(bookmarks(cx, &ws).is_empty());
}

#[gpui_kit::test]
fn moving_out_of_an_archive_is_refused(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let zip = a.join("bundle.zip");
    make_zip(&zip);
    let (window, ws) = open(cx, &a, &b);
    double_click(cx, window, "row-bundle.zip");
    cursor_to(cx, &ws, "top.txt");
    send(cx, window, crate::actions::MoveToOther);
    assert!(!overlays(cx, &ws).contains(&"dialog"));
    assert_eq!(pane_notice(cx, &ws).as_deref(), Some(ARCHIVE_REFUSED));
    assert!(zip.is_file());
}

#[gpui_kit::test]
fn open_with_asks_to_extract_an_archive_member_first(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    make_zip(&a.join("bundle.zip"));
    let (window, ws) = open(cx, &a, &b);
    double_click(cx, window, "row-bundle.zip");
    cursor_to(cx, &ws, "top.txt");
    send(cx, window, crate::actions::OpenWith);
    assert!(!overlays(cx, &ws).contains(&"dialog"));
    assert_eq!(
        pane_notice(cx, &ws).as_deref(),
        Some("Extract the file first to open it in another app.")
    );
}

#[gpui_kit::test]
fn open_with_does_nothing_for_a_folder(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    std::fs::create_dir(a.join("sub")).unwrap();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "sub");
    send(cx, window, crate::actions::OpenWith);
    assert!(!overlays(cx, &ws).contains(&"dialog"));
    assert_eq!(pane_notice(cx, &ws), None);
}

#[gpui_kit::test]
fn a_server_file_that_vanished_cannot_be_copied_for_another_app(cx: &mut TestAppContext) {
    let _serial = serial();
    let _home = HomeGuard::new();
    let (_tmp, a, b) = dirs();
    let Some(server) = test_server(_tmp.path()) else {
        return;
    };
    let served = _tmp.path().join("served");
    std::fs::create_dir_all(&served).unwrap();
    std::fs::write(served.join("hello.txt"), "hello server").unwrap();
    let id = mount_server(&server);
    let folder = oryn_core::services::remote::mount::remote_path(&id, &served.to_string_lossy());
    let (window, ws) = open(cx, &a, &b);
    navigate_pane(cx, &ws, 0, folder);
    cursor_to(cx, &ws, "hello.txt");
    std::fs::remove_file(served.join("hello.txt")).unwrap();
    send(cx, window, crate::actions::OpenWith);
    assert!(!overlays(cx, &ws).contains(&"dialog"));
    assert_eq!(pane_notice(cx, &ws).as_deref(), Some(SAVE_FIRST_NOTICE));
    send(cx, window, crate::actions::OpenInEditor);
    assert!(launched().is_empty());
    assert_eq!(pane_notice(cx, &ws).as_deref(), Some(SAVE_FIRST_NOTICE));
    oryn_core::services::remote::mount::unmount(&id);
}

#[gpui_kit::test]
fn f4_reports_when_the_editor_cannot_start(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::SetEditor);
    type_into_dialog(cx, window, &ws, "missing-app");
    click(cx, window, "dialog-Save");
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::OpenInEditor);
    assert_eq!(
        pane_notice(cx, &ws).as_deref(),
        Some("Could not start missing-app: not found")
    );
}

#[gpui_kit::test]
fn f4_on_a_server_file_opens_a_local_copy(cx: &mut TestAppContext) {
    let _serial = serial();
    let _home = HomeGuard::new();
    let (_tmp, a, b) = dirs();
    let Some(server) = test_server(_tmp.path()) else {
        return;
    };
    let served = _tmp.path().join("served");
    std::fs::create_dir_all(&served).unwrap();
    std::fs::write(served.join("hello.txt"), "hello server").unwrap();
    let id = mount_server(&server);
    let folder = oryn_core::services::remote::mount::remote_path(&id, &served.to_string_lossy());
    let (window, ws) = open(cx, &a, &b);
    navigate_pane(cx, &ws, 0, folder);
    cursor_to(cx, &ws, "hello.txt");
    send(cx, window, crate::actions::OpenInEditor);
    let last = launched().last().cloned().expect("the editor was launched");
    let file = last.1.last().cloned().unwrap();
    assert!(file.ends_with("hello.txt"));
    assert!(crate::opener::is_temp_copy(Path::new(&file)));

    send(cx, window, crate::actions::SetEditor);
    type_into_dialog(cx, window, &ws, "missing-app");
    click(cx, window, "dialog-Save");
    send(cx, window, crate::actions::OpenInEditor);
    assert_eq!(
        pane_notice(cx, &ws).as_deref(),
        Some("Could not start missing-app: not found")
    );
    oryn_core::services::remote::mount::unmount(&id);
}

#[gpui_kit::test]
fn an_archive_cannot_be_copied_to_a_server_folder_without_extracting(cx: &mut TestAppContext) {
    let _serial = serial();
    let _home = HomeGuard::new();
    let (_tmp, a, b) = dirs();
    let Some(server) = test_server(_tmp.path()) else {
        return;
    };
    let served = _tmp.path().join("served");
    std::fs::create_dir_all(&served).unwrap();
    make_zip(&a.join("bundle.zip"));
    let id = mount_server(&server);
    let folder = oryn_core::services::remote::mount::remote_path(&id, &served.to_string_lossy());
    let (window, ws) = open(cx, &a, &b);
    navigate_pane(cx, &ws, 1, folder);
    double_click(cx, window, "row-bundle.zip");
    cursor_to(cx, &ws, "top.txt");
    send(cx, window, crate::actions::CopyToOther);
    send(cx, window, crate::actions::ConfirmPrompt);
    assert_eq!(
        notice_of(cx, &ws, 0).as_deref(),
        Some("Extract the files first to copy them to a server.")
    );
    assert!(!served.join("top.txt").exists());
    oryn_core::services::remote::mount::unmount(&id);
}

#[gpui_kit::test]
fn the_file_context_menu_offers_open_with_and_the_editor(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::OpenContextMenu);
    assert!(cx.update(|cx| ws.read(cx).menu_has("Open With\u{2026}")));
    click(cx, window, "menu-Open With\u{2026}");
    assert_eq!(dialog_kind_of(cx, &ws), Some("open-with"));
    send(cx, window, crate::actions::CancelPrompt);

    send(cx, window, crate::actions::OpenContextMenu);
    assert!(cx.update(|cx| ws.read(cx).menu_has("Open in Editor")));
    click(cx, window, "menu-Open in Editor");
    assert!(!launched().is_empty());
}

#[gpui_kit::test]
fn the_file_context_menu_opens_git_history(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    repo_with_first_commit(&a);
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "notes.txt");
    send(cx, window, crate::actions::OpenContextMenu);
    click(cx, window, "menu-Git History\u{2026}");
    assert_eq!(
        cx.update(|cx| ws.read(cx).tool_kind()),
        Some(ToolKind::FileHistory)
    );
}

#[gpui_kit::test]
fn the_archive_context_menu_offers_copy_but_not_open_with(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    make_zip(&a.join("bundle.zip"));
    let (window, ws) = open(cx, &a, &b);
    double_click(cx, window, "row-bundle.zip");
    cursor_to(cx, &ws, "top.txt");
    send(cx, window, crate::actions::OpenContextMenu);
    assert!(cx.update(|cx| ws.read(cx).menu_has("Copy to Other Pane")));
    assert!(!cx.update(|cx| ws.read(cx).menu_has("Open With\u{2026}")));
}

#[gpui_kit::test]
fn the_settings_editor_row_shows_a_saved_editor(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::SetEditor);
    type_into_dialog(cx, window, &ws, "code --wait");
    click(cx, window, "dialog-Save");
    send(cx, window, crate::actions::OpenSettings);
    click(cx, window, "section-editor");
    bounds_of(cx, window, "editor-row");
    assert_eq!(saved_editor(), "code --wait");
}

pub(crate) fn saved_editor() -> String {
    oryn_core::settings::Settings::load_from(&oryn_core::settings::Settings::path().unwrap()).editor
}

#[gpui_kit::test]
fn open_loads_the_tag_definitions_from_the_data_dir(cx: &mut TestAppContext) {
    let _serial = serial();
    let mut defs = oryn_core::tools::tag_defs::TagDefs::default();
    defs.add("Urgent", 0xff0000).unwrap();
    defs.save();
    let (_tmp, a, b) = dirs();
    let _ = open(cx, &a, &b);
    let names: Vec<String> = cx.update(|cx| {
        cx.global::<crate::theme::TagStyles>()
            .0
            .list
            .iter()
            .map(|t| t.name.clone())
            .collect()
    });
    assert!(names.contains(&"Urgent".to_string()));
}

#[gpui_kit::test]
fn reporting_the_same_drives_again_keeps_their_rows(cx: &mut TestAppContext) {
    let _serial = serial();
    let (tmp, a, b) = dirs();
    let one = tmp.path().join("one");
    let two = tmp.path().join("two");
    std::fs::create_dir_all(&one).unwrap();
    std::fs::create_dir_all(&two).unwrap();
    let (window, ws) = open(cx, &a, &b);
    let volumes = vec![
        oryn_core::stats::Volume {
            name: "One".into(),
            mount: one.clone(),
            total: 100,
            free: 40,
            removable: false,
            network: false,
        },
        oryn_core::stats::Volume {
            name: "Two".into(),
            mount: two.clone(),
            total: 100,
            free: 40,
            removable: false,
            network: false,
        },
    ];
    cx.update(|cx| ws.update(cx, |w, cx| w.set_volumes_for_test(volumes.clone(), cx)));
    cx.update(|cx| ws.update(cx, |w, cx| w.set_volumes_for_test(volumes, cx)));
    click(cx, window, "drive-1");
    assert_eq!(pane_path(cx, &ws, 0), two);
}

fn start_copy(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    ws: &Entity<Workspace>,
    name: &str,
) {
    cursor_to(cx, ws, name);
    send(cx, window, crate::actions::CopyToOther);
    dispatch_now(cx, window, crate::actions::ConfirmPrompt);
    cx.run_until_parked();
    if overlays(cx, ws).contains(&"dialog") {
        dispatch_now(cx, window, crate::actions::ConfirmPrompt);
    }
}

fn job_progress(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
) -> std::sync::Arc<oryn_core::batch::Progress> {
    cx.update(|cx| ws.read(cx).job_progress_for_test())
        .expect("a job is running")
}

fn job_view(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> crate::workspace::JobView {
    cx.update(|cx| ws.read(cx).job_view_for_test())
        .expect("a job is running")
}

fn failed_lines(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Option<Vec<String>> {
    cx.update(|cx| ws.read(cx).failed_lines_for_test())
}

fn age_file(path: &Path) {
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
        .unwrap();
}

fn modified_secs(path: &Path) -> u64 {
    std::fs::metadata(path)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn tree_of(a: &Path, name: &str, files: &[&str]) -> PathBuf {
    let dir = a.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    for file in files {
        std::fs::write(dir.join(file), format!("contents of {file}")).unwrap();
    }
    dir
}

fn read_tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read(e.path()).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

#[gpui_kit::test]
fn a_paused_copy_waits_and_the_bytes_match_when_it_finishes(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let big = a.join("big");
    std::fs::create_dir_all(&big).unwrap();
    for n in 0..300 {
        let bytes: Vec<u8> = (0..4096).map(|i| ((i + n) % 251) as u8).collect();
        std::fs::write(big.join(format!("file-{n:03}.bin")), bytes).unwrap();
    }
    let huge: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 249) as u8).collect();
    std::fs::write(big.join("huge.bin"), huge).unwrap();
    let (window, ws) = open(cx, &a, &b);
    let release = crate::workspace::hold_next_job();
    start_copy(cx, window, &ws, "big");

    let progress = job_progress(cx, &ws);
    assert_eq!(job_view(cx, &ws).title, "Copying\u{2026}");
    click(cx, window, "job-pause");
    assert!(progress.is_paused());
    assert_eq!(job_view(cx, &ws).title, "Paused");
    frame(cx, window);
    let resumed = std::thread::spawn({
        let progress = progress.clone();
        let target = b.join("big");
        move || {
            std::thread::sleep(Duration::from_millis(200));
            assert!(!target.exists(), "a paused job copied something");
            progress.resume();
        }
    });
    release.send(()).unwrap();
    cx.run_until_parked();
    resumed.join().unwrap();

    assert!(cx.update(|cx| ws.read(cx).job_view_for_test()).is_none());
    assert_eq!(read_tree(&b.join("big")), read_tree(&big));
    assert_eq!(failed_lines(cx, &ws), None);
}

#[gpui_kit::test]
fn the_pause_button_toggles_and_a_job_keeps_no_state_after_it_ends(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    let release = crate::workspace::hold_next_job();
    start_copy(cx, window, &ws, "notes.txt");
    let progress = job_progress(cx, &ws);
    click(cx, window, "job-pause");
    assert!(progress.is_paused());
    click(cx, window, "job-pause");
    assert!(!progress.is_paused());
    assert_eq!(job_view(cx, &ws).title, "Copying\u{2026}");
    release.send(()).unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(b.join("notes.txt")).unwrap(),
        "hello"
    );
}

#[gpui_kit::test]
fn the_progress_line_shows_the_file_bytes_speed_and_time_left(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    let release = crate::workspace::hold_next_job();
    start_copy(cx, window, &ws, "notes.txt");
    let progress = job_progress(cx, &ws);
    for selector in ["job-file", "job-bytes", "job-title"] {
        bounds_of(cx, window, selector);
    }
    let mut v = VisualTestContext::from_window(window, cx);
    assert!(v.debug_bounds("job-speed").is_none());
    assert!(v.debug_bounds("job-eta").is_none());

    progress
        .bytes_total
        .store(4_000_000, std::sync::atomic::Ordering::Relaxed);
    oryn_core::services::fs_transfer::sink::ProgressSink::emit(
        &*progress,
        serde_json::json!({"type": "file", "path": "movie.mkv", "bytes": 1_000_000, "total": 4_000_000}),
    );
    std::thread::sleep(Duration::from_millis(30));
    let view = job_view(cx, &ws);
    assert_eq!(view.file, "movie.mkv");
    assert_eq!(view.bytes, "977 kB of 3.8 MB");
    assert!(
        view.speed.as_deref().is_some_and(|s| s.ends_with("/s")),
        "{:?}",
        view.speed
    );
    assert!(
        view.eta.as_deref().is_some_and(|s| s.ends_with(" left")),
        "{:?}",
        view.eta
    );
    for selector in ["job-speed", "job-eta"] {
        bounds_of(cx, window, selector);
    }

    oryn_core::services::fs_transfer::sink::ProgressSink::emit(
        &*progress,
        serde_json::json!({"type": "verify", "path": "movie.mkv"}),
    );
    assert_eq!(job_view(cx, &ws).title, "Verifying");
    oryn_core::services::fs_transfer::sink::ProgressSink::emit(
        &*progress,
        serde_json::json!({"type": "verified"}),
    );
    progress.pause();
    let paused = job_view(cx, &ws);
    assert_eq!((paused.speed, paused.eta), (None, None));
    progress.resume();
    release.send(()).unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_failed_file_is_listed_and_retry_copies_only_that_file(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    tree_of(&a, "tree", &["x.txt", "y.txt", "z.txt"]);
    std::fs::create_dir_all(b.join("tree/y.txt")).unwrap();
    let (window, ws) = open(cx, &a, &b);
    start_copy(cx, window, &ws, "tree");
    cx.run_until_parked();

    let lines = failed_lines(cx, &ws).expect("the failed list is shown");
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].starts_with(
            &Path::new("tree")
                .join("y.txt")
                .to_string_lossy()
                .into_owned()
        ),
        "{lines:?}"
    );
    frame(cx, window);
    bounds_of(cx, window, "job-failed");
    assert_eq!(
        std::fs::read_to_string(b.join("tree/x.txt")).unwrap(),
        "contents of x.txt"
    );
    age_file(&b.join("tree/x.txt"));
    age_file(&b.join("tree/z.txt"));

    std::fs::remove_dir(b.join("tree/y.txt")).unwrap();
    click(cx, window, "job-retry");
    cx.run_until_parked();

    assert_eq!(failed_lines(cx, &ws), None);
    assert_eq!(
        std::fs::read_to_string(b.join("tree/y.txt")).unwrap(),
        "contents of y.txt"
    );
    assert_eq!(modified_secs(&b.join("tree/x.txt")), 1_000_000_000);
    assert_eq!(modified_secs(&b.join("tree/z.txt")), 1_000_000_000);
    frame(cx, window);
    let mut v = VisualTestContext::from_window(window, cx);
    assert!(v.debug_bounds("job-failed").is_none());
}

#[gpui_kit::test]
fn skip_closes_the_failed_list_and_a_second_failure_keeps_it(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    tree_of(&a, "tree", &["x.txt", "y.txt"]);
    std::fs::create_dir_all(b.join("tree/y.txt")).unwrap();
    let (window, ws) = open(cx, &a, &b);
    start_copy(cx, window, &ws, "tree");
    cx.run_until_parked();
    assert_eq!(failed_lines(cx, &ws).map(|l| l.len()), Some(1));

    click(cx, window, "job-retry");
    cx.run_until_parked();
    assert_eq!(failed_lines(cx, &ws).map(|l| l.len()), Some(1));

    click(cx, window, "job-skip-failed");
    assert_eq!(failed_lines(cx, &ws), None);
    frame(cx, window);
    let mut v = VisualTestContext::from_window(window, cx);
    assert!(v.debug_bounds("job-failed").is_none());
    assert!(b.join("tree/y.txt").is_dir());
}

#[gpui_kit::test]
fn the_failed_list_shows_fifty_and_counts_the_rest(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let names: Vec<String> = (0..53).map(|n| format!("f{n:02}.txt")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    tree_of(&a, "many", &refs);
    for name in &names {
        std::fs::create_dir_all(b.join("many").join(name)).unwrap();
    }
    let (window, ws) = open(cx, &a, &b);
    start_copy(cx, window, &ws, "many");
    cx.run_until_parked();
    let lines = failed_lines(cx, &ws).unwrap();
    assert_eq!(lines.len(), 51);
    assert_eq!(lines[50], "and 3 more");
}

fn corrupt_next_copy(cx: &mut TestAppContext, ws: &Entity<Workspace>, name: &'static str) {
    job_progress(cx, ws).on_copied(move |dst| {
        let landed = dst.file_name().unwrap().to_string_lossy().into_owned();
        if landed == name
            || (landed.starts_with(&format!(".{name}.")) && landed.ends_with(".oryn-part"))
        {
            std::fs::write(dst, "corrupted").unwrap();
        }
    });
}

#[gpui_kit::test]
fn verify_after_copy_catches_a_corrupted_copy_and_retry_repairs_it(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    tree_of(&a, "tree", &["x.txt", "y.txt"]);
    let (window, ws) = open(cx, &a, &b);
    VisualTestContext::from_window(window, cx).simulate_resize(size(px(1440.0), px(1800.0)));
    send(cx, window, crate::actions::OpenSettings);
    click(cx, window, "section-copy-move");
    click(cx, window, "settings-verify");
    click(cx, window, "btn-settings-done");

    let release = crate::workspace::hold_next_job();
    start_copy(cx, window, &ws, "tree");
    corrupt_next_copy(cx, &ws, "y.txt");
    release.send(()).unwrap();
    cx.run_until_parked();

    let lines = failed_lines(cx, &ws).expect("the mismatch is reported");
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].ends_with("the copy does not match the original"),
        "{lines:?}"
    );
    assert_eq!(
        std::fs::read_to_string(b.join("tree/x.txt")).unwrap(),
        "contents of x.txt"
    );
    assert!(!b.join("tree/y.txt").exists());

    click(cx, window, "job-retry");
    cx.run_until_parked();
    assert_eq!(failed_lines(cx, &ws), None);
    assert_eq!(
        std::fs::read_to_string(b.join("tree/y.txt")).unwrap(),
        "contents of y.txt"
    );
}

#[gpui_kit::test]
fn without_verify_a_corrupted_copy_is_not_noticed(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    tree_of(&a, "tree", &["x.txt"]);
    let (window, ws) = open(cx, &a, &b);
    VisualTestContext::from_window(window, cx).simulate_resize(size(px(1440.0), px(1800.0)));
    send(cx, window, crate::actions::OpenSettings);
    click(cx, window, "section-copy-move");
    click(cx, window, "settings-verify");
    click(cx, window, "settings-verify");
    click(cx, window, "btn-settings-done");

    let release = crate::workspace::hold_next_job();
    start_copy(cx, window, &ws, "tree");
    corrupt_next_copy(cx, &ws, "x.txt");
    release.send(()).unwrap();
    cx.run_until_parked();

    assert_eq!(failed_lines(cx, &ws), None);
    assert_eq!(
        std::fs::read_to_string(b.join("tree/x.txt")).unwrap(),
        "corrupted"
    );
}

#[gpui_kit::test]
fn cancel_stops_a_job_that_is_waiting_to_start(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dirs();
    let (window, ws) = open(cx, &a, &b);
    let release = crate::workspace::hold_next_job();
    start_copy(cx, window, &ws, "notes.txt");
    click(cx, window, "job-cancel");
    assert!(job_progress(cx, &ws).is_cancelled());
    release.send(()).unwrap();
    cx.run_until_parked();
    assert!(!b.join("notes.txt").exists());
    assert_eq!(failed_lines(cx, &ws), None);
}

mod accent_text_contrast;
mod closed_tabs;
mod cloud;
mod colored_icons;
mod copy_contents;
mod copy_path;
mod custom_keys;
mod danger_buttons;
mod date_header;
mod dialog_error;
mod dialogs_small_window;
mod drag_out;
mod drive_letter;
mod drop_on_folder;
mod eject;
mod empty_folders;
#[cfg(unix)]
mod exact_names;
mod file_clipboard;
mod flat_view;
mod folder_sizes;
mod folder_with_selection;
mod grid_right_click;
mod grid_scale_columns;
mod hidden_flag;
mod history_list;
mod home;
mod icons;
mod inspector_fit;
mod job_panels_apart;
mod jump;
mod layout_keys;
mod light_controls;
mod light_rings;
mod links;
mod many_files;
mod many_selected;
mod media_columns;
mod menu_focus;
mod mouse_nav;
mod name_rules;
mod network_drives;
mod open_in;
mod open_new_tab;
mod pane_paths;
mod parent_row;
mod paste_file;
mod pinned_tabs;
mod plain_error;
mod plurals;
mod preview_panel;
mod queue;
mod quit;
mod refresh;
mod rename_case;
mod rename_stem;
mod row_height;
#[cfg(unix)]
mod safe_replace;
mod saved_searches;
mod scale_zoom;
mod select_visible;
mod selection_bar;
mod set_date;
mod settings_delay;
mod settings_fixed_height;
mod settings_scroll;
mod settings_sections;
mod settings_values;
mod shelf;
mod shown_parts;
mod sidebar_rows;
mod small_window_header;
mod space_check;
mod spring_folders;
mod status_bar;
mod sync_badge_clear;
mod tab_fields;
mod terminal;
mod theme;
mod theme_review;
mod theme_surfaces;
mod trash_error;
mod type_chips;
mod type_jump;
mod type_menu;
mod window_place;
mod zip_dates;
mod zip_junk;
mod zip_modes;

mod batch_flat;
mod default_view;
mod failed_open_history;
mod palette_path;
mod reopen_pinned;
mod tilde_dest;
