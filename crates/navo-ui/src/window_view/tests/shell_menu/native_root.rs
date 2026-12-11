//! CM2 contract tests: ordinary context-menu gestures mount the native GPUI root synchronously
//! with zero shell-provider calls (`open`, `fill`, `prefill`, `classic`, `classic_for`).

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext as _, Focusable as _, Modifiers, TestAppContext};

use super::{Rig, rig};

const NATIVE_FILE_ROWS: [&str; 22] = [
    "Open",
    "View",
    "Edit",
    "Open in Editor",
    "Open in external terminal",
    "-",
    "Cut",
    "Copy",
    "Paste",
    "-",
    "Copy to other pane",
    "Move to other pane",
    "Compress to ZIP…",
    "-",
    "Create shortcut",
    "Copy path",
    "Rename",
    "Delete",
    "-",
    "Properties",
    "-",
    "Windows options",
];

const NATIVE_BACKGROUND_ROWS: [&str; 11] = [
    "New folder",
    "New file…",
    "Paste",
    "Refresh",
    "Sort by",
    "Copy folder path",
    "Open in external terminal",
    "Open in Editor",
    "Properties",
    "-",
    "Windows options",
];

fn assert_zero_shell_calls(rig: &Rig) {
    assert!(
        rig.shell.opened.borrow().is_empty(),
        "ordinary gesture must not call provider.open(Items): {:?}",
        rig.shell.opened.borrow()
    );
    assert!(
        rig.shell.backgrounds.borrow().is_empty(),
        "ordinary gesture must not call provider.open(Background): {:?}",
        rig.shell.backgrounds.borrow()
    );
    assert!(
        rig.shell.asked.borrow().is_empty(),
        "ordinary gesture must not call session.fill: {:?}",
        rig.shell.asked.borrow()
    );
    assert!(
        rig.shell.prefilled.borrow().is_empty(),
        "ordinary gesture must not call session.prefill: {:?}",
        rig.shell.prefilled.borrow()
    );
    assert_eq!(
        rig.shell.classic.get(),
        0,
        "ordinary gesture must not call session.classic"
    );
    assert_eq!(
        rig.shell.classic_for.get(),
        0,
        "ordinary gesture must not call provider.classic_for"
    );
    assert_eq!(
        rig.shell.live.get(),
        0,
        "ordinary gesture must leave zero live shell sessions"
    );
}

fn selected_row(rig: &Rig, cx: &mut TestAppContext) -> Option<String> {
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        let mut root = window.within("context-menu");
        let level = root.within(("menu-level", 0usize));
        (0usize..)
            .map_while(|index| level.try_find(("menu-row", index)))
            .find(|row| row.selected() == Some(true))
            .and_then(|row| row.label().map(str::to_owned))
    })
    .expect("window")
}

fn menu_has_focus(rig: &Rig, cx: &mut TestAppContext) -> bool {
    let Some(view) = rig.view.read_with(cx, |view, _| view.shell_menu_view()) else {
        return false;
    };
    let handle = view.read_with(cx, |menu, cx| menu.focus_handle(cx));
    cx.update_window(rig.window, |_, window, _| handle.is_focused(window))
        .expect("window")
}

fn assert_idle_run(rig: &Rig, cx: &mut TestAppContext) {
    let state = rig.view.read_with(cx, |view, _| {
        view.menu_run
            .as_ref()
            .map(|run| (run.is_pending(), run.polling))
    });
    assert_eq!(
        state,
        Some((false, false)),
        "ordinary open must mount idle without pending work or poll timers"
    );
}

#[gpui_kit::test]
fn ordinary_right_click_on_selected_file_makes_zero_shell_calls(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.use_windows_button(cx);
    rig.press(cx, "down");
    rig.right_button(cx, 1, true);
    assert_zero_shell_calls(&rig);
    rig.right_button(cx, 1, false);
    assert_zero_shell_calls(&rig);
    assert_idle_run(&rig, cx);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(selected_row(&rig, cx).as_deref(), Some("Open"));
    assert!(menu_has_focus(&rig, cx));
    rig.press(cx, "escape");
    assert!(rig.list_has_focus(cx));
}

#[gpui_kit::test]
fn ordinary_right_click_on_unselected_row_makes_zero_shell_calls(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.use_windows_button(cx);
    rig.press(cx, "insert");
    assert_eq!(rig.marked(cx), [0]);
    rig.right_button(cx, 1, true);
    assert_zero_shell_calls(&rig);
    rig.right_button(cx, 1, false);
    assert_zero_shell_calls(&rig);
    assert_idle_run(&rig, cx);
    assert_eq!(rig.marked(cx), [0, 1]);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(selected_row(&rig, cx).as_deref(), Some("Cut"));
}

#[gpui_kit::test]
fn ordinary_right_click_on_marked_group_makes_zero_shell_calls(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.use_windows_button(cx);
    rig.press(cx, "insert");
    rig.press(cx, "insert");
    assert_eq!(rig.marked(cx), [0, 1]);
    rig.right_button(cx, 0, true);
    rig.right_button(cx, 0, false);
    assert_zero_shell_calls(&rig);
    assert_idle_run(&rig, cx);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    let context = rig.context_line(cx).unwrap_or_default();
    assert!(context.starts_with("2 items"), "{context}");
    assert_eq!(selected_row(&rig, cx).as_deref(), Some("Cut"));
}

#[gpui_kit::test]
fn ordinary_right_click_on_folder_background_makes_zero_shell_calls(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.open_background(cx);
    assert_zero_shell_calls(&rig);
    assert_idle_run(&rig, cx);
    assert_eq!(rig.rows(cx), NATIVE_BACKGROUND_ROWS);
    assert_eq!(selected_row(&rig, cx).as_deref(), Some("New folder"));
    assert!(menu_has_focus(&rig, cx));
}

#[gpui_kit::test]
fn right_press_prefetch_never_opens_a_shell_session(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.right_button(cx, 1, true);
    assert_zero_shell_calls(&rig);
    rig.right_drag_to(cx, 0);
    rig.right_button(cx, 0, false);
    assert_zero_shell_calls(&rig);
    assert!(!rig.is_open(cx));

    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    rig.right_button_with(cx, (1, true), shift);
    assert_zero_shell_calls(&rig);
    rig.right_button_with(cx, (1, false), shift);
    assert_zero_shell_calls(&rig);
}

#[gpui_kit::test]
fn keyboard_context_menu_gestures_make_zero_shell_calls(cx: &mut TestAppContext) {
    for key in ["menu", "shift-f10", "alt-m"] {
        let rig = rig(cx);
        rig.press(cx, "down");
        rig.press(cx, key);
        assert_zero_shell_calls(&rig);
        assert_idle_run(&rig, cx);
        assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
        assert_eq!(selected_row(&rig, cx).as_deref(), Some("Open"));
        assert!(menu_has_focus(&rig, cx));
        rig.press(cx, "escape");
        assert!(!rig.is_open(cx));
        assert!(rig.list_has_focus(cx));
    }
}
