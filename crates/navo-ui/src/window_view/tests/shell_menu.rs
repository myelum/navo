use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, InputEvent as _, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, TestAppContext, point, px,
};
use navo_core::shell_menu::{Group, ItemId, ItemKind, MenuItem, ShellMenu, Submenu};
use navo_core::{Location, OpKind, PaneId};
use navo_fs::FakeFs;

use super::super::shell_menu::{
    MenuTarget, OpenWithProvider, Reply, ScreenSpot, ShellHealth, ShellMenuProvider,
    ShellMenuSession,
};
use super::super::{NavoWindow, StartOptions};
use super::{fake, open_options, settle, two_panes};

#[derive(Default)]
struct Shell {
    answer: RefCell<Option<Result<ShellMenu, String>>>,
    opened: RefCell<Vec<Vec<Location>>>,
    backgrounds: RefCell<Vec<Location>>,
    extended: RefCell<Vec<bool>>,
    fills: RefCell<HashMap<Vec<usize>, Submenu>>,
    asked: RefCell<Vec<Vec<usize>>>,
    prefilled: RefCell<Vec<Vec<usize>>>,
    invoked: RefCell<Vec<ItemId>>,
    invoke_error: RefCell<Option<String>>,
    classic: Cell<usize>,
    classic_for: Cell<usize>,
    classic_extended: RefCell<Vec<bool>>,
    classic_for_error: RefCell<Option<String>>,
    classic_for_open: Cell<bool>,
    live: Cell<usize>,
    replaced: Cell<u64>,
    is_read_ahead_blocked: Cell<bool>,
    open_with: OnceCell<Rc<open_with::FakeOpenWith>>,
    properties: RefCell<Vec<(Location, Option<isize>)>>,
    properties_error: RefCell<Option<String>>,
}

impl Shell {
    fn session(self: &Rc<Self>) -> Option<Result<FakeSession, String>> {
        let answer = self.answer.borrow().clone()?;
        Some(answer.map(|menu| {
            self.live.set(self.live.get() + 1);
            FakeSession {
                menu,
                shell: self.clone(),
            }
        }))
    }
}

struct FakeProvider(Rc<Shell>);

struct FakeSession {
    menu: ShellMenu,
    shell: Rc<Shell>,
}

impl FakeProvider {
    fn reply(&self) -> Reply<Box<dyn ShellMenuSession>> {
        let shell = self.0.clone();
        let ready = RefCell::new(shell.session());
        Box::new(move || {
            let answer = ready.borrow_mut().take().or_else(|| shell.session())?;
            Some(answer.map(|session| Box::new(session) as Box<dyn ShellMenuSession>))
        })
    }
}

impl ShellMenuProvider for FakeProvider {
    fn open(&self, target: &MenuTarget, extended: bool) -> Reply<Box<dyn ShellMenuSession>> {
        match target {
            MenuTarget::Items(items) => self.0.opened.borrow_mut().push(items.clone()),
            MenuTarget::Background(folder) => self.0.backgrounds.borrow_mut().push(folder.clone()),
        }
        self.0.extended.borrow_mut().push(extended);
        self.reply()
    }

    fn classic_for(&self, _: &MenuTarget, extended: bool, _: ScreenSpot) -> Reply<()> {
        self.0.classic_for.set(self.0.classic_for.get() + 1);
        self.0.classic_extended.borrow_mut().push(extended);
        let error = self.0.classic_for_error.borrow().clone();
        let shell = self.0.clone();
        Box::new(move || (!shell.classic_for_open.get()).then(|| error.clone().map_or(Ok(()), Err)))
    }

    fn health(&self) -> ShellHealth {
        ShellHealth {
            replaced: self.0.replaced.get(),
            can_read_ahead: !self.0.is_read_ahead_blocked.get(),
        }
    }

    fn open_with(&self) -> Option<&dyn OpenWithProvider> {
        self.0
            .open_with
            .get()
            .map(|provider| provider.as_ref() as &dyn OpenWithProvider)
    }

    fn open_properties(&self, target: &Location, hwnd: Option<isize>) -> Reply<()> {
        self.0.properties.borrow_mut().push((target.clone(), hwnd));
        let error = self.0.properties_error.borrow().clone();
        Box::new(move || Some(error.clone().map_or(Ok(()), Err)))
    }
}

impl Drop for FakeSession {
    fn drop(&mut self) {
        self.shell.live.set(self.shell.live.get() - 1);
    }
}

impl FakeSession {
    fn answer_fill(&self, path: &[usize]) -> Reply<Submenu> {
        let shell = self.shell.clone();
        let path = path.to_vec();
        Box::new(move || shell.fills.borrow().get(&path).cloned().map(Ok))
    }
}

