//! CM3 contract tests: target-matrix capability gating, clipboard vs F5 copy separation,
//! snapshot-bound dispatch, read-only/archive/SFTP safety, and stale-target dismissal.

use std::io::{Cursor, Write as _};
use std::path::Path;
use std::sync::{Arc, Mutex};

use gpui_kit::TestAppContext;
use navo_core::shell_menu::MenuItem;
use navo_core::{
    AppState, Command, Direction, FsError, FsErrorKind, Location, OpKind, ProviderId, ProviderPath,
    apply,
};
use navo_fs::{
    Attributes, CancelToken, Capabilities, EntryKind, FakeFs, FsEntry, ListSink, LocalFs, Provider,
    ProviderOps,
};

use super::super::clipboard::FakeClipboard;
use super::super::{fake, options_for, settle, two_panes, type_in};
use super::{Rig, rig, rig_from};
use crate::browser::{CompareControl, CompareHooks, CompareSink};
use crate::compare_diff::CompareOptions;
use crate::window_view::{
    ClipboardEffect, ClipboardFiles, EditorHooks, FileClipboardService, OpenHooks, StartOptions,
    TerminalHooks,
};

struct NoopControl;
impl CompareControl for NoopControl {
    fn focus(&self, _: Vec<u64>) {}
    fn stop_row(&self, _: u64) {}
    fn stop_all(&self) {}
    fn refresh(&self) {}
    fn continue_walk(&self) {}
}

struct StubCompare;
impl CompareHooks for StubCompare {
    fn supports(&self, loc: &Location) -> bool {
        loc.is_local() || loc.provider().as_str() == "fake"
    }

    fn start(
        &self,
        _: (&Location, &Location),
        _: &CompareOptions,
        _: CompareSink,
    ) -> Box<dyn CompareControl> {
        Box::new(NoopControl)
    }
}

/// Wraps `FakeFs` behind a custom `ProviderId` and custom `Capabilities` (e.g. read-only or SFTP).
pub(super) struct CustomFs {
    id: ProviderId,
    caps: Capabilities,
    inner: Arc<FakeFs>,
}

impl CustomFs {
    pub(super) fn new(id: ProviderId, caps: Capabilities, inner: Arc<FakeFs>) -> Self {
        Self { id, caps, inner }
    }

    pub(super) fn location(&self, path: &str) -> Location {
        let text = if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("/{path}")
        };
        Location::with_provider(self.id.clone(), ProviderPath::from_text(&text)).expect("location")
    }

    fn map(&self, loc: &Location) -> Location {
        self.inner
            .location(loc.path().to_text().trim_start_matches('/'))
    }
}

impl Provider for CustomFs {
    fn id(&self) -> ProviderId {
        self.id.clone()
    }

    fn capabilities(&self) -> Capabilities {
        self.caps
    }

    fn list(
        &self,
        folder: &Location,
        sink: &mut dyn ListSink,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        self.inner.list(&self.map(folder), sink, cancel)
    }

    fn metadata(&self, location: &Location) -> Result<FsEntry, FsError> {
        self.inner.metadata(&self.map(location))
    }
}

impl ProviderOps for CustomFs {
    fn create_folder(&self, location: &Location) -> Result<(), FsError> {
        if !self.caps.write {
            return Err(FsError::new(FsErrorKind::NotSupportedYet));
        }
        self.inner.create_folder(&self.map(location))
    }

    fn create_file(&self, location: &Location) -> Result<(), FsError> {
        if !self.caps.write {
            return Err(FsError::new(FsErrorKind::NotSupportedYet));
        }
        self.inner.create_file(&self.map(location))
    }

    fn rename(&self, from: &Location, to: &Location) -> Result<(), FsError> {
        if !self.caps.rename {
            return Err(FsError::new(FsErrorKind::NotSupportedYet));
        }
        self.inner.rename(&self.map(from), &self.map(to))
    }

    fn replace(&self, from: &Location, to: &Location) -> Result<(), FsError> {
        if !self.caps.write {
            return Err(FsError::new(FsErrorKind::NotSupportedYet));
        }
        self.inner.replace(&self.map(from), &self.map(to))
    }

    fn remove_empty_folder(&self, location: &Location) -> Result<(), FsError> {
        if !self.caps.write {
            return Err(FsError::new(FsErrorKind::NotSupportedYet));
        }
        self.inner.remove_empty_folder(&self.map(location))
    }

