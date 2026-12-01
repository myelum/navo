//! E7b: crash-safe editor drafts — debounced background autosave via `navo_store::DraftStore`,
//! deletion on clean save or explicit discard, and calm restore banner on reopen.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use navo_core::Location;
use navo_store::{DRAFT_DEBOUNCE_DELAY, DraftFileStamp, DraftStore};
use tempfile::TempDir;

use super::{editor_text, redraw, text_of, visible, window_with};
use crate::window_view::NavoWindow;
use crate::window_view::tests::{fake, press, settle, type_in};
use crate::window_view::viewer::{FileHooks, FileStamp, FileText, Head, Kinds, Saved};

#[derive(Clone)]
struct Disk {
    text: String,
    stamp: FileStamp,
    writes: usize,
}

type SharedDisk = Arc<Mutex<Disk>>;

fn draft_file_stamp(stamp: FileStamp) -> DraftFileStamp {
    DraftFileStamp {
        size: stamp.len,
        modified_unix_secs: stamp.modified_ms.div_euclid(1_000),
        modified_subsec_nanos: u32::try_from(stamp.modified_ms.rem_euclid(1_000))
            .unwrap_or(0)
            .saturating_mul(1_000_000),
    }
}

fn target_path(location: &Location) -> PathBuf {
    PathBuf::from(location.as_str())
}

fn draft_hooks(disk: &SharedDisk, store: &Arc<DraftStore>) -> FileHooks {
    let head = disk.clone();
    let read = disk.clone();
    let write = disk.clone();
    let load_store = store.clone();
    let save_store = store.clone();
    let del_store = store.clone();
    FileHooks {
        head: Arc::new(move |_| {
            let disk = head.lock().expect("disk");
            Ok(Head {
                bytes: disk.text.as_bytes().to_vec(),
                len: disk.text.len() as u64,
            })
        }),
        read: Arc::new(move |_| {
            let disk = read.lock().expect("disk");
            Ok(FileText {
                stamp: Some(disk.stamp),
                ..FileText::plain(disk.text.clone())
            })
        }),
        write: Arc::new(move |_, save| {
            let mut disk = write.lock().expect("disk");
            disk.text = save.text.to_owned();
            disk.stamp = FileStamp {
                len: disk.text.len() as u64,
                modified_ms: disk.stamp.modified_ms + 5_000,
            };
            disk.writes += 1;
            Ok(Saved {
                stamp: Some(disk.stamp),
                ends: None,
            })
        }),
        load_draft: Arc::new(move |location| {
            load_store
                .load(&target_path(location))
                .map_err(|error| error.to_string())
        }),
        save_draft: Arc::new(move |location, content, stamp| {
            save_store
                .save(&target_path(location), content, stamp.map(draft_file_stamp))
                .map_err(|error| error.to_string())
        }),
        delete_draft: Arc::new(move |location| {
            let _ = del_store.remove(&target_path(location));
        }),
        ..FileHooks::none()
    }
}

struct Rig {
    _dir: TempDir,
    store: Arc<DraftStore>,
    disk: SharedDisk,
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
    file_path: PathBuf,
}

impl Rig {
    fn open(
        cx: &mut TestAppContext,
        initial: &str,
        preseed: Option<(&[u8], Option<FileStamp>)>,
    ) -> Self {
        let dir = TempDir::new().expect("tempdir");
        let store = Arc::new(DraftStore::new(dir.path().join("drafts")));
        let initial_stamp = FileStamp {
            len: initial.len() as u64,
            modified_ms: 1_700_000_000_000,
        };
        let disk = Arc::new(Mutex::new(Disk {
            text: initial.to_owned(),
            stamp: initial_stamp,
            writes: 0,
        }));
        let fs = fake();
        let (window, view) = window_with(cx, fs, draft_hooks(&disk, &store), Kinds::builtin());
        press(cx, window, &view, "down");
        let file_path = view.read_with(cx, |view, _| {
            let tab = view.browser.state().active_tab();
            let entry = tab.listing().expect("listing").get(1).expect("entry");
            let loc = tab.entry_location(&entry.name).expect("loc");
            target_path(&loc)
        });
        if let Some((draft_bytes, stamp)) = preseed {
            store
                .save(&file_path, draft_bytes, stamp.map(draft_file_stamp))
                .expect("preseed draft");
        }
        press(cx, window, &view, "f3");
        settle(cx, &view);
        redraw(cx, window);
        Self {
            _dir: dir,
            store,
            disk,
            window,
            view,
            file_path,
        }
    }

