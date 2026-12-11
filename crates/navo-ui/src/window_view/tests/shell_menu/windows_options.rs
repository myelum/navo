//! CM8 contract tests: `Windows options` lazy pending child submenu, `Shift+Right-Click` auto-open,
//! nested `path[1..]` mapping, keyboard navigation, slow/failed/retry/classic isolation, and
//! stale-session isolation across dismiss + reopen on another pane/target.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext as _, Modifiers, TestAppContext};
use navo_core::OpKind;
use navo_core::shell_menu::{
    Group, ItemId, NavoAction, Row, ShellMenu, Submenu, rows as menu_rows,
};
use navo_fs::Capabilities;

use super::super::shell_menu::{
    MenuTarget, Reply, ScreenSpot, ShellHealth, ShellMenuProvider, ShellMenuSession,
};
use super::super::{StartOptions, fake, open_options, options_for, settle, two_panes};
use super::target_matrix::{CustomFs, two_pane_state};
use super::{
    NATIVE_FILE_ROWS, NATIVE_FILE_ROWS_NO_SHELL, open_by_key, open_extended, rig, rig_from,
    rig_with, shell_item, windows_menu,
};

#[gpui_kit::test]
fn ordinary_open_places_windows_options_last_with_zero_shell_calls_and_hides_without_provider(
    cx: &mut TestAppContext,
) {
    let with_shell = open_by_key(cx);
    let rows = with_shell.rows(cx);
    assert_eq!(rows, NATIVE_FILE_ROWS);
    assert_eq!(rows.last().map(String::as_str), Some("Windows options"));
    assert!(with_shell.rows_in(cx, 1).is_empty());
    assert!(with_shell.shell.opened.borrow().is_empty());

    let without_shell = rig_with(cx, false, &[]);
    without_shell.press(cx, "down");
    without_shell.press(cx, "menu");
    assert_eq!(without_shell.rows(cx), NATIVE_FILE_ROWS_NO_SHELL);
    assert!(
        !without_shell
            .rows(cx)
            .iter()
            .any(|r| r == "Windows options")
    );
}

#[gpui_kit::test]
fn windows_options_is_hidden_on_virtual_sftp_targets_even_with_shell_provider(
    cx: &mut TestAppContext,
) {
    let inner = fake();
    let sftp_id = navo_fs::remote::provider_id();
    let caps = Capabilities {
        write: true,
        watch: false,
        recycle: false,
        rename: true,
    };
    let provider = Arc::new(CustomFs::new(sftp_id, caps, inner.clone()));
    let left = provider.location("home");
    let right = provider.location("dest");
    let mut options = options_for(inner.clone(), two_pane_state(left, right));
    options.provider = provider;
    let rig = rig_from(cx, true, (inner, options));

    rig.press(cx, "down");
    rig.press(cx, "menu");
    assert!(!rig.rows(cx).iter().any(|row| row == "Windows options"));
    assert!(rig.shell.opened.borrow().is_empty());
}

#[gpui_kit::test]
fn opening_windows_options_on_demand_shows_loading_then_fills_child_without_touching_root(
    cx: &mut TestAppContext,
) {
    let rig = open_by_key(cx);
    assert!(rig.shell.opened.borrow().is_empty());

    // Jump to the last row (`Windows options`) and expand it via Right arrow.
    rig.press(cx, "end");
    rig.press(cx, "right");
    assert_eq!(rig.shell.opened.borrow().len(), 1);
    assert_eq!(*rig.shell.extended.borrow(), [false]);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(rig.rows_in(cx, 1), ["Loading Windows options…"]);

    // Delayed reply populates only the child; native root rows never move or reorder.
    rig.answer(cx, Ok(windows_menu()));
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(rig.rows_in(cx, 1), ["Open", "7-Zip", "Send to", "Cut"]);
}

#[gpui_kit::test]
fn shift_right_click_opens_native_root_with_windows_options_loading_immediately(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx);
    rig.use_windows_button(cx);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    rig.right_button_with(cx, (1, true), shift);
    rig.right_button_with(cx, (1, false), shift);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(rig.rows_in(cx, 1), ["Loading Windows options…"]);
    assert_eq!(*rig.shell.extended.borrow(), [true]);
}