impl ShellMenuSession for FakeSession {
    fn menu(&self) -> &ShellMenu {
        &self.menu
    }

    fn fill(&self, path: &[usize]) -> Reply<Submenu> {
        self.shell.asked.borrow_mut().push(path.to_vec());
        self.answer_fill(path)
    }

    fn prefill(&self, path: &[usize]) -> Reply<Submenu> {
        self.shell.prefilled.borrow_mut().push(path.to_vec());
        self.answer_fill(path)
    }

    fn invoke(&self, id: &ItemId, _: ScreenSpot) -> Reply<()> {
        self.shell.invoked.borrow_mut().push(id.clone());
        let error = self.shell.invoke_error.borrow().clone();
        Box::new(move || Some(error.clone().map_or(Ok(()), Err)))
    }

    fn classic(&self, _: ScreenSpot) -> Reply<()> {
        self.shell.classic.set(self.shell.classic.get() + 1);
        Box::new(|| Some(Ok(())))
    }
}

fn shell_item(command: u32, raw: &str, group: Group) -> MenuItem {
    MenuItem::new(
        ItemId::Shell {
            command,
            verb: None,
        },
        raw,
        group,
    )
}

fn windows_menu() -> ShellMenu {
    let seven_zip = MenuItem {
        kind: ItemKind::Submenu(Submenu::Filled(vec![shell_item(
            30,
            "Extract Here",
            Group::Extensions,
        )])),
        ..shell_item(3, "7-Zip", Group::Extensions)
    };
    let send_to = MenuItem {
        kind: ItemKind::Submenu(Submenu::Lazy),
        ..shell_item(5, "&Send to", Group::Share)
    };
    ShellMenu {
        items: vec![
            shell_item(1, "&Open", Group::Open),
            seven_zip,
            send_to,
            shell_item(7, "Cu&t\tCtrl+X", Group::Edit),
        ],
    }
}

struct Rig {
    fs: Arc<FakeFs>,
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
    shell: Rc<Shell>,
    pane: PaneId,
}

fn rig(cx: &mut TestAppContext) -> Rig {
    rig_with(cx, true, &[])
}

fn rig_with(cx: &mut TestAppContext, has_shell: bool, files: &[&str]) -> Rig {
    let fs = fake();
    for file in files {
        fs.add_file(file, 1);
    }
    let state = two_panes(&fs);
    rig_on(cx, has_shell, (fs, state))
}

fn rig_on(
    cx: &mut TestAppContext,
    has_shell: bool,
    (fs, state): (Arc<FakeFs>, navo_core::AppState),
) -> Rig {
    let options = super::options_for(fs.clone(), state);
    rig_from(cx, has_shell, (fs, options))
}

fn rig_from(
    cx: &mut TestAppContext,
    has_shell: bool,
    (fs, options): (Arc<FakeFs>, StartOptions),
) -> Rig {
    let shell = Rc::new(Shell::default());
    let provider: Rc<dyn ShellMenuProvider> = Rc::new(FakeProvider(shell.clone()));
    let options = StartOptions {
        shell_menu: has_shell.then_some(provider),
        ..options
    };
    let (window, view) = open_options(cx, options);
    let pane = view.read_with(cx, |view, _| view.browser.state().focused_pane());
    Rig {
        fs,
        window,
        view,
        shell,
        pane,
    }
}

