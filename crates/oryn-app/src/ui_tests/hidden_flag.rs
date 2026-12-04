use super::*;
use crate::tools::replace::ReplaceTool;
use crate::tools::search::SearchTool;
#[cfg(any(windows, target_os = "macos"))]
use std::process::Command;

#[cfg(target_os = "macos")]
const HELP: &str =
    "List files and folders whose names start with a dot, and those with the macOS hidden flag.";
#[cfg(windows)]
const HELP: &str = "List files and folders whose names start with a dot, and those with the Windows Hidden attribute.";
#[cfg(not(any(windows, target_os = "macos")))]
const HELP: &str = "List files and folders whose names start with a dot.";

#[cfg(target_os = "macos")]
fn flag(path: &Path) {
    assert!(
        Command::new("chflags")
            .arg("hidden")
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}

#[cfg(windows)]
fn flag(path: &Path) {
    assert!(
        Command::new("attrib")
            .arg("+h")
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}

fn rel(parts: &[&str]) -> String {
    parts
        .iter()
        .collect::<PathBuf>()
        .to_string_lossy()
        .into_owned()
}

fn dot_tree() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let (tmp, a, b) = dirs();
    std::fs::write(a.join("notes.txt"), "needle").unwrap();
    std::fs::write(a.join(".dotfile.txt"), "needle").unwrap();
    std::fs::create_dir(a.join(".dotdir")).unwrap();
    std::fs::write(a.join(".dotdir").join("inside.txt"), "needle").unwrap();
    std::fs::create_dir(a.join("folder")).unwrap();
    std::fs::write(a.join("folder").join("inside.txt"), "needle").unwrap();
    std::fs::write(a.join("folder").join(".dot_child.txt"), "needle").unwrap();
    (tmp, a, b)
}

#[cfg(any(windows, target_os = "macos"))]
fn flagged_tree() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let (tmp, a, b) = dirs();
    std::fs::write(a.join("notes.txt"), "needle").unwrap();
    std::fs::write(a.join(".dotfile.txt"), "needle").unwrap();
    std::fs::write(a.join("flagged.txt"), "needle").unwrap();
    flag(&a.join("flagged.txt"));
    std::fs::create_dir(a.join("flagged_dir")).unwrap();
    std::fs::write(a.join("flagged_dir").join("inside.txt"), "needle").unwrap();
    flag(&a.join("flagged_dir"));
    std::fs::create_dir(a.join("folder")).unwrap();
    std::fs::write(a.join("folder").join("inside.txt"), "needle").unwrap();
    std::fs::write(a.join("folder").join(".dot_child.txt"), "needle").unwrap();
    std::fs::write(a.join("folder").join("flagged_child.txt"), "needle").unwrap();
    flag(&a.join("folder").join("flagged_child.txt"));
    (tmp, a, b)
}