#[gpui_kit::test]
fn keyboard_left_and_escape_close_windows_child_before_dismissing_native_root(
    cx: &mut TestAppContext,
) {
    let rig = open_extended(cx);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(rig.rows_in(cx, 1), ["Loading Windows options…"]);

    // Left closes the Windows options child back to the native root.
    rig.press(cx, "left");
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert!(rig.rows_in(cx, 1).is_empty());
    assert!(rig.is_open(cx));

    // Reopen Windows options with End + Enter while still loading; does not re-open provider.
    rig.press(cx, "end");
    rig.press(cx, "enter");
    assert_eq!(rig.shell.opened.borrow().len(), 1);
    assert_eq!(rig.rows_in(cx, 1), ["Loading Windows options…"]);

    // First Escape closes the child; second Escape dismisses the menu and restores list focus.
    rig.press(cx, "escape");
    assert!(rig.is_open(cx));
    assert!(rig.rows_in(cx, 1).is_empty());
    rig.press(cx, "escape");
    assert!(!rig.is_open(cx));
    assert!(rig.list_has_focus(cx));
}

#[gpui_kit::test]
fn nested_submenu_fill_and_invocation_map_path_tail_to_live_session(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    rig.answer(cx, Ok(windows_menu()));
    assert_eq!(rig.rows_in(cx, 1), ["Open", "7-Zip", "Send to", "Cut"]);

    // Navigate inside level 1 (`Windows options`): Open (0) -> 7-Zip (1) -> Send to (2), open it.
    rig.press(cx, "down");
    rig.press(cx, "down");
    rig.press(cx, "right");
    // Must ask the shell session for `[2]`, NOT `[windows_root_idx, 2]`.
    assert_eq!(*rig.shell.asked.borrow(), [vec![2]]);

    // Fill `[2]` and invoke the nested `Documents` command directly from level 2.
    let documents = Submenu::Filled(vec![shell_item(50, "Documents", Group::Share)]);
    rig.shell.fills.borrow_mut().insert(vec![2], documents);
    rig.wait(cx, 50);
    assert_eq!(rig.rows_in(cx, 2), ["Documents"]);
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert_eq!(
        *rig.shell.invoked.borrow(),
        [ItemId::Shell {
            command: 50,
            verb: None
        }]
    );
    assert!(!rig.is_open(cx));
}

#[gpui_kit::test]
fn retry_after_open_failure_reloads_only_windows_options_child(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    rig.answer(cx, Err("Extension crashed".to_owned()));
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(
        rig.rows_in(cx, 1),
        ["Could not load Windows options", "Classic menu", "Retry"]
    );

    // Move from `Classic menu` (index 1) to `Retry` (index 2) inside level 1 and press Enter.
    *rig.shell.answer.borrow_mut() = None;
    rig.press(cx, "down");
    rig.press(cx, "enter");
    assert_eq!(rig.shell.opened.borrow().len(), 2);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(rig.rows_in(cx, 1), ["Loading Windows options…"]);

    rig.answer(cx, Ok(windows_menu()));
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(rig.rows_in(cx, 1), ["Open", "7-Zip", "Send to", "Cut"]);
}

type OpenSlot = Rc<RefCell<Option<Result<ShellMenu, String>>>>;

/// Provider that gives each `open()` call its own independent reply slot so tests can release a
/// stale reply after dismissing and reopening on a different pane/target.
#[derive(Default)]
struct PerCallShell {
    slots: RefCell<Vec<OpenSlot>>,
    invoked: Rc<RefCell<Vec<(usize, ItemId)>>>,
    live: Rc<Cell<usize>>,
}

struct PerCallProvider(Rc<PerCallShell>);

struct PerCallSession {
    call_index: usize,
    menu: ShellMenu,
    invoked: Rc<RefCell<Vec<(usize, ItemId)>>>,
    live: Rc<Cell<usize>>,
}

impl Drop for PerCallSession {
    fn drop(&mut self) {
        self.live.set(self.live.get() - 1);
    }
}

impl ShellMenuSession for PerCallSession {
    fn menu(&self) -> &ShellMenu {
        &self.menu
    }

    fn fill(&self, _: &[usize]) -> Reply<Submenu> {
        Box::new(|| None)
    }

    fn prefill(&self, _: &[usize]) -> Reply<Submenu> {
        Box::new(|| None)
    }

