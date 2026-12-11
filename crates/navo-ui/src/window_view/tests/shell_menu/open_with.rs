//! CM4 UI contract tests: `Open with` submenu uses zero-I/O cache checks on root open,
//! loads lazily inside its own child, ignores stale replies, enforces single local-file targets,
//! and launches registered apps bound to the captured snapshot.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::TestAppContext;
use navo_core::Command;
use navo_core::shell_menu::MenuItem;

use super::{Rig, rig_with};
use crate::window_view::{OpenWithApp, OpenWithProvider, Reply};

type ReplyMap = HashMap<String, Result<Vec<OpenWithApp>, String>>;

#[derive(Default)]
pub(super) struct FakeOpenWith {
    pub cached: RefCell<HashMap<String, Vec<OpenWithApp>>>,
    pub replies: Rc<RefCell<ReplyMap>>,
    pub cache_reads: RefCell<Vec<String>>,
    pub lookups: RefCell<Vec<String>>,
    pub launches: RefCell<Vec<(String, Vec<PathBuf>)>>,
    pub launch_error: RefCell<Option<String>>,
    pub invalidations: Cell<usize>,
}

impl FakeOpenWith {
    pub(super) fn app(id: &str, name: &str, exe: &str) -> OpenWithApp {
        OpenWithApp {
            id: id.to_owned(),
            name: name.to_owned(),
            exe: PathBuf::from(exe),
        }
    }
}

impl OpenWithProvider for FakeOpenWith {
    fn cached_open_with(&self, ext: &str) -> Option<Vec<OpenWithApp>> {
        self.cache_reads.borrow_mut().push(ext.to_owned());
        self.cached.borrow().get(ext).cloned()
    }

    fn lookup_open_with(&self, ext: &str) -> Reply<Vec<OpenWithApp>> {
        let key = ext.to_owned();
        self.lookups.borrow_mut().push(key.clone());
        let replies = self.replies.clone();
        Box::new(move || replies.borrow().get(&key).cloned())
    }

    fn invalidate_open_with(&self) {
        self.invalidations.set(self.invalidations.get() + 1);
        self.cached.borrow_mut().clear();
    }

    fn launch_open_with(&self, app_id: &str, targets: &[PathBuf]) -> Reply<()> {
        self.launches
            .borrow_mut()
            .push((app_id.to_owned(), targets.to_vec()));
        let error = self.launch_error.borrow().clone();
        Box::new(move || Some(error.clone().map_or(Ok(()), Err)))
    }
}

fn rig_open_with(cx: &mut TestAppContext, files: &[&str]) -> (Rig, Rc<FakeOpenWith>) {
    let rig = rig_with(cx, true, files);
    let open_with = Rc::new(FakeOpenWith::default());
    let _ = rig.shell.open_with.set(open_with.clone());
    (rig, open_with)
}

fn root_items(rig: &Rig, cx: &mut TestAppContext) -> Vec<MenuItem> {
    let view = rig
        .view
        .read_with(cx, |view, _| view.shell_menu_view())
        .expect("context menu open");
    view.read_with(cx, |menu, _| menu.menu().items.clone())
}

#[gpui_kit::test]
fn ordinary_right_click_does_zero_shell_and_zero_registry_reads(cx: &mut TestAppContext) {
    let (rig, open_with) = rig_open_with(cx, &[]);
    rig.use_windows_button(cx);
    rig.press(cx, "down");
    rig.right_button(cx, 1, true);
    rig.right_button(cx, 1, false);
    assert!(rig.is_open(cx));
    assert!(rig.shell.opened.borrow().is_empty());
    assert!(
        open_with.lookups.borrow().is_empty(),
        "ordinary right-click must never query the registry on root open"
    );
    assert_eq!(*open_with.cache_reads.borrow(), [".txt"]);
    let rows = rig.rows(cx);
    assert!(
        rows.iter().any(|row| row == "Open with"),
        "single local file should offer Open with submenu: {rows:?}"
    );
    let pending = rig.view.read_with(cx, |view, _| {
        view.menu_run
            .as_ref()
            .map(|run| (run.is_pending(), run.polling))
    });
    assert_eq!(pending, Some((false, false)));
}

#[gpui_kit::test]
fn cached_open_with_populates_immediately_without_lookup(cx: &mut TestAppContext) {
    let (rig, open_with) = rig_open_with(cx, &[]);
    open_with.cached.borrow_mut().insert(
        ".txt".to_owned(),
        vec![
            FakeOpenWith::app("notepad", "Notepad", r"C:\Windows\System32\notepad.exe"),
            FakeOpenWith::app("code", "VS Code", r"C:\Apps\Code.exe"),
        ],
    );
    rig.press(cx, "down");
    rig.press(cx, "menu");
    assert!(open_with.lookups.borrow().is_empty());
    rig.press(cx, "down");
    rig.press(cx, "right");
    assert_eq!(rig.rows_in(cx, 1), ["Notepad", "VS Code"]);
    assert!(open_with.lookups.borrow().is_empty());
}

#[gpui_kit::test]
fn uncached_open_with_shows_loading_in_child_and_populates_on_reply(cx: &mut TestAppContext) {
    let (rig, open_with) = rig_open_with(cx, &[]);
    rig.press(cx, "down");
    rig.press(cx, "menu");
    assert!(open_with.lookups.borrow().is_empty());
    // Move from Open -> Open with and expand.
    rig.press(cx, "down");
    rig.press(cx, "right");
    assert_eq!(*open_with.lookups.borrow(), [".txt"]);
    // Renders immediately without waiting for sidewise-kit's 150 ms blank delay.
    assert_eq!(rig.rows_in(cx, 1), ["Loading applications…"]);
    // Root rows remain intact and usable.
    assert!(rig.rows(cx).iter().any(|row| row == "Rename"));

    open_with.replies.borrow_mut().insert(
        ".txt".to_owned(),
        Ok(vec![FakeOpenWith::app(
            "notepad",
            "Notepad",
            r"C:\Windows\System32\notepad.exe",
        )]),
    );
    rig.wait(cx, 50);
    assert_eq!(rig.rows_in(cx, 1), ["Notepad"]);
    // Clicking/Enter on Notepad launches with the captured target path.
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert!(!rig.is_open(cx));
    assert_eq!(
        *open_with.launches.borrow(),
        [("notepad".to_owned(), vec![PathBuf::from("home/a.txt")])]
    );
}