fn sorted_names(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Vec<String> {
    let mut names = row_names(cx, ws);
    names.sort();
    names
}

fn fill(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    field: &Entity<gpui_kit::component::input::InputState>,
    text: &str,
) {
    cx.update_window(window, |_, w, cx| {
        field.update(cx, |s, cx| s.set_value(text.to_string(), w, cx))
    })
    .unwrap();
}

fn search_for(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    ws: &Entity<Workspace>,
    text: &str,
) -> Entity<SearchTool> {
    send(cx, window, crate::actions::ShowSearch);
    let tool = cx
        .update(|cx| ws.read(cx).search_tool())
        .expect("the search panel is open");
    let name = cx.update(|cx| tool.read(cx).name_field());
    fill(cx, window, &name, text);
    click(cx, window, "search-go");
    tool
}

fn found(cx: &mut TestAppContext, tool: &Entity<SearchTool>) -> Vec<String> {
    let mut names: Vec<String> = cx
        .update(|cx| tool.read(cx).hit_paths())
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

pub(super) fn replace_all(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    ws: &Entity<Workspace>,
    find: &str,
    with: &str,
) {
    send(cx, window, crate::actions::ShowReplace);
    let tool = cx
        .update(|cx| ws.read(cx).tool_view::<ReplaceTool>())
        .expect("the replace tool is open");
    let (find_field, replace_field) =
        cx.update(|cx| (tool.read(cx).find_field(), tool.read(cx).replace_field()));
    fill(cx, window, &find_field, find);
    fill(cx, window, &replace_field, with);
    click(cx, window, "rep-preview");
    wait_until(cx, "the replace preview", |cx| {
        cx.update(|cx| !tool.read(cx).hit_paths().is_empty())
    });
    click(cx, window, "rep-apply");
    cx.run_until_parked();
}

fn text_of(path: PathBuf) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[gpui_kit::test]
fn list_view_hides_dot_items_when_hidden_files_are_off(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dot_tree();
    let (window, ws) = open(cx, &a, &b);
    assert_eq!(
        sorted_names(cx, &ws),
        [".dotdir", ".dotfile.txt", "folder", "notes.txt"]
    );
    send(cx, window, crate::actions::ToggleHidden);
    assert_eq!(sorted_names(cx, &ws), ["folder", "notes.txt"]);
}

#[gpui_kit::test]
fn flat_view_hides_dot_files_and_files_in_dot_folders(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dot_tree();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ToggleHidden);
    run_command(cx, window, "Flat View");
    assert_eq!(
        sorted_names(cx, &ws),
        [rel(&["folder", "inside.txt"]), "notes.txt".to_string()]
    );
}

#[gpui_kit::test]
fn a_folder_you_open_hides_its_dot_items(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dot_tree();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ToggleHidden);
    cursor_to(cx, &ws, "folder");
    send(cx, window, crate::actions::OpenEntry);
    assert_eq!(pane_path(cx, &ws, 0), a.join("folder"));
    assert_eq!(row_names(cx, &ws), ["inside.txt"]);
}

#[gpui_kit::test]
fn columns_view_hides_dot_items_inside_an_opened_folder(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dot_tree();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ToggleHidden);
    send(cx, window, crate::actions::ViewColumns);
    click(cx, window, "col-0-folder");
    settle(cx, &ws, 0);
    assert!(on_screen(cx, window, "col-1-inside.txt"));
    assert!(!on_screen(cx, window, "col-1-.dot_child.txt"));
}

#[gpui_kit::test]
fn instant_search_skips_dot_items(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dot_tree();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ToggleHidden);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "txt");
    instant_ready(cx, &ws);
    let mut found = instant_rows(cx, &ws);
    found.sort();
    assert_eq!(found, ["folder/inside.txt", "notes.txt"]);
}

#[gpui_kit::test]
fn search_tool_skips_dot_files_while_hidden_files_are_off(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dot_tree();
    let (window, ws) = open(cx, &a, &b);
    let tool = search_for(cx, window, &ws, "txt");
    assert_eq!(found(cx, &tool), ["inside.txt", "notes.txt"]);
    click(cx, window, "s-hidden");
    click(cx, window, "search-go");
    assert_eq!(
        found(cx, &tool),
        [
            ".dot_child.txt",
            ".dotfile.txt",
            "inside.txt",
            "inside.txt",
            "notes.txt"
        ]
    );
}

#[gpui_kit::test]
fn replace_leaves_dot_files_and_files_in_dot_folders_alone(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = dot_tree();
    let (window, ws) = open(cx, &a, &b);
    replace_all(cx, window, &ws, "needle", "pin");
    assert_eq!(text_of(a.join("notes.txt")), "pin");
    assert_eq!(text_of(a.join("folder").join("inside.txt")), "pin");
    assert_eq!(text_of(a.join(".dotfile.txt")), "needle");
    assert_eq!(text_of(a.join(".dotdir").join("inside.txt")), "needle");
    assert_eq!(text_of(a.join("folder").join(".dot_child.txt")), "needle");
}

#[cfg(any(windows, target_os = "macos"))]
#[gpui_kit::test]
fn list_view_hides_flagged_items_when_hidden_files_are_off(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = flagged_tree();
    let (window, ws) = open(cx, &a, &b);
    assert_eq!(
        sorted_names(cx, &ws),
        [
            ".dotfile.txt",
            "flagged.txt",
            "flagged_dir",
            "folder",
            "notes.txt"
        ]
    );
    send(cx, window, crate::actions::ToggleHidden);
    assert_eq!(sorted_names(cx, &ws), ["folder", "notes.txt"]);
}