    fn advance(&self, cx: &mut TestAppContext, delay: Duration) {
        cx.executor().advance_clock(delay);
        settle(cx, &self.view);
        redraw(cx, self.window);
    }

    fn has_draft(&self) -> bool {
        self.store.has_draft(&self.file_path).expect("has_draft")
    }

    fn draft_text(&self) -> Option<String> {
        self.store
            .load(&self.file_path)
            .expect("load draft")
            .map(|rec| String::from_utf8(rec.content).expect("utf8"))
    }
}

#[gpui_kit::test]
fn dirty_edits_autosave_a_durable_draft_after_debounce(cx: &mut TestAppContext) {
    let rig = Rig::open(cx, "hello\n", None);
    press(cx, rig.window, &rig.view, "ctrl-e");
    press(cx, rig.window, &rig.view, "ctrl-end");
    type_in(cx, rig.window, &rig.view, "world");

    rig.advance(cx, Duration::from_millis(500));
    assert!(!rig.has_draft(), "draft must wait for debounce delay");

    type_in(cx, rig.window, &rig.view, "!");
    rig.advance(cx, Duration::from_millis(700));
    assert!(!rig.has_draft(), "newer edit must reset debounce timer");

    rig.advance(cx, DRAFT_DEBOUNCE_DELAY);
    assert!(rig.has_draft(), "draft must be saved once debounce elapses");
    assert_eq!(rig.draft_text().as_deref(), Some("hello\nworld!"));
}

#[gpui_kit::test]
fn clean_save_deletes_the_saved_draft(cx: &mut TestAppContext) {
    let rig = Rig::open(cx, "alpha\n", None);
    press(cx, rig.window, &rig.view, "ctrl-e");
    type_in(cx, rig.window, &rig.view, "X");
    rig.advance(cx, DRAFT_DEBOUNCE_DELAY + Duration::from_millis(100));
    assert!(rig.has_draft());

    press(cx, rig.window, &rig.view, "ctrl-s");
    settle(cx, &rig.view);
    redraw(cx, rig.window);
    assert!(!rig.has_draft(), "clean save must delete the draft");
    assert_eq!(rig.disk.lock().expect("disk").text, "Xalpha\n");
}

#[gpui_kit::test]
fn discarding_edits_on_close_deletes_the_saved_draft(cx: &mut TestAppContext) {
    let rig = Rig::open(cx, "alpha\n", None);
    press(cx, rig.window, &rig.view, "ctrl-e");
    type_in(cx, rig.window, &rig.view, "Z");
    rig.advance(cx, DRAFT_DEBOUNCE_DELAY + Duration::from_millis(100));
    assert!(rig.has_draft());

    press(cx, rig.window, &rig.view, "escape");
    assert!(rig.has_draft(), "first Esc only warns, keeps draft");

    press(cx, rig.window, &rig.view, "escape");
    settle(cx, &rig.view);
    assert!(
        !rig.has_draft(),
        "second Esc discards edits and deletes draft"
    );
}

