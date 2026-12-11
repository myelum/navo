use std::sync::Arc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext as _, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, Pixels, Point,
    TestAppContext, point, px,
};
use navo_core::AppState;
use navo_core::shell_menu::{Group, ItemId, ItemKind, MenuItem, ShellMenu, Submenu};

use super::super::super::shell_menu::MenuTarget;
use super::super::clipboard::FakeClipboard;
use super::super::{fake, options_for, settle, two_panes, type_in};
use super::{Rig, rig, rig_from, rig_on, rig_with, shell_item};
use crate::file_list::SortBy;
use crate::settings::{Change, Field, Value};
use crate::window_view::{ClipboardEffect, ClipboardFiles, FileClipboardService};

const NATIVE_ROWS: [&str; 11] = [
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

const NATIVE_ROWS_NO_SHELL: [&str; 8] = [
    "New folder",
    "New file…",
    "Paste",
    "Refresh",
    "Sort by",
    "Copy folder path",
    "Open in external terminal",
    "Open in Editor",
];

fn folder_menu() -> ShellMenu {
    let new = MenuItem {
        kind: ItemKind::Submenu(Submenu::Filled(vec![
            shell_item(60, "&Folder", Group::Other),
            shell_item(61, "Text Document", Group::Other),
        ])),
        ..shell_item(6, "Ne&w", Group::Other)
    };
    let properties = MenuItem::new(
        ItemId::Shell {
            command: 12,
            verb: Some("properties".to_owned()),
        },
        "&Properties",
        Group::Other,
    );
    ShellMenu {
        items: vec![
            shell_item(9, "Open in Terminal", Group::Open),
            MenuItem::separator(Group::Open),
            new,
            MenuItem::separator(Group::Other),
            properties,
        ],
    }
}

fn rig_in_empty_folder(cx: &mut TestAppContext) -> Rig {
    let fs = fake();
    let state = AppState::new(fs.location("dest"));
    rig_on(cx, true, (fs, state))
}

impl Rig {
    pub(super) fn empty_spot(&self, cx: &mut TestAppContext) -> Point<Pixels> {
        let pane = self.pane;
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            let list = window.find(("list", pane.get())).bounds();
            // Beside the selection bar, which sits over the middle of the list's foot.
            point(list.left() + px(20.), list.bottom() - px(12.))
        })
        .expect("window")
    }

    pub(super) fn right_down_at(&self, cx: &mut TestAppContext, position: Point<Pixels>) {
        self.right_down_at_with(cx, position, Modifiers::default());
    }

    fn right_down_at_with(
        &self,
        cx: &mut TestAppContext,
        position: Point<Pixels>,
        modifiers: Modifiers,
    ) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            let event = MouseDownEvent {
                button: MouseButton::Right,
                position,
                modifiers,
                click_count: 1,
                first_mouse: false,
            };
            window.dispatch_event(event.to_platform_input(), cx);
        })
        .expect("window");
        cx.run_until_parked();
        self.frame(cx);
    }

    pub(super) fn open_background(&self, cx: &mut TestAppContext) {
        let spot = self.empty_spot(cx);
        self.right_down_at(cx, spot);
        self.wait(cx, 160);
    }

    fn open_extended_background(&self, cx: &mut TestAppContext) {
        let spot = self.empty_spot(cx);
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        self.right_down_at_with(cx, spot, shift);
        self.wait(cx, 160);
    }

    fn cursor(&self, cx: &mut TestAppContext) -> u64 {
        self.view.read_with(cx, |view, _| {
            view.browser.state().active_tab().view().cursor
        })
    }

    fn menu_item(&self, cx: &mut TestAppContext, text: &str) -> Option<MenuItem> {
        self.view.update(cx, |view, cx| {
            let menu = view.shell_menu_view()?.read(cx).menu().clone();
            find(&menu.items, text)
        })
    }

    fn choose(&self, cx: &mut TestAppContext, filter: &str) {
        self.type_text(cx, filter);
        self.press(cx, "enter");
        settle(cx, &self.view);
    }

    fn prompt_open(&self, cx: &mut TestAppContext) -> bool {
        self.view.read_with(cx, |view, _| view.prompt.is_some())
    }

    fn cursor_name(&self, cx: &mut TestAppContext) -> Option<String> {
        self.view.read_with(cx, |view, _| {
            let tab = view.browser.state().active_tab();
            tab.listing()
                .and_then(|listing| listing.get(tab.view().cursor))
                .map(|entry| entry.name.clone())
        })
    }

    fn exists(&self, path: &str) -> bool {
        use navo_fs::Provider as _;
        self.fs.metadata(&self.fs.location(path)).is_ok()
    }
}