#[cfg(any(windows, target_os = "macos"))]
#[gpui_kit::test]
fn flat_view_hides_flagged_files_and_files_in_flagged_folders(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = flagged_tree();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ToggleHidden);
    run_command(cx, window, "Flat View");
    assert_eq!(
        sorted_names(cx, &ws),
        [rel(&["folder", "inside.txt"]), "notes.txt".to_string()]
    );
}

#[cfg(any(windows, target_os = "macos"))]
#[gpui_kit::test]
fn columns_view_hides_flagged_items_inside_an_opened_folder(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = flagged_tree();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ToggleHidden);
    send(cx, window, crate::actions::ViewColumns);
    click(cx, window, "col-0-folder");
    settle(cx, &ws, 0);
    assert!(on_screen(cx, window, "col-1-inside.txt"));
    assert!(!on_screen(cx, window, "col-1-flagged_child.txt"));
}

#[cfg(any(windows, target_os = "macos"))]
#[gpui_kit::test]
fn a_flagged_folder_you_open_still_lists_its_files(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = flagged_tree();
    let (window, ws) = open(cx, &a, &b);
    cursor_to(cx, &ws, "flagged_dir");
    send(cx, window, crate::actions::OpenEntry);
    assert_eq!(pane_path(cx, &ws, 0), a.join("flagged_dir"));
    send(cx, window, crate::actions::ToggleHidden);
    assert_eq!(row_names(cx, &ws), ["inside.txt"]);
    assert_eq!(pane_path(cx, &ws, 0), a.join("flagged_dir"));
}

#[cfg(any(windows, target_os = "macos"))]
#[gpui_kit::test]
fn instant_search_skips_flagged_items_and_what_is_inside_them(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = flagged_tree();
    let (window, ws) = open(cx, &a, &b);
    send(cx, window, crate::actions::ToggleHidden);
    send(cx, window, crate::actions::FocusSearch);
    type_search(cx, window, "txt");
    instant_ready(cx, &ws);
    let mut found = instant_rows(cx, &ws);
    found.sort();
    assert_eq!(found, ["folder/inside.txt", "notes.txt"]);
}

#[cfg(any(windows, target_os = "macos"))]
#[gpui_kit::test]
fn search_tool_skips_flagged_items_and_what_is_inside_them(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = flagged_tree();
    let (window, ws) = open(cx, &a, &b);
    let tool = search_for(cx, window, &ws, "txt");
    assert_eq!(found(cx, &tool), ["inside.txt", "notes.txt"]);
    click(cx, window, "s-hidden");
    click(cx, window, "search-go");
    assert_eq!(
        found(cx, &tool),
        [
            ".dot_child.txt",
            ".dotfile.txt",
            "flagged.txt",
            "flagged_child.txt",
            "inside.txt",
            "inside.txt",
            "notes.txt"
        ]
    );
}

#[cfg(any(windows, target_os = "macos"))]
#[gpui_kit::test]
fn replace_leaves_flagged_files_and_files_in_flagged_folders_alone(cx: &mut TestAppContext) {
    let _serial = serial();
    let (_tmp, a, b) = flagged_tree();
    let (window, ws) = open(cx, &a, &b);
    replace_all(cx, window, &ws, "needle", "pin");
    assert_eq!(text_of(a.join("notes.txt")), "pin");
    assert_eq!(text_of(a.join("folder").join("inside.txt")), "pin");
    assert_eq!(text_of(a.join("flagged.txt")), "needle");
    assert_eq!(text_of(a.join("flagged_dir").join("inside.txt")), "needle");
    assert_eq!(
        text_of(a.join("folder").join("flagged_child.txt")),
        "needle"
    );
}

#[test]
fn the_setting_help_names_the_flag_of_this_system() {
    assert_eq!(crate::workspace::settings_view::HIDDEN_HELP, HELP);
}