impl Rig {
    fn frame(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| window.render_frame(cx))
            .expect("window");
        cx.run_until_parked();
    }

    fn press(&self, cx: &mut TestAppContext, key: &str) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        })
        .expect("window");
        cx.run_until_parked();
        self.frame(cx);
    }

    fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        cx.update_window(self.window, |_, window, cx| window.input(text, cx))
            .expect("window");
        cx.run_until_parked();
        self.frame(cx);
    }

    fn wait(&self, cx: &mut TestAppContext, millis: u64) {
        cx.executor().advance_clock(Duration::from_millis(millis));
        cx.run_until_parked();
        self.frame(cx);
    }

    fn right_button(&self, cx: &mut TestAppContext, row: usize, down: bool) {
        self.right_button_with(cx, (row, down), Modifiers::default());
    }

    fn right_button_with(
        &self,
        cx: &mut TestAppContext,
        (row, down): (usize, bool),
        modifiers: Modifiers,
    ) {
        let pane = self.pane;
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            let bounds = window
                .within(("list", pane.get()))
                .find(("row", row))
                .bounds();
            let position = bounds.center();
            let event = if down {
                MouseDownEvent {
                    button: MouseButton::Right,
                    position,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input()
            } else {
                MouseUpEvent {
                    button: MouseButton::Right,
                    position,
                    modifiers,
                    click_count: 1,
                }
                .to_platform_input()
            };
            window.dispatch_event(event, cx);
        })
        .expect("window");
        cx.run_until_parked();
        self.frame(cx);
    }

    fn right_drag_to(&self, cx: &mut TestAppContext, row: usize) {
        let pane = self.pane;
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            let bounds = window
                .within(("list", pane.get()))
                .find(("row", row))
                .bounds();
            let event = MouseMoveEvent {
                position: bounds.center(),
                pressed_button: Some(MouseButton::Right),
                modifiers: Default::default(),
            };
            window.dispatch_event(event.to_platform_input(), cx);
        })
        .expect("window");
        cx.run_until_parked();
        self.frame(cx);
    }

    fn right_up_at(&self, cx: &mut TestAppContext, position: Point<Pixels>) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            let event = MouseUpEvent {
                button: MouseButton::Right,
                position,
                modifiers: Default::default(),
                click_count: 1,
            };
            window.dispatch_event(event.to_platform_input(), cx);
        })
        .expect("window");
        cx.run_until_parked();
        self.frame(cx);
    }

    fn context_line(&self, cx: &mut TestAppContext) -> Option<String> {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            let root = window.within("context-menu");
            root.try_find(("menu-context", 0usize))
                .and_then(|found| found.label().map(str::to_owned))
        })
        .expect("window")
    }

    fn marked(&self, cx: &mut TestAppContext) -> Vec<u64> {
        self.view.read_with(cx, |view, _| {
            view.browser.state().active_tab().selection().marked()
        })
    }

    fn menu_row_bounds(&self, cx: &mut TestAppContext, row: usize) -> Bounds<Pixels> {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            let mut root = window.within("context-menu");
            let level = root.within(("menu-level", 0usize));
            level.find(("menu-row", row)).bounds()
        })
        .expect("window")
    }

    fn rows(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.rows_in(cx, 0)
    }

    fn rows_in(&self, cx: &mut TestAppContext, level: usize) -> Vec<String> {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            if window.try_find("context-menu").is_none() {
                return Vec::new();
            }
            let mut root = window.within("context-menu");
            if root.try_find(("menu-level", level)).is_none() {
                return Vec::new();
            }
            let level = root.within(("menu-level", level));
            (0usize..)
                .map_while(|index| level.try_find(("menu-row", index)))
                .map(|row| row.label().unwrap_or("-").to_owned())
                .collect()
        })
        .expect("window")
    }

    fn is_open(&self, cx: &mut TestAppContext) -> bool {
        !self.rows(cx).is_empty()
    }

    fn list_has_focus(&self, cx: &mut TestAppContext) -> bool {
        let pane = self.pane;
        let handle = self.view.update(cx, |view, cx| view.handle(pane, cx));
        cx.update_window(self.window, |_, window, _| handle.is_focused(window))
            .expect("window")
    }

    fn pane_error(&self, cx: &mut TestAppContext) -> Option<String> {
        let pane = self.pane;
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .try_find(("pane-error", pane.get()))
                .and_then(|found| found.label().map(str::to_owned))
        })
        .expect("window")
    }

    fn answer(&self, cx: &mut TestAppContext, menu: Result<ShellMenu, String>) {
        *self.shell.answer.borrow_mut() = Some(menu);
        self.wait(cx, 50);
    }

    fn location(&self, name: &str) -> Location {
        self.fs.location(name)
    }

    fn target(&self, cx: &mut TestAppContext) -> Option<MenuTarget> {
        self.view.read_with(cx, |view, _| {
            view.menu_run.as_ref().map(|run| run.target.clone())
        })
    }
}

fn open_by_key(cx: &mut TestAppContext) -> Rig {
    let rig = rig(cx);
    rig.press(cx, "down");
    rig.press(cx, "menu");
    rig.wait(cx, 160);
    rig
}

fn open_extended(cx: &mut TestAppContext) -> Rig {
    let rig = rig(cx);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    rig.right_button_with(cx, (1, true), shift);
    rig.wait(cx, 560);
    rig
}

fn reduce_motion(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
}

#[gpui_kit::test]
fn a_long_right_press_opens_the_menu_for_the_row(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.right_button(cx, 1, true);
    assert!(!rig.is_open(cx));
    rig.wait(cx, 560);
    assert!(rig.is_open(cx));
    assert_eq!(
        rig.target(cx),
        Some(MenuTarget::Items(vec![rig.location("home/a.txt")]))
    );
    assert!(rig.shell.opened.borrow().is_empty());
    rig.right_button(cx, 1, false);
    assert!(rig.is_open(cx));
    let marked = rig.view.read_with(cx, |view, _| {
        view.browser.state().active_tab().selection().count()
    });
    assert_eq!(marked, 0);
}