fn find(items: &[MenuItem], text: &str) -> Option<MenuItem> {
    items.iter().find_map(|item| {
        if item.text == text {
            return Some(item.clone());
        }
        item.children().and_then(|children| find(children, text))
    })
}

#[gpui_kit::test]
fn a_right_click_below_the_rows_opens_the_folder_menu(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.open_background(cx);
    assert_eq!(rig.rows(cx), NATIVE_ROWS);
    assert_eq!(
        rig.target(cx),
        Some(MenuTarget::Background(rig.location("home")))
    );
    assert!(rig.shell.backgrounds.borrow().is_empty());
    assert!(rig.shell.opened.borrow().is_empty());
}

#[gpui_kit::test]
fn the_folder_menu_names_the_folder_and_its_item_count(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.open_background(cx);
    assert_eq!(rig.context_line(cx).as_deref(), Some("home · 2 items"));
}

#[gpui_kit::test]
fn a_right_click_on_the_empty_area_keeps_the_cursor_and_marks(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "insert");
    assert_eq!((rig.marked(cx), rig.cursor(cx)), (vec![0], 1));
    rig.open_background(cx);
    assert!(rig.is_open(cx));
    assert_eq!((rig.marked(cx), rig.cursor(cx)), (vec![0], 1));
    rig.press(cx, "escape");
    rig.wait(cx, 500);
    assert_eq!((rig.marked(cx), rig.cursor(cx)), (vec![0], 1));
}

#[gpui_kit::test]
fn a_right_click_in_an_empty_folder_opens_the_folder_menu(cx: &mut TestAppContext) {
    let rig = rig_in_empty_folder(cx);
    rig.open_background(cx);
    assert!(rig.is_open(cx));
    assert_eq!(
        rig.target(cx),
        Some(MenuTarget::Background(rig.location("dest")))
    );
    assert!(rig.shell.backgrounds.borrow().is_empty());
    assert_eq!(rig.context_line(cx).as_deref(), Some("dest · 0 items"));
}

#[gpui_kit::test]
fn the_menu_key_in_an_empty_folder_opens_the_folder_menu(cx: &mut TestAppContext) {
    let rig = rig_in_empty_folder(cx);
    rig.press(cx, "menu");
    rig.wait(cx, 160);
    assert_eq!(rig.rows(cx), NATIVE_ROWS);
    assert_eq!(
        rig.target(cx),
        Some(MenuTarget::Background(rig.location("dest")))
    );
    assert!(rig.shell.backgrounds.borrow().is_empty());
}

#[gpui_kit::test]
fn a_long_right_press_on_a_row_still_opens_the_item_menu(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.right_button(cx, 1, true);
    rig.wait(cx, 560);
    assert!(rig.is_open(cx));
    assert_eq!(
        rig.target(cx),
        Some(MenuTarget::Items(vec![rig.location("home/a.txt")]))
    );
    assert!(rig.shell.opened.borrow().is_empty());
    assert!(rig.shell.backgrounds.borrow().is_empty());
}

#[gpui_kit::test]
fn shift_right_click_background_keeps_native_root_and_fills_windows_child(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.open_extended_background(cx);
    assert_eq!(rig.rows(cx), NATIVE_ROWS);
    assert_eq!(rig.rows_in(cx, 1), ["Loading Windows options…"]);
    rig.answer(cx, Ok(folder_menu()));
    assert_eq!(rig.rows(cx), NATIVE_ROWS);
    assert_eq!(
        rig.rows_in(cx, 1),
        ["Open in Terminal", "-", "New", "-", "Properties"]
    );
}

#[gpui_kit::test]
fn without_a_windows_menu_the_folder_menu_lists_every_navo_item(cx: &mut TestAppContext) {
    let rig = rig_with(cx, false, &[]);
    rig.open_background(cx);
    assert_eq!(rig.rows(cx), NATIVE_ROWS_NO_SHELL);
}