#[gpui_kit::test]
fn empty_open_with_lookup_shows_no_registered_applications(cx: &mut TestAppContext) {
    let (rig, open_with) = rig_open_with(cx, &["home/notes.unknown"]);
    rig.press(cx, "down");
    rig.press(cx, "down");
    rig.press(cx, "menu");
    rig.press(cx, "down");
    rig.press(cx, "right");
    assert_eq!(rig.rows_in(cx, 1), ["Loading applications…"]);
    open_with
        .replies
        .borrow_mut()
        .insert(".unknown".to_owned(), Ok(Vec::new()));
    rig.wait(cx, 50);
    assert_eq!(rig.rows_in(cx, 1), ["No registered applications"]);
}

#[gpui_kit::test]
fn stale_open_with_reply_after_dismiss_and_reopen_is_ignored(cx: &mut TestAppContext) {
    let (rig, open_with) = rig_open_with(cx, &["home/image.png"]);
    // Open menu on a.txt, start async lookup for .txt, then dismiss before it answers.
    rig.press(cx, "down");
    rig.press(cx, "menu");
    rig.press(cx, "down");
    rig.press(cx, "right");
    assert_eq!(*open_with.lookups.borrow(), [".txt"]);
    rig.press(cx, "escape");
    rig.press(cx, "escape");
    assert!(!rig.is_open(cx));

    // Reopen on image.png (cached with Paint), then resolve the stale .txt lookup.
    open_with.cached.borrow_mut().insert(
        ".png".to_owned(),
        vec![FakeOpenWith::app("paint", "Paint", r"C:\Apps\mspaint.exe")],
    );
    rig.press(cx, "down");
    rig.press(cx, "menu");
    open_with.replies.borrow_mut().insert(
        ".txt".to_owned(),
        Ok(vec![FakeOpenWith::app(
            "notepad",
            "Notepad",
            r"C:\Windows\System32\notepad.exe",
        )]),
    );
    rig.wait(cx, 50);
    rig.press(cx, "down");
    rig.press(cx, "right");
    assert_eq!(rig.rows_in(cx, 1), ["Paint"]);
}

#[gpui_kit::test]
fn stale_snapshot_refuses_to_launch_open_with_app(cx: &mut TestAppContext) {
    let (rig, open_with) = rig_open_with(cx, &["home/b.txt"]);
    open_with.cached.borrow_mut().insert(
        ".txt".to_owned(),
        vec![FakeOpenWith::app(
            "notepad",
            "Notepad",
            r"C:\Windows\System32\notepad.exe",
        )],
    );
    rig.press(cx, "down");
    rig.press(cx, "menu");
    rig.press(cx, "down");
    rig.press(cx, "right");
    assert_eq!(rig.rows_in(cx, 1), ["Notepad"]);

    // Drift selection beneath the open menu (mark a.txt and b.txt) before choosing the app.
    rig.view.update(cx, |view, _| {
        let _ = view.browser.command(&Command::SelectionToggleDown);
        let _ = view.browser.command(&Command::SelectionToggleDown);
    });
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert!(
        open_with.launches.borrow().is_empty(),
        "stale snapshot must dismiss without launching"
    );
}

#[gpui_kit::test]
fn folder_and_multi_file_selections_omit_open_with(cx: &mut TestAppContext) {
    let (rig, open_with) = rig_open_with(cx, &["home/image.png", "home/b.txt"]);
    // Folder row (docs at index 0) omits Open with.
    rig.press(cx, "menu");
    assert!(
        !rig.rows(cx).iter().any(|row| row == "Open with"),
        "folder must omit Open with"
    );
    rig.press(cx, "escape");

    // Mark a.txt (row 1) + image.png (row 3) -> mixed extensions omit Open with.
    rig.press(cx, "down");
    rig.press(cx, "insert");
    rig.press(cx, "down");
    rig.press(cx, "insert");
    rig.press(cx, "menu");
    assert!(
        !rig.rows(cx).iter().any(|row| row == "Open with"),
        "mixed extensions must omit Open with"
    );
    rig.press(cx, "escape");

    // Unmark image.png, mark b.txt -> multi-file selection (even homogeneous .txt) omits Open with.
    rig.press(cx, "insert");
    rig.press(cx, "up");
    rig.press(cx, "insert");
    open_with.cached.borrow_mut().insert(
        ".txt".to_owned(),
        vec![FakeOpenWith::app(
            "notepad",
            "Notepad",
            r"C:\Windows\System32\notepad.exe",
        )],
    );
    rig.press(cx, "menu");
    assert!(
        !root_items(&rig, cx)
            .iter()
            .any(|item| item.text == "Open with"),
        "multi-file selection must omit Open with"
    );
    rig.press(cx, "escape");

    // Clear marks -> single local .txt file offers Open with.
    rig.view.update(cx, |view, _| {
        let _ = view.browser.command(&Command::SelectionClear);
    });
    rig.press(cx, "menu");
    assert!(
        root_items(&rig, cx)
            .iter()
            .any(|item| item.text == "Open with"),
        "single local file should offer Open with"
    );
}