#[gpui_kit::test]
fn a_short_right_click_selects_the_row_without_a_menu(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.right_button(cx, 1, true);
    rig.wait(cx, 100);
    rig.right_button(cx, 1, false);
    rig.wait(cx, 500);
    assert!(!rig.is_open(cx));
    let marked = rig.view.read_with(cx, |view, _| {
        view.browser.state().active_tab().selection().marked()
    });
    assert_eq!(marked, [1]);
}

#[gpui_kit::test]
fn the_menu_key_opens_the_menu_for_the_cursor_row(cx: &mut TestAppContext) {
    let rig = open_by_key(cx);
    assert!(rig.is_open(cx));
    assert_eq!(
        rig.target(cx),
        Some(MenuTarget::Items(vec![rig.location("home/a.txt")]))
    );
    assert!(rig.shell.opened.borrow().is_empty());
}

#[gpui_kit::test]
fn shift_f10_opens_the_menu_for_the_marked_rows(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "insert");
    rig.press(cx, "insert");
    rig.press(cx, "shift-f10");
    rig.wait(cx, 160);
    assert!(rig.is_open(cx));
    let expected = vec![rig.location("home/docs"), rig.location("home/a.txt")];
    assert_eq!(rig.target(cx), Some(MenuTarget::Items(expected)));
    assert!(rig.shell.opened.borrow().is_empty());
}

#[gpui_kit::test]
fn alt_m_opens_the_menu_for_the_marked_rows(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "space");
    rig.press(cx, "alt-m");
    rig.wait(cx, 160);
    assert!(rig.is_open(cx));
    assert_eq!(
        rig.target(cx),
        Some(MenuTarget::Items(vec![rig.location("home/docs")]))
    );
    assert!(rig.shell.opened.borrow().is_empty());
}

#[gpui_kit::test]
fn alt_m_with_nothing_marked_opens_the_menu_for_the_cursor_row(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "down");
    rig.press(cx, "alt-m");
    rig.wait(cx, 160);
    assert!(rig.is_open(cx));
    assert_eq!(
        rig.target(cx),
        Some(MenuTarget::Items(vec![rig.location("home/a.txt")]))
    );
    assert!(rig.shell.opened.borrow().is_empty());
}

const NATIVE_FILE_ROWS_NO_SHELL: [&str; 18] = [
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
];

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

#[gpui_kit::test]
fn file_menu_opens_immediately_with_navo_actions_before_shell_answers(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    assert!(rig.is_open(cx));
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(rig.rows_in(cx, 1), ["Loading Windows options…"]);
    rig.answer(cx, Ok(windows_menu()));
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(rig.rows_in(cx, 1), ["Open", "7-Zip", "Send to", "Cut"]);
}

#[gpui_kit::test]
fn navo_actions_and_loading_row_show_before_the_provider_answers(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(rig.rows_in(cx, 1), ["Loading Windows options…"]);
}

#[gpui_kit::test]
fn the_windows_list_shows_inside_windows_options_child(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    rig.answer(cx, Ok(windows_menu()));
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(rig.rows_in(cx, 1), ["Open", "7-Zip", "Send to", "Cut"]);
}

#[gpui_kit::test]
fn without_a_windows_menu_only_working_navo_actions_show(cx: &mut TestAppContext) {
    let rig = rig_with(cx, false, &[]);
    rig.press(cx, "down");
    rig.press(cx, "menu");
    rig.wait(cx, 160);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS_NO_SHELL);
    let has_footer = cx
        .update_window(rig.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("context-menu")
                .try_find("menu-classic")
                .is_some()
        })
        .expect("window");
    assert!(
        !has_footer,
        "the Classic menu button shows without a Windows menu"
    );
    rig.press(cx, "shift-f10");
    assert!(rig.is_open(cx));
    assert_eq!(rig.pane_error(cx), None);
}

#[gpui_kit::test]
fn provider_items_replace_the_loading_row(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    assert_eq!(rig.rows_in(cx, 1), ["Loading Windows options…"]);
    rig.answer(cx, Ok(windows_menu()));
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    let child_rows = rig.rows_in(cx, 1);
    assert!(child_rows.iter().any(|row| row == "7-Zip"));
    assert!(
        !child_rows
            .iter()
            .any(|row| row == "Loading Windows options…")
    );
    let selected = cx
        .update_window(rig.window, |_, window, _| {
            let mut root = window.within("context-menu");
            let level = root.within(("menu-level", 1usize));
            (0usize..)
                .map_while(|index| level.try_find(("menu-row", index)))
                .find(|row| row.selected() == Some(true))
                .and_then(|row| row.label().map(str::to_owned))
        })
        .expect("window");
    assert_eq!(selected.as_deref(), Some("Open"));
}