    fn invoke(&self, id: &ItemId, _: ScreenSpot) -> Reply<()> {
        self.invoked
            .borrow_mut()
            .push((self.call_index, id.clone()));
        Box::new(|| Some(Ok(())))
    }

    fn classic(&self, _: ScreenSpot) -> Reply<()> {
        Box::new(|| Some(Ok(())))
    }
}

impl ShellMenuProvider for PerCallProvider {
    fn open(&self, _: &MenuTarget, _: bool) -> Reply<Box<dyn ShellMenuSession>> {
        let slot = Rc::new(RefCell::new(None));
        let call_index = self.0.slots.borrow().len();
        self.0.slots.borrow_mut().push(slot.clone());
        let invoked = self.0.invoked.clone();
        let live = self.0.live.clone();
        Box::new(move || {
            let answer = slot.borrow_mut().take()?;
            Some(answer.map(|menu| {
                live.set(live.get() + 1);
                Box::new(PerCallSession {
                    call_index,
                    menu,
                    invoked: invoked.clone(),
                    live: live.clone(),
                }) as Box<dyn ShellMenuSession>
            }))
        })
    }

    fn classic_for(&self, _: &MenuTarget, _: bool, _: ScreenSpot) -> Reply<()> {
        Box::new(|| Some(Ok(())))
    }

    fn health(&self) -> ShellHealth {
        ShellHealth {
            replaced: 0,
            can_read_ahead: true,
        }
    }
}

fn press_in(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, key: &str) {
    cx.update_window(window, |_, win, cx| {
        win.render_frame(cx);
        win.press(key, cx);
    })
    .expect("window");
    cx.run_until_parked();
    cx.update_window(window, |_, win, cx| win.render_frame(cx))
        .expect("window");
}

fn level_rows(
    cx: &mut TestAppContext,
    window: gpui_kit::AnyWindowHandle,
    level: usize,
) -> Vec<String> {
    cx.update_window(window, |_, win, cx| {
        win.render_frame(cx);
        if win.try_find("context-menu").is_none() {
            return Vec::new();
        }
        let mut root = win.within("context-menu");
        if root.try_find(("menu-level", level)).is_none() {
            return Vec::new();
        }
        let lvl = root.within(("menu-level", level));
        (0usize..)
            .map_while(|i| lvl.try_find(("menu-row", i)))
            .map(|r| r.label().unwrap_or("-").to_owned())
            .collect()
    })
    .expect("window")
}

#[gpui_kit::test]
fn late_reply_from_dismissed_menu_cannot_populate_or_invoke_reopened_pane_menu(
    cx: &mut TestAppContext,
) {
    let fs = fake();
    fs.add_file("dest/other.txt", 4);
    let state = two_panes(&fs);
    let shell = Rc::new(PerCallShell::default());
    let provider: Rc<dyn ShellMenuProvider> = Rc::new(PerCallProvider(shell.clone()));
    let options = StartOptions {
        shell_menu: Some(provider),
        ..options_for(fs, state)
    };
    let (window, _view) = open_options(cx, options);

    // 1. Open menu on left pane (`a.txt`), expand Windows options (call #0 pending), then dismiss.
    press_in(cx, window, "down");
    press_in(cx, window, "menu");
    press_in(cx, window, "end");
    press_in(cx, window, "right");
    assert_eq!(shell.slots.borrow().len(), 1);
    assert_eq!(level_rows(cx, window, 1), ["Loading Windows options…"]);
    press_in(cx, window, "escape");
    press_in(cx, window, "escape");
    assert!(level_rows(cx, window, 0).is_empty());

    // 2. Switch to right pane (`dest/other.txt`), open menu and expand Windows options (call #1).
    press_in(cx, window, "tab");
    press_in(cx, window, "menu");
    press_in(cx, window, "end");
    press_in(cx, window, "right");
    assert_eq!(shell.slots.borrow().len(), 2);
    assert_eq!(level_rows(cx, window, 1), ["Loading Windows options…"]);

    // 3. Release stale reply #0 with a distinctive verb; menu #1 must ignore it completely.
    let stale_menu = ShellMenu {
        items: vec![shell_item(901, "Stale Vendor Verb", Group::Extensions)],
    };
    *shell.slots.borrow()[0].borrow_mut() = Some(Ok(stale_menu));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(60));
    cx.run_until_parked();
    assert_eq!(level_rows(cx, window, 1), ["Loading Windows options…"]);
    assert_eq!(shell.live.get(), 0);

    // 4. Release fresh reply #1; only the fresh verb populates and invokes on call #1.
    let fresh_menu = ShellMenu {
        items: vec![shell_item(902, "Fresh Vendor Verb", Group::Extensions)],
    };
    *shell.slots.borrow()[1].borrow_mut() = Some(Ok(fresh_menu));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(60));
    cx.run_until_parked();
    assert_eq!(level_rows(cx, window, 1), ["Fresh Vendor Verb"]);
    press_in(cx, window, "enter");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(
        *shell.invoked.borrow(),
        [(
            1,
            ItemId::Shell {
                command: 902,
                verb: None
            }
        )]
    );
}