    fn remove_file(&self, location: &Location) -> Result<(), FsError> {
        if !self.caps.write {
            return Err(FsError::new(FsErrorKind::NotSupportedYet));
        }
        self.inner.remove_file(&self.map(location))
    }

    fn remove_link(&self, location: &Location) -> Result<(), FsError> {
        if !self.caps.write {
            return Err(FsError::new(FsErrorKind::NotSupportedYet));
        }
        self.inner.remove_link(&self.map(location))
    }

    fn copy_file(
        &self,
        from: &Location,
        to: &Location,
        progress: &mut dyn FnMut(u64),
        cancel: &CancelToken,
    ) -> Result<u64, FsError> {
        if !self.caps.write {
            return Err(FsError::new(FsErrorKind::NotSupportedYet));
        }
        self.inner
            .copy_file(&self.map(from), &self.map(to), progress, cancel)
    }

    fn recycle(&self, location: &Location) -> Result<(), FsError> {
        if !self.caps.recycle {
            return Err(FsError::new(FsErrorKind::NotSupportedYet));
        }
        self.inner.recycle(&self.map(location))
    }
}

fn find_item(items: &[MenuItem], text: &str) -> Option<MenuItem> {
    items.iter().find_map(|item| {
        if item.text == text {
            return Some(item.clone());
        }
        item.children()
            .and_then(|children| find_item(children, text))
    })
}

fn item_of(rig: &Rig, cx: &mut TestAppContext, text: &str) -> Option<MenuItem> {
    rig.view.update(cx, |view, cx| {
        let menu = view.shell_menu_view()?.read(cx).menu().clone();
        find_item(&menu.items, text)
    })
}

fn choose_label(rig: &Rig, cx: &mut TestAppContext, filter: &str) {
    rig.type_text(cx, filter);
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    rig.frame(cx);
}

pub(super) fn two_pane_state(left: Location, right: Location) -> AppState {
    let mut state = AppState::new(left);
    apply(
        &mut state,
        &Command::LayoutSplit {
            direction: Direction::Right,
        },
    )
    .expect("split");
    apply(&mut state, &Command::PaneNavigate { location: right }).expect("nav right");
    apply(&mut state, &Command::LayoutFocusPane { n: 1 }).expect("focus left");
    state
}

fn write_zip(dir: &Path) {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    writer.add_directory("sub/", opts).expect("dir");
    writer.start_file("top.txt", opts).expect("file");
    writer.write_all(b"hello").expect("write");
    let bytes = writer.finish().expect("finish").into_inner();
    std::fs::write(dir.join("bundle.zip"), bytes).expect("zip");
}

struct LocalSpies {
    _dir: tempfile::TempDir,
    rig: Rig,
    left_loc: Location,
    file_loc: Location,
    clipboard: Arc<FakeClipboard>,
    edited: Arc<Mutex<Vec<Location>>>,
    term_opened: Arc<Mutex<Vec<Location>>>,
    launched: Arc<Mutex<Vec<Location>>>,
}

fn local_file_rig(cx: &mut TestAppContext) -> LocalSpies {
    let dir = tempfile::tempdir().expect("tempdir");
    let left_dir = dir.path().join("left");
    let right_dir = dir.path().join("right");
    std::fs::create_dir_all(&left_dir).expect("left");
    std::fs::create_dir_all(&right_dir).expect("right");
    let file_path = left_dir.join("a.txt");
    std::fs::write(&file_path, b"hello").expect("write");

    let left_loc = Location::local(ProviderPath::from_text(left_dir.to_str().unwrap())).unwrap();
    let right_loc = Location::local(ProviderPath::from_text(right_dir.to_str().unwrap())).unwrap();
    let file_loc = Location::local(ProviderPath::from_text(file_path.to_str().unwrap())).unwrap();

    let clipboard = Arc::new(FakeClipboard::default());
    let edited = Arc::new(Mutex::new(Vec::<Location>::new()));
    let edited_spy = edited.clone();
    let term_opened = Arc::new(Mutex::new(Vec::<Location>::new()));
    let term_spy = term_opened.clone();
    let launched = Arc::new(Mutex::new(Vec::<Location>::new()));
    let launched_spy = launched.clone();

    let mut options = options_for(fake(), two_pane_state(left_loc.clone(), right_loc));
    options.provider = Arc::new(LocalFs::new());
    options.file_clipboard = Some(clipboard.clone() as Arc<dyn FileClipboardService>);
    options.launcher = Arc::new(move |loc| launched_spy.lock().unwrap().push(loc.clone()));
    options.editor = EditorHooks {
        open: Arc::new(move |_, loc| {
            edited_spy.lock().unwrap().push(loc.clone());
            Ok(())
        }),
        ..EditorHooks::none()
    };
    options.terminal = TerminalHooks {
        open: Arc::new(move |loc| {
            term_spy.lock().unwrap().push(loc.clone());
            Ok(())
        }),
    };
    options.open = OpenHooks {
        compare: Some(Arc::new(StubCompare)),
        ..OpenHooks::none()
    };

    let rig = rig_from(cx, true, (fake(), options));
    rig.view.update(cx, |view, _| {
        let change = crate::settings::Change::text(crate::settings::Field::EditorPath, "zed");
        view.values = view.values.with(&change);
    });
    rig.frame(cx);
    LocalSpies {
        _dir: dir,
        rig,
        left_loc,
        file_loc,
        clipboard,
        edited,
        term_opened,
        launched,
    }
}