#[gpui_kit::test]
fn a_loading_submenu_fills_when_the_shell_answers(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    rig.answer(cx, Ok(windows_menu()));
    let send_to = vec![2];
    assert_eq!(*rig.shell.prefilled.borrow(), [vec![2]]);
    rig.type_text(cx, "docu");
    assert_eq!(rig.rows(cx), ["No matching commands"]);
    let documents = Submenu::Filled(vec![shell_item(50, "Documents", Group::Share)]);
    rig.shell.fills.borrow_mut().insert(send_to, documents);
    rig.wait(cx, 50);
    assert_eq!(rig.rows(cx), ["Windows options › Send to › Documents"]);
}

#[gpui_kit::test]
fn retry_shows_the_items_of_a_submenu_that_failed_once(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    rig.shell
        .fills
        .borrow_mut()
        .insert(vec![2], Submenu::Failed);
    rig.answer(cx, Ok(windows_menu()));
    rig.type_text(cx, "send");
    rig.press(cx, "right");
    rig.wait(cx, 50);
    assert_eq!(rig.rows_in(cx, 1), ["Could not load", "Retry"]);
    let documents = Submenu::Filled(vec![shell_item(50, "Documents", Group::Share)]);
    rig.shell.fills.borrow_mut().insert(vec![2], documents);
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert_eq!(rig.rows_in(cx, 1), ["Documents"]);
}

#[gpui_kit::test]
fn invoking_a_windows_item_calls_the_provider(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    rig.answer(cx, Ok(windows_menu()));
    rig.type_text(cx, "cut");
    assert_eq!(
        rig.rows(cx),
        ["Cut", "Create shortcut", "Windows options › Cut"]
    );
    // Native matches rank ahead of `Windows options › Cut`; jump to the shell item.
    rig.press(cx, "end");
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    let cut = ItemId::Shell {
        command: 7,
        verb: None,
    };
    assert_eq!(*rig.shell.invoked.borrow(), [cut]);
    assert!(!rig.is_open(cx));
}

#[gpui_kit::test]
fn the_classic_menu_asks_the_provider(cx: &mut TestAppContext) {
    let rig = open_by_key(cx);
    rig.press(cx, "shift-f10");
    rig.wait(cx, 50);
    assert_eq!(rig.shell.classic_for.get(), 1);
    assert!(rig.shell.opened.borrow().is_empty());
    assert!(!rig.is_open(cx));
}

#[gpui_kit::test]
fn a_classic_menu_asked_early_waits_for_the_shell(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    rig.press(cx, "shift-f10");
    assert_eq!(rig.shell.classic.get(), 0);
    rig.answer(cx, Ok(windows_menu()));
    assert_eq!(rig.shell.classic.get(), 1);
}

#[gpui_kit::test]
fn focus_returns_to_the_list_when_the_menu_closes(cx: &mut TestAppContext) {
    let rig = open_by_key(cx);
    assert!(!rig.list_has_focus(cx));
    rig.press(cx, "escape");
    assert!(!rig.is_open(cx));
    assert!(rig.list_has_focus(cx));
}

#[gpui_kit::test]
fn a_navo_action_runs_the_existing_command(cx: &mut TestAppContext) {
    let rig = open_by_key(cx);
    rig.type_text(cx, "rename");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(!rig.is_open(cx));
    let renaming = rig.view.read_with(cx, |view, _| view.prompt.is_some());
    assert!(renaming);
}

#[gpui_kit::test]
fn delete_asks_to_move_the_items_to_the_recycle_bin(cx: &mut TestAppContext) {
    let rig = open_by_key(cx);
    rig.type_text(cx, "delete");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    rig.frame(cx);
    assert!(!rig.is_open(cx));
    let pending = rig.view.read_with(cx, |view, _| {
        view.browser
            .pending()
            .map(|pending| (pending.id, pending.plan.kind, pending.sources.clone()))
    });
    let (id, kind, sources) = pending.expect("a pending operation");
    assert_eq!(kind, OpKind::Recycle);
    assert_eq!(sources, [rig.location("home/a.txt")]);
    let title = cx
        .update_window(rig.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .try_find(("confirm", id))
                .and_then(|found| found.label().map(str::to_owned))
        })
        .expect("window");
    assert_eq!(title, Some(format!("Move 1 item to the {BIN}?")));
}