#[gpui_kit::test]
fn typing_copy_and_delete_with_filled_windows_options_ranks_native_actions_first(
    cx: &mut TestAppContext,
) {
    let rig = open_extended(cx);
    let shell_menu = ShellMenu {
        items: vec![
            shell_item(10, "Copy as path", Group::Other),
            shell_item(11, "&Copy", Group::Other),
            shell_item(12, "&Delete", Group::Other),
        ],
    };
    rig.answer(cx, Ok(shell_menu));
    assert_eq!(rig.rows_in(cx, 1), ["Copy as path", "Copy", "Delete"]);

    let live_menu = rig
        .view
        .read_with(cx, |view, _| view.shell_menu_view())
        .expect("menu open")
        .read_with(cx, |menu, _| menu.menu().clone());
    let first_id = |query: &str| {
        menu_rows(&live_menu, &[], query)
            .into_iter()
            .find_map(|row| match row {
                Row::Item(item) => Some(item.id),
                Row::Separator => None,
            })
            .expect("matched item")
    };
    assert_eq!(
        first_id("copy"),
        ItemId::Action("file_list::ClipboardCopy"),
        "native Copy must rank ahead of Windows options > Copy as path / Copy"
    );
    assert_eq!(
        first_id("copy to"),
        ItemId::Navo(NavoAction::Copy),
        "native Copy to other pane must rank first"
    );
    assert_eq!(
        first_id("copy path"),
        ItemId::Navo(NavoAction::CopyPath),
        "native Copy path must rank ahead of Windows options > Copy as path"
    );
    assert_eq!(
        first_id("delete"),
        ItemId::Navo(NavoAction::Delete),
        "native Delete must rank ahead of Windows options > Delete"
    );

    rig.type_text(cx, "copy");
    assert_eq!(
        rig.rows(cx),
        [
            "Copy",
            "Copy to other pane",
            "Copy path",
            "Windows options › Copy as path",
            "Windows options › Copy",
        ]
    );

    // Replace query with "delete" and press Enter -> runs Navo's Recycle confirm, never shell Delete.
    rig.press(cx, "backspace");
    rig.press(cx, "backspace");
    rig.press(cx, "backspace");
    rig.press(cx, "backspace");
    rig.type_text(cx, "delete");
    assert_eq!(rig.rows(cx), ["Delete", "Windows options › Delete"]);
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(
        rig.shell.invoked.borrow().is_empty(),
        "typing delete + Enter must never invoke raw Windows shell Delete"
    );
    let pending_kind = rig.view.read_with(cx, |view, _| {
        view.browser.pending().map(|pending| pending.plan.kind)
    });
    assert_eq!(pending_kind, Some(OpKind::Recycle));
}

#[gpui_kit::test]
fn retry_does_not_discard_a_ready_windows_options_session(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    rig.answer(cx, Ok(windows_menu()));
    assert_eq!(rig.shell.opened.borrow().len(), 1);
    assert_eq!(rig.shell.live.get(), 1);

    cx.update_window(rig.window, |_, window, cx| {
        rig.view
            .update(cx, |view, cx| view.retry_shell_menu(window, cx));
    })
    .expect("window");
    cx.run_until_parked();
    assert_eq!(
        rig.shell.opened.borrow().len(),
        1,
        "retry on a Ready session must not re-open provider"
    );
    assert_eq!(rig.shell.live.get(), 1);
    assert_eq!(rig.rows_in(cx, 1), ["Open", "7-Zip", "Send to", "Cut"]);
}
