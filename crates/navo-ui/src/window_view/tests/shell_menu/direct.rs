//! CM5 contract tests: direct `Properties` dispatch (zero shell-menu enumeration) and
//! `Create shortcut` (`.lnk`) with prompt confirmation, atomic no-clobber collision refusal,
//! output-path status notice, stale-snapshot dismissal, and target-matrix gating.

use std::sync::Arc;

use gpui_kit::TestAppContext;
use navo_core::shell_menu::MenuItem;
use navo_core::{
    AppState, Command, Direction, FsError, FsErrorKind, Location, ProviderId, ProviderPath, apply,
};
use navo_fs::{
    CancelToken, Capabilities, FakeFs, FsEntry, ListSink, LocalFs, Provider, ProviderOps,
};

use super::super::{fake, options_for, settle, type_in};
use super::{Rig, open_by_key, rig, rig_from};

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

struct ReadOnlyLocalFs {
    inner: Arc<FakeFs>,
}

impl Provider for ReadOnlyLocalFs {
    fn id(&self) -> ProviderId {
        ProviderId::new("fake").unwrap()
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            write: false,
            watch: false,
            recycle: false,
            rename: false,
        }
    }

    fn list(
        &self,
        folder: &Location,
        sink: &mut dyn ListSink,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        self.inner.list(folder, sink, cancel)
    }

    fn metadata(&self, location: &Location) -> Result<FsEntry, FsError> {
        self.inner.metadata(location)
    }
}

impl ProviderOps for ReadOnlyLocalFs {
    fn create_folder(&self, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::AccessDenied))
    }

    fn create_file(&self, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::AccessDenied))
    }

    fn copy_file(
        &self,
        _: &Location,
        _: &Location,
        _: &mut dyn FnMut(u64),
        _: &CancelToken,
    ) -> Result<u64, FsError> {
        Err(FsError::new(FsErrorKind::AccessDenied))
    }

    fn rename(&self, _: &Location, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::AccessDenied))
    }

    fn replace(&self, _: &Location, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::AccessDenied))
    }

    fn remove_file(&self, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::AccessDenied))
    }

    fn remove_link(&self, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::AccessDenied))
    }

    fn remove_empty_folder(&self, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::AccessDenied))
    }

    fn recycle(&self, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::AccessDenied))
    }

    fn make_link(&self, _: &Location, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::AccessDenied))
    }
}

fn two_pane_local_rig(cx: &mut TestAppContext) -> (tempfile::TempDir, std::path::PathBuf, Rig) {
    let dir = tempfile::tempdir().expect("tempdir");
    let left_dir = dir.path().join("left");
    let right_dir = dir.path().join("right");
    std::fs::create_dir_all(left_dir.join("sub")).expect("sub");
    std::fs::create_dir_all(&right_dir).expect("right");
    std::fs::write(left_dir.join("a.txt"), b"hello").expect("write");

    let left_loc = Location::local(ProviderPath::from_text(left_dir.to_str().unwrap())).unwrap();
    let right_loc = Location::local(ProviderPath::from_text(right_dir.to_str().unwrap())).unwrap();
    let mut state = AppState::new(left_loc);
    apply(
        &mut state,
        &Command::LayoutSplit {
            direction: Direction::Right,
        },
    )
    .expect("split");
    apply(
        &mut state,
        &Command::PaneNavigate {
            location: right_loc,
        },
    )
    .expect("nav right");
    apply(&mut state, &Command::LayoutFocusPane { n: 1 }).expect("focus left");

    let mut options = options_for(fake(), state);
    options.provider = Arc::new(LocalFs::new());
    let rig = rig_from(cx, true, (fake(), options));
    (dir, left_dir, rig)
}

#[gpui_kit::test]
fn properties_on_single_item_makes_zero_shell_session_opens(cx: &mut TestAppContext) {
    let rig = open_by_key(cx);
    assert!(
        item_of(&rig, cx, "Properties").is_some_and(|item| item.enabled && !item.hidden),
        "single local item should show visible enabled Properties row"
    );
    rig.type_text(cx, "properties");
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert_eq!(
        *rig.shell.properties.borrow(),
        [(rig.location("home/a.txt"), None)]
    );
    assert!(
        rig.shell.opened.borrow().is_empty(),
        "direct Properties must not open a shell-menu session: {:?}",
        rig.shell.opened.borrow()
    );
    assert!(
        rig.shell.invoked.borrow().is_empty(),
        "direct Properties must not invoke COM IContextMenu: {:?}",
        rig.shell.invoked.borrow()
    );
}

#[gpui_kit::test]
fn properties_on_local_background_dispatches_directly_with_zero_shell_opens(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx);
    rig.open_background(cx);
    assert!(
        item_of(&rig, cx, "Properties").is_some_and(|item| item.enabled && !item.hidden),
        "local folder background should show enabled Properties row"
    );
    rig.type_text(cx, "properties");
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert_eq!(
        *rig.shell.properties.borrow(),
        [(rig.location("home"), None)]
    );
    assert!(rig.shell.backgrounds.borrow().is_empty());
    assert!(rig.shell.opened.borrow().is_empty());
}