#[gpui_kit::test]
fn copy_path_puts_the_paths_on_the_clipboard(cx: &mut TestAppContext) {
    let rig = open_by_key(cx);
    rig.type_text(cx, "copy path");
    rig.press(cx, "enter");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(rig.location("home/a.txt").as_str().to_owned()));
}

#[gpui_kit::test]
fn a_provider_error_lands_in_the_status_line(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    *rig.shell.invoke_error.borrow_mut() = Some("Access is denied.".to_owned());
    rig.answer(cx, Ok(windows_menu()));
    rig.type_text(cx, "cut");
    assert_eq!(
        rig.rows(cx),
        ["Cut", "Create shortcut", "Windows options › Cut"]
    );
    rig.press(cx, "end");
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert_eq!(
        rig.pane_error(cx).as_deref(),
        Some("Cut: Access is denied.")
    );
}

#[gpui_kit::test]
fn an_open_error_stays_inside_windows_options_child_with_explicit_classic_and_retry(
    cx: &mut TestAppContext,
) {
    let rig = open_extended(cx);
    rig.answer(cx, Err("The device is not ready.".to_owned()));
    assert_eq!(rig.shell.classic_for.get(), 0);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(
        rig.rows_in(cx, 1),
        ["Could not load Windows options", "Classic menu", "Retry"]
    );
    assert_eq!(rig.pane_error(cx), None);
    // Explicit Classic menu inside the child triggers classic_for.
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert_eq!(rig.shell.classic_for.get(), 1);
    assert!(!rig.is_open(cx));
}

#[gpui_kit::test]
fn an_empty_windows_menu_stays_inside_child_with_explicit_classic_fallback(
    cx: &mut TestAppContext,
) {
    let rig = open_extended(cx);
    let unnamed = ShellMenu {
        items: vec![shell_item(1, "", Group::Extensions)],
    };
    rig.answer(cx, Ok(unnamed));
    assert_eq!(rig.shell.classic.get(), 0);
    assert_eq!(rig.shell.classic_for.get(), 0);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(
        rig.rows_in(cx, 1),
        ["No Windows options available", "Classic menu"]
    );
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert_eq!(rig.shell.classic.get(), 1);
    assert_eq!(rig.shell.classic_for.get(), 0);
    assert!(!rig.is_open(cx));
}

#[gpui_kit::test]
fn a_failed_explicit_classic_fallback_reports_error_in_pane_status(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    *rig.shell.classic_for_error.borrow_mut() = Some("Access is denied.".to_owned());
    rig.answer(cx, Err("The device is not ready.".to_owned()));
    rig.wait(cx, 50);
    // Native root stays intact until user explicitly triggers Classic menu.
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert_eq!(
        rig.pane_error(cx).as_deref(),
        Some("Classic menu: Access is denied.")
    );
}

#[gpui_kit::test]
fn a_slow_windows_menu_offers_classic_and_retry(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    rig.wait(cx, 2000);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(
        rig.rows_in(cx, 1),
        ["Windows menu is slow", "Classic menu", "Retry"]
    );
    rig.type_text(cx, "retry");
    rig.press(cx, "enter");
    assert_eq!(rig.shell.opened.borrow().len(), 2);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert_eq!(rig.rows_in(cx, 1), ["Loading Windows options…"]);
    rig.wait(cx, 2000);
    assert_eq!(
        rig.rows_in(cx, 1),
        ["Windows menu is slow", "Classic menu", "Retry"]
    );
    rig.type_text(cx, "classic");
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert_eq!(rig.shell.classic_for.get(), 1);
    assert!(!rig.is_open(cx));
}

#[gpui_kit::test]
fn shift_at_the_press_asks_for_the_extended_verbs(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    rig.right_button_with(cx, (1, true), shift);
    rig.wait(cx, 560);
    assert!(rig.is_open(cx));
    assert_eq!(*rig.shell.extended.borrow(), [true]);
}

#[gpui_kit::test]
fn a_plain_press_and_the_menu_keys_open_no_shell_session(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.right_button(cx, 1, true);
    rig.wait(cx, 560);
    rig.press(cx, "escape");
    rig.press(cx, "menu");
    rig.wait(cx, 160);
    rig.press(cx, "escape");
    rig.press(cx, "shift-f10");
    rig.wait(cx, 160);
    assert!(rig.shell.opened.borrow().is_empty());
    assert!(rig.shell.extended.borrow().is_empty());
}