#[gpui_kit::test]
fn a_windows_new_item_is_invoked_on_the_folder_menu(cx: &mut TestAppContext) {
    let rig = rig(cx);
    *rig.shell.answer.borrow_mut() = Some(Ok(folder_menu()));
    rig.open_extended_background(cx);
    rig.choose(cx, "text document");
    rig.wait(cx, 50);
    let text_document = ItemId::Shell {
        command: 61,
        verb: None,
    };
    assert_eq!(*rig.shell.invoked.borrow(), [text_document]);
}

#[gpui_kit::test]
fn paste_looks_disabled_with_nothing_to_paste(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.open_background(cx);
    let paste = rig.menu_item(cx, "Paste").expect("a Paste item");
    assert!(!paste.enabled);
}

#[gpui_kit::test]
fn a_folder_outside_the_windows_shell_has_no_properties(cx: &mut TestAppContext) {
    let rig = rig_with(cx, false, &[]);
    rig.open_background(cx);
    assert!(rig.menu_item(cx, "Properties").is_none());
}

#[gpui_kit::test]
fn sort_by_checks_the_current_order_and_changes_it(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.open_background(cx);
    let checked = |rig: &Rig, cx: &mut TestAppContext, text| {
        rig.menu_item(cx, text).is_some_and(|item| item.checked)
    };
    assert!(checked(&rig, cx, "Name ↑"));
    assert!(!checked(&rig, cx, "Date"));
    rig.type_text(cx, "date");
    assert_eq!(rig.rows(cx), ["Sort by › Date"]);
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    let sort = rig.view.read_with(cx, |view, _| {
        let tab = view.browser.state().active_tab().id();
        view.browser.sort_key(tab).by
    });
    assert_eq!(sort, SortBy::Date);
}

#[gpui_kit::test]
fn choosing_the_checked_order_reverses_it_and_the_menu_says_so(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.open_background(cx);
    rig.choose(cx, "name");
    let descending = rig.view.read_with(cx, |view, _| {
        let tab = view.browser.state().active_tab().id();
        view.browser.sort_key(tab).descending
    });
    assert!(descending);
    rig.open_background(cx);
    let name = rig
        .menu_item(cx, "Name ↓")
        .expect("the reversed order on Name");
    assert!(name.checked);
}

#[gpui_kit::test]
fn paste_is_enabled_when_the_clipboard_holds_files(cx: &mut TestAppContext) {
    let fs = fake();
    let clipboard = FakeClipboard::default();
    *clipboard.held.lock().unwrap() = Some(ClipboardFiles {
        items: vec![fs.location("dest")],
        effect: ClipboardEffect::Copy,
    });
    let shared: Arc<dyn FileClipboardService> = Arc::new(clipboard);
    let options = crate::window_view::StartOptions {
        file_clipboard: Some(shared),
        ..options_for(fs.clone(), two_panes(&fs))
    };
    let rig = rig_from(cx, true, (fs, options));
    rig.open_background(cx);
    let paste = rig.menu_item(cx, "Paste").expect("a Paste item");
    assert!(paste.enabled);
}

#[gpui_kit::test]
fn copy_folder_path_puts_the_folder_on_the_clipboard(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.open_background(cx);
    rig.choose(cx, "copy folder path");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(rig.location("home").as_str().to_owned()));
}

#[gpui_kit::test]
fn new_folder_from_the_folder_menu_asks_for_a_name(cx: &mut TestAppContext) {
    let rig = rig_in_empty_folder(cx);
    rig.open_background(cx);
    rig.choose(cx, "new folder");
    assert!(rig.prompt_open(cx));
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(rig.exists("dest/New folder"));
}

#[gpui_kit::test]
fn new_file_from_the_folder_menu_creates_and_selects_the_file(cx: &mut TestAppContext) {
    let rig = rig_in_empty_folder(cx);
    rig.open_background(cx);
    rig.choose(cx, "new file");
    assert!(rig.prompt_open(cx));
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    rig.frame(cx);
    assert!(!rig.prompt_open(cx));
    assert!(rig.exists("dest/New file.txt"));
    assert_eq!(rig.cursor_name(cx).as_deref(), Some("New file.txt"));
}