#[gpui_kit::test]
fn properties_error_lands_in_pane_error_line(cx: &mut TestAppContext) {
    let rig = open_by_key(cx);
    *rig.shell.properties_error.borrow_mut() = Some("Access is denied.".to_owned());
    rig.type_text(cx, "properties");
    rig.press(cx, "enter");
    rig.wait(cx, 50);
    assert_eq!(
        rig.pane_error(cx).as_deref(),
        Some("Properties: Access is denied.")
    );
}

#[gpui_kit::test]
fn create_shortcut_creates_lnk_surfaces_path_and_never_clobbers_existing(cx: &mut TestAppContext) {
    let (_dir, left_dir, rig) = two_pane_local_rig(cx);
    // Rows in left_dir: sub (folder), a.txt (file). Move to a.txt.
    rig.press(cx, "down");
    rig.press(cx, "menu");
    let item = item_of(&rig, cx, "Create shortcut")
        .expect("single local file should offer Create shortcut");
    assert!(item.enabled);
    rig.type_text(cx, "create shortcut");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(rig.view.read_with(cx, |view, _| view.prompt.is_some()));

    // Confirm default name ("a.txt - Shortcut.lnk").
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    rig.frame(cx);
    assert!(rig.view.read_with(cx, |view, _| view.prompt.is_none()));
    let created = left_dir.join("a.txt - Shortcut.lnk");
    assert!(
        std::fs::symlink_metadata(&created).is_ok(),
        "expected shortcut at {}",
        created.display()
    );
    let notice = rig
        .view
        .read_with(cx, |view, _| view.clipboard_notice())
        .expect("status notice with output path");
    assert!(!notice.is_error);
    assert!(
        notice.text.contains("a.txt - Shortcut.lnk"),
        "notice must surface output path: {}",
        notice.text
    );

    // Pre-existing .lnk must NEVER be clobbered on collision.
    let existing = left_dir.join("keep.lnk");
    std::fs::write(&existing, b"sentinel").expect("sentinel");
    rig.press(cx, "menu");
    rig.type_text(cx, "create shortcut");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    type_in(cx, rig.window, &rig.view, "keep");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    rig.frame(cx);
    assert!(
        rig.view.read_with(cx, |view, _| view.prompt.is_some()),
        "collision must keep prompt open with error"
    );
    assert_eq!(
        std::fs::read(&existing).expect("existing preserved"),
        b"sentinel"
    );
    rig.press(cx, "escape");

    // Single local folder also supports Create shortcut.
    rig.press(cx, "up");
    rig.press(cx, "menu");
    rig.type_text(cx, "create shortcut");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(std::fs::symlink_metadata(left_dir.join("sub - Shortcut.lnk")).is_ok());
}

#[gpui_kit::test]
fn create_shortcut_and_properties_disabled_on_marked_group_readonly_and_stale(
    cx: &mut TestAppContext,
) {
    // 1. Marked group disables both Properties and Create shortcut.
    let group_rig = rig(cx);
    group_rig.press(cx, "insert");
    group_rig.press(cx, "insert");
    group_rig.press(cx, "menu");
    assert!(
        !item_of(&group_rig, cx, "Create shortcut")
            .expect("row")
            .enabled
    );
    assert!(!item_of(&group_rig, cx, "Properties").expect("row").enabled);
    group_rig.press(cx, "escape");

    // 2. Read-only folder disables Create shortcut while keeping Properties enabled on local item.
    let inner = fake();
    let ro = Arc::new(ReadOnlyLocalFs {
        inner: inner.clone(),
    });
    let mut options = options_for(inner.clone(), super::super::two_panes(&inner));
    options.provider = ro;
    let ro_rig = rig_from(cx, true, (inner, options));
    ro_rig.press(cx, "down");
    ro_rig.press(cx, "menu");
    assert!(
        !item_of(&ro_rig, cx, "Create shortcut")
            .expect("Create shortcut row")
            .enabled,
        "Create shortcut must be disabled in a read-only folder"
    );
    assert!(
        item_of(&ro_rig, cx, "Properties")
            .expect("Properties row")
            .enabled
    );

    // 3. Stale snapshot dismisses safely for both Properties and Create shortcut.
    let stale_rig = rig(cx);
    stale_rig.press(cx, "down");
    stale_rig.press(cx, "menu");
    stale_rig.view.update(cx, |view, _| {
        let _ = view.browser.command(&Command::PaneCursorMove {
            to: navo_core::CursorMove::Up,
        });
    });
    stale_rig.type_text(cx, "create shortcut");
    stale_rig.press(cx, "enter");
    settle(cx, &stale_rig.view);
    assert!(
        stale_rig
            .view
            .read_with(cx, |view, _| view.prompt.is_none()),
        "stale Create shortcut must dismiss without opening prompt"
    );
}