#[gpui_kit::test]
fn an_early_classic_carries_shift_and_ignores_a_late_error(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    rig.shell.classic_for_open.set(true);
    rig.right_button_with(cx, (1, true), shift);
    rig.wait(cx, 2560);
    rig.type_text(cx, "classic");
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert_eq!(rig.shell.classic_for.get(), 1);
    assert_eq!(*rig.shell.classic_extended.borrow(), [true]);
    rig.answer(cx, Err("The device is not ready.".to_owned()));
    rig.wait(cx, 50);
    assert_eq!(rig.shell.classic_for.get(), 1);
    assert_eq!(rig.shell.classic.get(), 0);
    assert!(!rig.is_open(cx));
}

#[gpui_kit::test]
fn a_right_press_never_asks_the_shell_before_or_after_the_hold(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.right_button(cx, 1, true);
    assert!(rig.shell.opened.borrow().is_empty());
    assert!(!rig.is_open(cx));
    rig.wait(cx, 560);
    assert!(rig.is_open(cx));
    assert!(rig.shell.opened.borrow().is_empty());
}

#[gpui_kit::test]
fn a_short_click_opens_no_shell_session(cx: &mut TestAppContext) {
    let rig = rig(cx);
    *rig.shell.answer.borrow_mut() = Some(Ok(windows_menu()));
    rig.right_button(cx, 1, true);
    assert_eq!(rig.shell.live.get(), 0);
    rig.right_button(cx, 1, false);
    assert_eq!(rig.shell.live.get(), 0);
    rig.wait(cx, 500);
    assert!(!rig.is_open(cx));
    assert!(rig.shell.opened.borrow().is_empty());
}

#[gpui_kit::test]
fn an_ordinary_long_press_opens_native_root_with_no_loading_row(cx: &mut TestAppContext) {
    let rig = rig(cx);
    *rig.shell.answer.borrow_mut() = Some(Ok(windows_menu()));
    rig.right_button(cx, 1, true);
    rig.wait(cx, 400);
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert!(rig.rows_in(cx, 1).is_empty());
    assert!(rig.shell.opened.borrow().is_empty());
}

#[gpui_kit::test]
fn items_in_time_open_the_menu_complete_with_no_loading_row(cx: &mut TestAppContext) {
    let rig = rig(cx);
    *rig.shell.answer.borrow_mut() = Some(Ok(windows_menu()));
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    rig.right_button_with(cx, (1, true), shift);
    rig.wait(cx, 400);
    assert!(rig.is_open(cx));
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    let child_rows = rig.rows_in(cx, 1);
    assert!(
        child_rows.iter().any(|row| row == "7-Zip"),
        "{child_rows:?}"
    );
    assert!(
        !child_rows
            .iter()
            .any(|row| row == "Loading Windows options…")
    );
}

#[gpui_kit::test]
fn late_items_take_the_place_of_the_loading_row(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    reduce_motion(cx);
    let before = rig.menu_row_bounds(cx, 0);
    assert_eq!(rig.rows_in(cx, 1), ["Loading Windows options…"]);
    rig.answer(cx, Ok(windows_menu()));
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    let child_rows = rig.rows_in(cx, 1);
    assert!(child_rows.iter().any(|row| row == "7-Zip"));
    assert!(
        !child_rows
            .iter()
            .any(|row| row == "Loading Windows options…")
    );
    let after = rig.menu_row_bounds(cx, 0);
    assert_eq!(after.origin, before.origin);
    let level = cx
        .update_window(rig.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("context-menu")
                .find(("menu-level", 0usize))
                .bounds()
        })
        .expect("window");
    assert!(
        level.top() >= px(8.) && level.bottom() <= px(592.),
        "{level:?}"
    );
}

#[gpui_kit::test]
fn a_drag_to_another_row_drops_the_prefetch_and_opens_no_menu(cx: &mut TestAppContext) {
    let rig = rig(cx);
    *rig.shell.answer.borrow_mut() = Some(Ok(windows_menu()));
    rig.right_button(cx, 1, true);
    rig.right_drag_to(cx, 0);
    assert_eq!(rig.shell.live.get(), 0);
    rig.wait(cx, 500);
    assert!(!rig.is_open(cx));
}

#[gpui_kit::test]
fn a_long_press_on_an_unmarked_row_adds_it_to_the_marked_rows(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "insert");
    *rig.shell.answer.borrow_mut() = Some(Ok(windows_menu()));
    rig.right_button(cx, 1, true);
    rig.wait(cx, 450);
    assert!(rig.is_open(cx));
    assert_eq!(rig.marked(cx), [0, 1]);
    let both = vec![rig.location("home/docs"), rig.location("home/a.txt")];
    assert_eq!(rig.target(cx), Some(MenuTarget::Items(both)));
    assert!(rig.shell.opened.borrow().is_empty());
}

const BIN: &str = if cfg!(windows) {
    "Recycle Bin"
} else {
    "Trash"
};
const MORE_FILES: [&str; 3] = ["home/b.txt", "home/c.txt", "home/d.txt"];