#[gpui_kit::test]
fn shift_f7_names_the_new_file_with_the_stem_selected(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "shift-f7");
    assert!(rig.prompt_open(cx));
    type_in(cx, rig.window, &rig.view, "notes");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    rig.frame(cx);
    assert!(rig.exists("home/notes.txt"));
    assert_eq!(rig.cursor_name(cx).as_deref(), Some("notes.txt"));
}

#[gpui_kit::test]
fn escape_cancels_the_new_file_name(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "shift-f7");
    rig.press(cx, "escape");
    settle(cx, &rig.view);
    assert!(!rig.prompt_open(cx));
    assert!(!rig.exists("home/New file.txt"));
    assert!(rig.list_has_focus(cx));
}

#[gpui_kit::test]
fn a_new_file_name_that_is_already_here_is_refused(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "shift-f7");
    type_in(cx, rig.window, &rig.view, "a");
    rig.press(cx, "enter");
    assert!(rig.prompt_open(cx));
    let error = cx
        .update_window(rig.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("error").map(|found| found.visible())
        })
        .expect("window");
    assert_eq!(error, Some(true));
    let size = {
        use navo_fs::Provider as _;
        rig.fs
            .metadata(&rig.fs.location("home/a.txt"))
            .map(|e| e.size)
    };
    assert_eq!(size.ok(), Some(3));
}

impl Rig {
    pub(super) fn use_windows_button(&self, cx: &mut TestAppContext) {
        self.pick_right_button(cx, 1);
    }

    fn use_tc_button(&self, cx: &mut TestAppContext) {
        self.pick_right_button(cx, 0);
    }

    fn pick_right_button(&self, cx: &mut TestAppContext, pick: usize) {
        self.view.update(cx, |view, cx| {
            let pick = Change {
                field: Field::RightButton,
                value: Value::Pick(pick),
            };
            view.values = view.values.with(&pick);
            cx.notify();
        });
        self.frame(cx);
    }
}

#[gpui_kit::test]
fn in_windows_mode_a_right_click_opens_the_item_menu_on_release(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.use_windows_button(cx);
    rig.right_button(cx, 1, true);
    rig.wait(cx, 560);
    assert!(!rig.is_open(cx));
    rig.right_button(cx, 1, false);
    rig.wait(cx, 160);
    assert!(rig.is_open(cx));
    assert_eq!(
        rig.target(cx),
        Some(MenuTarget::Items(vec![rig.location("home/a.txt")]))
    );
    assert!(rig.shell.opened.borrow().is_empty());
    assert!(rig.shell.backgrounds.borrow().is_empty());
}

#[gpui_kit::test]
fn in_windows_mode_an_unmarked_row_joins_the_marks_and_a_drag_marks_nothing(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx);
    rig.use_windows_button(cx);
    rig.press(cx, "insert");
    assert_eq!(rig.marked(cx), [0]);
    rig.right_button(cx, 1, true);
    rig.right_drag_to(cx, 0);
    rig.right_button(cx, 0, false);
    rig.wait(cx, 160);
    assert!(!rig.is_open(cx));
    assert_eq!(rig.marked(cx), [0]);
}

#[gpui_kit::test]
fn a_settings_reload_does_not_change_a_press_in_progress(cx: &mut TestAppContext) {
    let tc = rig(cx);
    tc.right_button(cx, 1, true);
    tc.use_windows_button(cx);
    tc.wait(cx, 560);
    assert!(tc.is_open(cx));

    let windows = rig(cx);
    windows.use_windows_button(cx);
    windows.right_button(cx, 1, true);
    windows.use_tc_button(cx);
    windows.wait(cx, 560);
    assert!(!windows.is_open(cx));
    windows.right_button(cx, 1, false);
    windows.wait(cx, 160);
    assert!(windows.is_open(cx));
}

#[gpui_kit::test]
fn the_folder_menu_is_the_same_in_both_right_button_modes(cx: &mut TestAppContext) {
    for windows in [false, true] {
        let rig = rig(cx);
        if windows {
            rig.use_windows_button(cx);
            let probe = super::rig(cx);
            probe.use_windows_button(cx);
            probe.right_button(cx, 1, true);
            probe.wait(cx, 560);
            assert!(!probe.is_open(cx), "no long-press menu in Windows mode");
        }
        rig.open_background(cx);
        assert!(rig.is_open(cx));
        assert_eq!(
            rig.target(cx),
            Some(MenuTarget::Background(rig.location("home")))
        );
        assert!(rig.shell.backgrounds.borrow().is_empty());
        assert!(rig.shell.opened.borrow().is_empty());
        assert_eq!(rig.context_line(cx).as_deref(), Some("home · 2 items"));
    }
}