#[gpui_kit::test]
fn reopening_with_crash_draft_shows_banner_and_restores_on_click(cx: &mut TestAppContext) {
    let stamp = FileStamp {
        len: 9,
        modified_ms: 1_700_000_000_000,
    };
    let rig = Rig::open(cx, "original\n", Some((b"recovered\n", Some(stamp))));
    assert!(visible(cx, rig.window, "editor-draft-banner"));
    assert!(visible(cx, rig.window, "editor-draft-restore"));
    assert!(visible(cx, rig.window, "editor-draft-discard"));
    let banner_text = text_of(cx, rig.window, "editor-draft-banner");
    assert!(
        banner_text.contains("Unsaved draft found"),
        "banner copy: {banner_text}"
    );
    assert_eq!(editor_text(cx, &rig.view), "original\n");

    cx.update_window(rig.window, |_, window, cx| {
        window.click("editor-draft-restore", cx);
    })
    .expect("click restore");
    settle(cx, &rig.view);
    redraw(cx, rig.window);

    assert!(!visible(cx, rig.window, "editor-draft-banner"));
    assert_eq!(editor_text(cx, &rig.view), "recovered\n");
    let editing = rig.view.read_with(cx, |view, cx| {
        view.viewer.as_ref().is_some_and(|v| v.is_editing(cx))
    });
    assert!(editing, "restoring a draft must enter edit mode");

    press(cx, rig.window, &rig.view, "ctrl-s");
    settle(cx, &rig.view);
    assert_eq!(rig.disk.lock().expect("disk").text, "recovered\n");
    assert!(!rig.has_draft(), "saving restored draft must delete it");
}

#[gpui_kit::test]
fn discard_button_deletes_draft_and_keeps_disk_text(cx: &mut TestAppContext) {
    let rig = Rig::open(cx, "original\n", Some((b"stale draft\n", None)));
    assert!(visible(cx, rig.window, "editor-draft-banner"));

    cx.update_window(rig.window, |_, window, cx| {
        window.click("editor-draft-discard", cx);
    })
    .expect("click discard");
    settle(cx, &rig.view);
    redraw(cx, rig.window);

    assert!(!visible(cx, rig.window, "editor-draft-banner"));
    assert_eq!(editor_text(cx, &rig.view), "original\n");
    assert!(!rig.has_draft());
}

#[gpui_kit::test]
fn keyboard_shortcuts_restore_and_discard_crash_drafts(cx: &mut TestAppContext) {
    let rig = Rig::open(cx, "base\n", Some((b"via keyboard\n", None)));
    assert!(visible(cx, rig.window, "editor-draft-banner"));
    press(cx, rig.window, &rig.view, "alt-shift-r");
    settle(cx, &rig.view);
    redraw(cx, rig.window);
    assert!(!visible(cx, rig.window, "editor-draft-banner"));
    assert_eq!(editor_text(cx, &rig.view), "via keyboard\n");

    let rig2 = Rig::open(cx, "base\n", Some((b"discard via key\n", None)));
    assert!(visible(cx, rig2.window, "editor-draft-banner"));
    press(cx, rig2.window, &rig2.view, "alt-shift-d");
    settle(cx, &rig2.view);
    redraw(cx, rig2.window);
    assert!(!visible(cx, rig2.window, "editor-draft-banner"));
    assert_eq!(editor_text(cx, &rig2.view), "base\n");
    assert!(!rig2.has_draft());
}

#[gpui_kit::test]
fn identical_draft_is_cleaned_silently_and_changed_disk_warns(cx: &mut TestAppContext) {
    let rig_same = Rig::open(cx, "same\n", Some((b"same\n", None)));
    assert!(
        !visible(cx, rig_same.window, "editor-draft-banner"),
        "identical draft should not prompt"
    );
    assert!(!rig_same.has_draft(), "identical stale draft is removed");

    let older_stamp = FileStamp {
        len: 4,
        modified_ms: 1_600_000_000_000,
    };
    let rig_changed = Rig::open(
        cx,
        "newer on disk\n",
        Some((b"old draft\n", Some(older_stamp))),
    );
    assert!(visible(cx, rig_changed.window, "editor-draft-banner"));
    let banner_text = text_of(cx, rig_changed.window, "editor-draft-banner");
    assert!(
        banner_text.contains("changed on disk"),
        "expected disk-changed warning, got: {banner_text}"
    );
}