#[gpui_kit::test]
fn a_long_press_marks_the_pressed_row_when_the_cursor_moves_during_the_hold(
    cx: &mut TestAppContext,
) {
    let rig = rig_with(cx, true, &MORE_FILES);
    rig.press(cx, "insert");
    *rig.shell.answer.borrow_mut() = Some(Ok(windows_menu()));
    rig.right_button(cx, 3, true);
    rig.press(cx, "down");
    rig.wait(cx, 450);
    assert!(rig.is_open(cx));
    assert_eq!(rig.marked(cx), [0, 3]);
}

#[gpui_kit::test]
fn a_long_press_opens_the_menu_for_the_pressed_row_after_the_cursor_moved(cx: &mut TestAppContext) {
    let rig = rig_with(cx, true, &MORE_FILES);
    *rig.shell.answer.borrow_mut() = Some(Ok(windows_menu()));
    rig.right_button(cx, 3, true);
    rig.press(cx, "down");
    rig.wait(cx, 450);
    assert!(rig.is_open(cx));
    assert_eq!(
        rig.target(cx),
        Some(MenuTarget::Items(vec![rig.location("home/c.txt")]))
    );
    assert!(rig.shell.opened.borrow().is_empty());
}

#[gpui_kit::test]
fn an_answer_after_escape_is_dropped(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    rig.press(cx, "escape");
    assert_eq!(rig.rows(cx), NATIVE_FILE_ROWS);
    assert!(rig.rows_in(cx, 1).is_empty());
    rig.press(cx, "escape");
    rig.answer(cx, Ok(windows_menu()));
    assert!(!rig.is_open(cx));
    assert_eq!(rig.shell.live.get(), 0);
    let has_run = rig.view.read_with(cx, |view, _| view.menu_run.is_some());
    assert!(!has_run);
}

#[gpui_kit::test]
fn only_the_latest_menu_takes_the_answer(cx: &mut TestAppContext) {
    let rig = open_extended(cx);
    let handle = rig.view.update(cx, |view, cx| view.handle(rig.pane, cx));
    cx.update_window(rig.window, |_, window, cx| window.focus(&handle, cx))
        .expect("window");
    rig.press(cx, "up");
    let pane = rig.pane;
    let action = crate::file_list::FileListAction::ContextMenu {
        at: point(px(10.), px(10.)),
        extended: true,
    };
    cx.update_window(rig.window, |_, window, cx| {
        rig.view.update(cx, |view, cx| {
            view.route_menu_action((pane, &action), window, cx);
        });
    })
    .expect("window");
    cx.run_until_parked();
    rig.frame(cx);
    rig.answer(cx, Ok(windows_menu()));
    assert_eq!(rig.shell.opened.borrow().len(), 2);
    assert_eq!(rig.shell.live.get(), 1);
    let context = rig.context_line(cx).unwrap_or_default();
    assert!(context.starts_with("docs"), "{context}");
}

#[gpui_kit::test]
fn properties_asks_the_shell_for_its_properties_verb(cx: &mut TestAppContext) {
    let rig = open_by_key(cx);
    rig.type_text(cx, "properties");
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert_eq!(
        *rig.shell.properties.borrow(),
        [(rig.location("home/a.txt"), None)]
    );
    assert!(rig.shell.opened.borrow().is_empty());
    assert!(rig.shell.invoked.borrow().is_empty());
}

#[gpui_kit::test]
fn shell_properties_stays_inside_windows_options_and_never_duplicates_root(
    cx: &mut TestAppContext,
) {
    let rig = open_extended(cx);
    let mut menu = windows_menu();
    menu.items.push(MenuItem::new(
        ItemId::Shell {
            command: 99,
            verb: Some("properties".to_owned()),
        },
        "&Properties",
        Group::Other,
    ));
    rig.answer(cx, Ok(menu));
    let root_props = rig
        .rows(cx)
        .into_iter()
        .filter(|row| row == "Properties")
        .count();
    assert_eq!(root_props, 1);
    assert!(rig.rows_in(cx, 1).iter().any(|row| row == "Properties"));
}

#[gpui_kit::test]
fn a_right_release_outside_the_list_toggles_once(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.right_button(cx, 1, true);
    rig.right_up_at(cx, point(px(2.), px(2.)));
    rig.wait(cx, 500);
    assert_eq!(rig.marked(cx), [1]);
    assert!(!rig.is_open(cx));
}

mod background;
mod compress;
mod direct;
mod extract;
mod native_root;
mod on_demand;
mod open_with;
mod prefill;
mod target_matrix;
mod windows_options;