fn two_pane_clipboard_rig(cx: &mut TestAppContext) -> (Rig, navo_core::PaneId, navo_core::PaneId) {
    use navo_core::{Command, Direction, apply};

    let fs = fake();
    fs.add_file("home/copy_me.txt", 4);
    fs.add_folder("dest");
    fs.add_file("dest/existing.txt", 4);
    let mut state = AppState::new(fs.location("home"));
    let _ = apply(
        &mut state,
        &Command::LayoutSplit {
            direction: Direction::Right,
        },
    );
    let _ = apply(
        &mut state,
        &Command::PaneNavigate {
            location: fs.location("dest"),
        },
    );
    let _ = apply(
        &mut state,
        &Command::LayoutFocus {
            direction: Direction::Left,
        },
    );
    let shared: Arc<dyn FileClipboardService> = Arc::new(FakeClipboard::default());
    let options = crate::window_view::StartOptions {
        file_clipboard: Some(shared),
        ..options_for(fs.clone(), state)
    };
    let rig = rig_from(cx, true, (fs, options));
    rig.use_windows_button(cx);
    let panes = rig.view.read_with(cx, |view, _| view.panes());
    assert_eq!(panes.len(), 2);
    (rig, panes[0], panes[1])
}

#[gpui_kit::test]
fn post_confirm_dialog_right_click_inactive_pane_background_focuses_menu_filter(
    cx: &mut TestAppContext,
) {
    use gpui_kit::Focusable as _;

    let (rig, left_pane, right_pane) = two_pane_clipboard_rig(cx);
    let menu_filter_focused = |cx: &mut TestAppContext| {
        cx.update_window(rig.window, |_, window, cx| {
            rig.view
                .read(cx)
                .shell_menu_view()
                .map(|menu| menu.read(cx).focus_handle(cx).is_focused(window))
        })
        .expect("window")
    };
    let right_bg_spot = |cx: &mut TestAppContext| {
        cx.update_window(rig.window, |_, window, cx| {
            window.render_frame(cx);
            let list = window.find(("list", right_pane.get())).bounds();
            point(list.left() + px(20.), list.bottom() - px(60.))
        })
        .expect("window")
    };

    // Baseline: before ConfirmDialog, right-clicking inactive right pane background focuses filter.
    let pre_spot = right_bg_spot(cx);
    rig.right_down_at(cx, pre_spot);
    rig.right_up_at(cx, pre_spot);
    rig.wait(cx, 160);
    assert_eq!(menu_filter_focused(cx), Some(true));
    rig.press(cx, "escape");
    rig.press(cx, "tab");

    // 1. Trigger ConfirmDialog op (Copy to other pane) on left pane (`a.txt` -> `dest`) and confirm.
    rig.press(cx, "down");
    rig.press(cx, "f5");
    settle(cx, &rig.view);
    rig.frame(cx);
    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_some())
    );
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    rig.frame(cx);
    assert!(rig.exists("dest/a.txt"));

    // Put `copy_me.txt` on clipboard via normal Copy in menu on left pane.
    rig.press(cx, "down");
    rig.press(cx, "menu");
    rig.choose(cx, "copy");
    rig.frame(cx);

    // 2. Right-click inactive right pane background: filter must stay focused for Paste + Enter.
    let right_bg = right_bg_spot(cx);
    rig.right_down_at(cx, right_bg);
    rig.right_up_at(cx, right_bg);
    rig.wait(cx, 160);
    assert!(rig.is_open(cx));
    assert_eq!(
        rig.view
            .read_with(cx, |view, _| view.browser.state().focused_pane()),
        right_pane
    );
    assert_eq!(menu_filter_focused(cx), Some(true));
    assert_ne!(left_pane, right_pane);
    rig.type_text(cx, "Paste");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(rig.exists("dest/copy_me.txt"));
}