#[gpui_kit::test]
fn single_local_file_separates_clipboard_copy_from_f5(cx: &mut TestAppContext) {
    let _compare = crate::compare_visible::show_compare();
    let s = local_file_rig(cx);

    s.rig.press(cx, "menu");
    for enabled_label in [
        "Open",
        "View",
        "Edit",
        "Open in Editor",
        "Open in external terminal",
        "Compare with the other pane",
        "Cut",
        "Copy",
        "Copy to other pane",
        "Move to other pane",
        "Compress to ZIP…",
        "Create shortcut",
        "Copy path",
        "Rename",
        "Delete",
        "Properties",
    ] {
        let item = item_of(&s.rig, cx, enabled_label).unwrap_or_else(|| {
            panic!(
                "expected native row {enabled_label:?}; rows={:?}",
                s.rig.rows(cx)
            )
        });
        assert!(
            item.enabled,
            "{enabled_label:?} must be enabled on single local file"
        );
    }
    assert!(!item_of(&s.rig, cx, "Paste").expect("Paste").enabled);
    for placeholder in ["Open with", "Extract", "Compress"] {
        assert!(item_of(&s.rig, cx, placeholder).is_none());
    }

    // Copy (Ctrl+C) writes to OS clipboard, NOT F5 pending op.
    choose_label(&s.rig, cx, "copy");
    assert_eq!(
        s.clipboard.writes.lock().unwrap().as_slice(),
        &[ClipboardFiles {
            items: vec![s.file_loc.clone()],
            effect: ClipboardEffect::Copy,
        }]
    );
    assert!(
        s.rig
            .view
            .read_with(cx, |view, _| view.browser.pending().is_none())
    );

    // Cut (Ctrl+X) writes Move to OS clipboard, NOT F6 pending op.
    s.rig.press(cx, "menu");
    choose_label(&s.rig, cx, "cut");
    assert_eq!(
        s.clipboard.writes.lock().unwrap()[1].effect,
        ClipboardEffect::Move
    );
    assert!(
        s.rig
            .view
            .read_with(cx, |view, _| view.browser.pending().is_none())
    );

    // Copy to other pane (F5) opens F5 confirmation, NOT clipboard write.
    s.rig.press(cx, "menu");
    choose_label(&s.rig, cx, "copy to other pane");
    assert_eq!(
        s.rig
            .view
            .read_with(cx, |view, _| view.browser.pending().map(|p| p.plan.kind)),
        Some(OpKind::Copy)
    );
    assert_eq!(s.clipboard.writes.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn single_local_file_wires_open_edit_terminal_and_compare(cx: &mut TestAppContext) {
    let _compare = crate::compare_visible::show_compare();
    let s = local_file_rig(cx);

    s.rig.press(cx, "menu");
    choose_label(&s.rig, cx, "edit");
    cx.run_until_parked();
    assert_eq!(*s.edited.lock().unwrap(), vec![s.file_loc.clone()]);

    s.rig.press(cx, "menu");
    choose_label(&s.rig, cx, "open in editor");
    assert!(s.rig.view.read_with(cx, |view, _| view.prompt.is_some()));
    s.rig.press(cx, "escape");

    s.rig.press(cx, "menu");
    choose_label(&s.rig, cx, "open in external terminal");
    cx.run_until_parked();
    assert_eq!(*s.term_opened.lock().unwrap(), vec![s.left_loc]);

    s.rig.press(cx, "menu");
    choose_label(&s.rig, cx, "open");
    assert_eq!(*s.launched.lock().unwrap(), vec![s.file_loc]);

    s.rig.press(cx, "menu");
    choose_label(&s.rig, cx, "compare with the other pane");
    assert!(
        s.rig
            .view
            .read_with(cx, |view, _| view.browser.compare_mode().is_some())
    );
}

#[gpui_kit::test]
fn marked_group_disables_single_item_verbs_and_acts_on_whole_group(cx: &mut TestAppContext) {
    let fs = fake();
    let clipboard = Arc::new(FakeClipboard::default());
    let options = StartOptions {
        file_clipboard: Some(clipboard.clone() as Arc<dyn FileClipboardService>),
        ..options_for(fs.clone(), two_panes(&fs))
    };
    let rig = rig_from(cx, true, (fs, options));
    rig.press(cx, "insert");
    rig.press(cx, "insert");
    rig.press(cx, "menu");

    for disabled in [
        "Open",
        "View",
        "Edit",
        "Open in Editor",
        "Create shortcut",
        "Rename",
        "Properties",
    ] {
        let item = item_of(&rig, cx, disabled)
            .unwrap_or_else(|| panic!("expected row {disabled:?} in marked group menu"));
        assert!(
            !item.enabled,
            "{disabled:?} must be disabled for marked group"
        );
    }
    for enabled in [
        "Cut",
        "Copy",
        "Copy to other pane",
        "Move to other pane",
        "Copy path",
        "Delete",
    ] {
        let item = item_of(&rig, cx, enabled)
            .unwrap_or_else(|| panic!("expected row {enabled:?} in marked group menu"));
        assert!(item.enabled, "{enabled:?} must be enabled for marked group");
    }

    choose_label(&rig, cx, "copy");
    assert_eq!(
        clipboard.writes.lock().unwrap().as_slice(),
        &[ClipboardFiles {
            items: vec![rig.location("home/docs"), rig.location("home/a.txt")],
            effect: ClipboardEffect::Copy,
        }]
    );
}

#[gpui_kit::test]
fn single_marked_item_renames_captured_target_not_live_cursor(cx: &mut TestAppContext) {
    let rig = rig(cx);
    // Mark row 0 ("docs") which moves cursor down to row 1 ("a.txt").
    rig.press(cx, "insert");
    assert_eq!(rig.marked(cx), [0]);
    rig.press(cx, "menu");
    choose_label(&rig, cx, "rename");
    assert!(rig.view.read_with(cx, |view, _| view.prompt.is_some()));
    type_in(cx, rig.window, &rig.view, "docs_renamed");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    use navo_fs::Provider as _;
    assert!(
        rig.fs
            .metadata(&rig.fs.location("home/docs_renamed"))
            .is_ok(),
        "Rename must rename captured marked row 'docs'"
    );
    assert!(
        rig.fs.metadata(&rig.fs.location("home/a.txt")).is_ok(),
        "Rename must NOT rename live cursor 'a.txt'"
    );
}

#[gpui_kit::test]
fn readonly_file_cannot_mutate_but_allows_read_and_copy(cx: &mut TestAppContext) {
    let fs = fake();
    fs.add_entry(
        "home",
        FsEntry {
            name: ProviderPath::from_text("locked.txt"),
            kind: EntryKind::File,
            size: 12,
            modified_ms: None,
            attributes: Attributes {
                readonly: true,
                ..Attributes::default()
            },
        },
    );
    let state = two_panes(&fs);
    let rig = rig_from(cx, true, (fs.clone(), options_for(fs, state)));
    // Move cursor to locked.txt (rows: docs, a.txt, locked.txt).
    rig.press(cx, "down");
    rig.press(cx, "down");
    rig.press(cx, "menu");

    for disabled in [
        "Edit",
        "Open in Editor",
        "Cut",
        "Move to other pane",
        "Rename",
        "Delete",
    ] {
        let item = item_of(&rig, cx, disabled)
            .unwrap_or_else(|| panic!("expected row {disabled:?} on read-only file"));
        assert!(
            !item.enabled,
            "{disabled:?} must be disabled on read-only file"
        );
    }
    for enabled in [
        "Open",
        "View",
        "Copy",
        "Copy to other pane",
        "Compress to ZIP…",
        "Copy path",
        "Properties",
    ] {
        let item = item_of(&rig, cx, enabled)
            .unwrap_or_else(|| panic!("expected row {enabled:?} on read-only file"));
        assert!(
            item.enabled,
            "{enabled:?} must stay enabled on read-only file"
        );
    }
}

#[gpui_kit::test]
fn archive_entries_disable_mutations_and_clipboard_copy_but_allow_view_and_copy_out(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let src = dir.path().join("src");
    let dst = dir.path().join("dst");
    std::fs::create_dir_all(&src).expect("src");
    std::fs::create_dir_all(&dst).expect("dst");
    write_zip(&src);

    let archive_root = navo_fs::archive::archive_root(
        &Location::local(ProviderPath::from_text(
            src.join("bundle.zip").to_str().unwrap(),
        ))
        .unwrap(),
    )
    .expect("archive root");
    let dst_loc = Location::local(ProviderPath::from_text(dst.to_str().unwrap())).unwrap();

    let mut options = options_for(fake(), two_pane_state(archive_root, dst_loc));
    options.provider = Arc::new(LocalFs::new());
    let rig = rig_from(cx, true, (fake(), options));
    // Rows inside archive: sub/, top.txt. Move to top.txt.
    rig.press(cx, "down");
    rig.press(cx, "menu");

    for disabled in [
        "Open",
        "Edit",
        "Open in Editor",
        "Open in external terminal",
        "Cut",
        "Copy",
        "Paste",
        "Move to other pane",
        "Compress to ZIP…",
        "Create shortcut",
        "Rename",
        "Delete",
        "Properties",
    ] {
        let item = item_of(&rig, cx, disabled)
            .unwrap_or_else(|| panic!("expected row {disabled:?} on archive entry"));
        assert!(
            !item.enabled,
            "{disabled:?} must be disabled inside archive"
        );
    }
    for enabled in ["View", "Copy to other pane", "Copy path"] {
        let item = item_of(&rig, cx, enabled)
            .unwrap_or_else(|| panic!("expected row {enabled:?} on archive entry"));
        assert!(item.enabled, "{enabled:?} must be enabled inside archive");
    }
    assert!(rig.shell.opened.borrow().is_empty());

    // Archive background menu disables mutating folder actions.
    rig.press(cx, "escape");
    rig.open_background(cx);
    for disabled in [
        "New folder",
        "New file…",
        "Paste",
        "Open in external terminal",
        "Open in Editor",
        "Properties",
    ] {
        let item = item_of(&rig, cx, disabled)
            .unwrap_or_else(|| panic!("expected background row {disabled:?} in archive"));
        assert!(
            !item.enabled,
            "{disabled:?} must be disabled in archive background"
        );
    }
}

#[gpui_kit::test]
fn sftp_disables_local_verbs_and_routes_delete_through_explicit_confirmation(
    cx: &mut TestAppContext,
) {
    let sftp_id = navo_fs::remote::provider_id();
    for read_only in [false, true] {
        let inner = fake();
        let caps = Capabilities {
            write: !read_only,
            watch: false,
            recycle: false,
            rename: !read_only,
        };
        let provider = Arc::new(CustomFs::new(sftp_id.clone(), caps, inner.clone()));
        let left = provider.location("home");
        let right = provider.location("dest");
        let mut options = options_for(inner.clone(), two_pane_state(left, right));
        options.provider = provider;
        let rig = rig_from(cx, true, (inner, options));
        rig.press(cx, "down"); // a.txt
        rig.press(cx, "menu");

        for disabled in [
            "Open",
            "Edit",
            "Open in Editor",
            "Open in external terminal",
            "Cut",
            "Copy",
            "Paste",
            "Compress to ZIP…",
            "Create shortcut",
            "Properties",
        ] {
            let item = item_of(&rig, cx, disabled)
                .unwrap_or_else(|| panic!("expected row {disabled:?} on SFTP"));
            assert!(!item.enabled, "{disabled:?} must be disabled on SFTP");
        }
        assert!(
            item_of(&rig, cx, "Delete").is_none(),
            "SFTP (recycle=false) must NOT expose Recycle 'Delete'"
        );
        let perm = item_of(&rig, cx, "Delete permanently…")
            .expect("SFTP must expose explicitly labeled 'Delete permanently…'");
        assert_eq!(perm.enabled, !read_only);
        assert_eq!(
            item_of(&rig, cx, "Rename").expect("Rename").enabled,
            !read_only
        );
        if !read_only {
            choose_label(&rig, cx, "delete permanently");
            let pending_kind = rig
                .view
                .read_with(cx, |view, _| view.browser.pending().map(|p| p.plan.kind));
            assert_eq!(
                pending_kind,
                Some(OpKind::Delete),
                "SFTP permanent delete must open Navo's explicit confirmation dialog"
            );
        }
        assert!(rig.shell.opened.borrow().is_empty());
    }
}

#[gpui_kit::test]
fn stale_target_dismisses_without_acting_when_selection_or_pane_moves(cx: &mut TestAppContext) {
    // Case A: cursor moves after menu opened -> stale Delete does NOT open confirmation.
    let first = rig(cx);
    first.press(cx, "down"); // a.txt
    first.press(cx, "menu");
    first.view.update(cx, |view, _| {
        let _ = view.browser.command(&Command::PaneCursorMove {
            to: navo_core::CursorMove::Up,
        });
    });
    choose_label(&first, cx, "delete");
    assert!(!first.is_open(cx));
    assert!(
        first
            .view
            .read_with(cx, |view, _| view.browser.pending().is_none()),
        "stale invocation must dismiss without scheduling Delete"
    );

    // Case B: focused pane changes after menu opened -> stale Rename does NOT open prompt.
    let second = rig(cx);
    second.press(cx, "down");
    second.press(cx, "menu");
    let before = second
        .view
        .read_with(cx, |view, _| view.browser.state().focused_pane());
    second.view.update(cx, |view, _| {
        let _ = view.browser.focus_next_pane(false);
    });
    let after = second
        .view
        .read_with(cx, |view, _| view.browser.state().focused_pane());
    assert_ne!(before, after, "test must switch focused pane");
    choose_label(&second, cx, "rename");
    assert!(!second.is_open(cx));
    assert!(
        second.view.read_with(cx, |view, _| view.prompt.is_none()),
        "stale invocation after pane switch must dismiss without opening Rename"
    );
}

#[gpui_kit::test]
fn folder_background_gates_readonly_and_dismisses_when_stale(cx: &mut TestAppContext) {
    // Read-only provider folder disables mutating background verbs while keeping safe ones.
    let inner = fake();
    let ro_id = ProviderId::new("ro").unwrap();
    let ro = Arc::new(CustomFs::new(ro_id, Capabilities::default(), inner.clone()));
    let left = ro.location("home");
    let right = ro.location("dest");
    let mut options = options_for(inner.clone(), two_pane_state(left, right));
    options.provider = ro;
    let ro_rig = rig_from(cx, true, (inner, options));
    ro_rig.open_background(cx);
    for disabled in [
        "New folder",
        "New file…",
        "Paste",
        "Open in external terminal",
        "Open in Editor",
        "Properties",
    ] {
        let item = item_of(&ro_rig, cx, disabled)
            .unwrap_or_else(|| panic!("expected row {disabled:?} on read-only background"));
        assert!(
            !item.enabled,
            "{disabled:?} must be disabled on read-only folder background"
        );
    }
    for enabled in ["Refresh", "Sort by", "Copy folder path"] {
        let item = item_of(&ro_rig, cx, enabled)
            .unwrap_or_else(|| panic!("expected row {enabled:?} on read-only background"));
        assert!(
            item.enabled,
            "{enabled:?} must stay enabled on read-only folder background"
        );
    }

    // Stale background menu after navigation dismisses without opening New folder prompt.
    let stale_rig = rig(cx);
    stale_rig.open_background(cx);
    let docs = stale_rig.location("home/docs");
    stale_rig.view.update(cx, |view, _| {
        let _ = view
            .browser
            .command(&Command::PaneNavigate { location: docs });
    });
    choose_label(&stale_rig, cx, "new folder");
    assert!(!stale_rig.is_open(cx));
    assert!(
        stale_rig
            .view
            .read_with(cx, |view, _| view.prompt.is_none()),
        "stale background invocation after navigation must dismiss without opening New folder"
    );
}
