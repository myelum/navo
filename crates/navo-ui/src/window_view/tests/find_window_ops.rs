use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, px, size};
use navo_core::find::{FileHits, LineHit};
use navo_core::{EntryKind, Location, OpKind, ProviderPath};
use navo_fs::find::{FindProgress, FoundBatch, FoundFile, FoundOrigin};
use navo_fs::{Attributes, FakeFs, FsEntry, Provider};

use super::super::NavoWindow;
use super::{fake, home_beside_dest, open_options, options_for, settle};
use crate::find_results::rows::Row;

struct Rig {
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
    fs: Arc<FakeFs>,
    home: Location,
}

fn rig(cx: &mut TestAppContext) -> Rig {
    let fs = fake();
    let home = fs.location("home");
    let state = home_beside_dest(&fs);
    let (window, view) = open_options(cx, options_for(Arc::clone(&fs), state));
    settle(cx, &view);
    view.update(cx, |view, _| {
        view.browser
            .set_find_walk(Arc::new(|_, _, _, _| Ok(FindProgress::default())));
    });
    Rig {
        window,
        view,
        fs,
        home,
    }
}

fn found_from_fs(fs: &FakeFs, relative: &str, line_text: &str) -> FoundFile {
    let entry = fs
        .metadata(&fs.location(&format!("home/{relative}")))
        .expect("fake fs entry");
    FoundFile {
        relative: ProviderPath::from_text(relative),
        entry,
        hits: FileHits {
            hits: vec![LineHit {
                line: 1,
                column: 1,
                text: line_text.into(),
            }],
            total: 1,
            skipped: None,
        },
        origin: Default::default(),
    }
}

fn archive_found(relative: &str) -> FoundFile {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    FoundFile {
        relative: ProviderPath::from_text(relative),
        entry: FsEntry {
            name: ProviderPath::from_text(name),
            kind: EntryKind::File,
            size: 12,
            modified_ms: None,
            attributes: Attributes::default(),
        },
        hits: FileHits {
            hits: vec![LineHit {
                line: 1,
                column: 1,
                text: "needle inside archive".into(),
            }],
            total: 1,
            skipped: None,
        },
        origin: FoundOrigin::Member(name.to_owned()),
    }
}

impl Rig {
    fn open_find(&self, cx: &mut TestAppContext) -> AnyWindowHandle {
        let view = self.view.clone();
        cx.update_window(self.window, |_, window, cx| {
            view.update(cx, |view, cx| view.open_find(window, cx));
        })
        .expect("navo window");
        cx.run_until_parked();
        let handle = self
            .view
            .read_with(cx, |view, _| view.find.window_handle())
            .expect("find window handle");
        cx.simulate_window_resize(handle, size(px(640.), px(420.)));
        cx.run_until_parked();
        handle
    }

    fn add_tab(&self, cx: &mut TestAppContext, text: &str, files: Vec<FoundFile>) -> u64 {
        let count = u64::try_from(files.len()).unwrap_or(u64::MAX);
        let batch = FoundBatch {
            files,
            progress: FindProgress {
                scanned: count,
                hits: count,
                matched: count,
                skipped: 0,
                current: None,
            },
        };
        let base = self.home.clone();
        self.view.update(cx, |view, cx| {
            view.find.book().update(cx, |book, cx| {
                let id = book.add(text, base);
                let tab = book.tab_mut(id).expect("tab");
                tab.store.push(0, &batch).expect("batch fits");
                tab.progress = batch.progress.clone();
                tab.rebuild_rows(Instant::now());
                cx.notify();
                id
            })
        })
    }

    fn press_in(&self, cx: &mut TestAppContext, handle: AnyWindowHandle, key: &str) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        })
        .expect("window");
        settle(cx, &self.view);
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .expect("window");
        cx.run_until_parked();
    }

    fn is_window_active(&self, cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
        cx.update_window(handle, |_, window, _| window.is_window_active())
            .expect("window")
    }
}

#[gpui_kit::test]
fn f5_and_f6_open_confirm_dialog_in_find_window_only(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let _ = rig.add_tab(
        cx,
        "needle",
        vec![found_from_fs(
            &rig.fs,
            "docs/report.txt",
            "needle in report",
        )],
    );
    let find = rig.open_find(cx);

    // Rows: 0=Folder("docs"), 1=File("report.txt"), 2=Line(1). Cursor on Line resolves to its file.
    rig.press_in(cx, find, "down");
    rig.press_in(cx, find, "down");
    rig.press_in(cx, find, "f5");

    let (op_id, kind) = rig.view.read_with(cx, |view, _| {
        let pending = view.browser.pending().expect("pending copy op");
        (pending.id, pending.plan.kind)
    });
    assert_eq!(kind, OpKind::Copy);
    assert_eq!(
        rig.view.read_with(cx, |view, _| view.find.op()),
        Some(op_id),
        "FindHost.op must record the results-window op id"
    );

    // Navo's main window must NOT render the dialog.
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("scrim").is_none(),
            "Navo main window must not render a scrim for FindWindow's pending op"
        );
    })
    .expect("navo window");
    let navo_dialog_none = rig.view.update(cx, |view, cx| view.dialog(cx).is_none());
    assert!(
        navo_dialog_none,
        "NavoWindow::dialog() must return None for find.op"
    );

    // FindWindow MUST render the confirm dialog over its scrim (advance past sheet::rise).
    cx.update_window(find, |_, window, cx| window.render_frame(cx))
        .expect("find window");
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("scrim").visible());
        assert!(window.find(("confirm", op_id)).visible());
    })
    .expect("find window");

    // Cancel and verify F6 opens Move dialog in FindWindow only.
    rig.press_in(cx, find, "escape");
    rig.press_in(cx, find, "f6");
    let (move_id, move_kind) = rig.view.read_with(cx, |view, _| {
        let pending = view.browser.pending().expect("pending move op");
        (pending.id, pending.plan.kind)
    });
    assert_eq!(move_kind, OpKind::Move);
    assert_eq!(
        rig.view.read_with(cx, |view, _| view.find.op()),
        Some(move_id)
    );
    cx.update_window(find, |_, window, cx| window.render_frame(cx))
        .expect("find window");
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("scrim").visible());
        assert!(window.find(("confirm", move_id)).visible());
    })
    .expect("find window");
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("scrim").is_none());
    })
    .expect("navo window");
}

#[gpui_kit::test]
fn archive_entries_are_excluded_with_localized_notice_above_results(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let _ = rig.add_tab(
        cx,
        "needle",
        vec![
            archive_found("bundle.zip/inside.txt"),
            found_from_fs(&rig.fs, "docs/report.txt", "needle in report"),
        ],
    );
    let find = rig.open_find(cx);

    // Cursor on archive file only (Row 0 = Folder("bundle.zip"), Row 1 = File("inside.txt")).
    rig.press_in(cx, find, "down");
    rig.press_in(cx, find, "f5");

    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_none()),
        "archive-only F5 must not open a copy plan"
    );
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let notice = window.find("find-state-op-notice");
        assert!(notice.visible());
        let label = notice.label().expect("archive notice label");
        assert!(
            label.contains('1') && label.to_lowercase().contains("archive"),
            "expected localized archive skip count notice, got {label:?}"
        );
        assert!(
            window.find("find-results-list").visible(),
            "results list must remain visible under the notice"
        );
    })
    .expect("find window");

    // Mark both archive and real files: archive is excluded with notice, real file plans cleanly.
    rig.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            let tab = book.active_mut().expect("active tab");
            tab.marks.insert(0);
            tab.marks.insert(1);
            cx.notify();
        });
    });
    rig.press_in(cx, find, "f5");

    let sources: Vec<String> = rig.view.read_with(cx, |view, _| {
        view.browser
            .pending()
            .expect("pending copy for non-archive file")
            .sources
            .iter()
            .map(|loc| loc.as_str().to_owned())
            .collect()
    });
    assert_eq!(sources.len(), 1);
    assert!(sources[0].ends_with("home/docs/report.txt"));

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("find-state-op-notice").visible());
        assert!(window.find("scrim").visible());
    })
    .expect("find window");
}

#[gpui_kit::test]
fn escape_cancels_op_dialog_refocuses_results_and_leaves_navo_focus_untouched(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx);
    let _ = rig.add_tab(
        cx,
        "needle",
        vec![
            found_from_fs(&rig.fs, "docs/report.txt", "needle in report"),
            found_from_fs(&rig.fs, "a.txt", "needle in a"),
        ],
    );
    // Blur Navo's window focus so any stray `focus_core_pane` call is immediately detectable.
    cx.update_window(rig.window, |_, window, cx| window.blur(cx))
        .expect("navo window");
    let navo_focus_before = cx
        .update_window(rig.window, |_, window, cx| window.focused(cx))
        .expect("navo window");
    assert!(navo_focus_before.is_none());

    let find = rig.open_find(cx);
    rig.press_in(cx, find, "down");
    rig.press_in(cx, find, "f5");

    assert!(rig.view.read_with(cx, |view, _| view.find.op().is_some()));

    rig.press_in(cx, find, "escape");

    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_none())
    );
    assert!(rig.view.read_with(cx, |view, _| view.find.op().is_none()));
    assert!(rig.is_window_active(cx, find));
    assert!(!rig.is_window_active(cx, rig.window));

    let navo_focus_after = cx
        .update_window(rig.window, |_, window, cx| window.focused(cx))
        .expect("navo window");
    assert_eq!(
        navo_focus_after, navo_focus_before,
        "cancelling the Find op dialog must not touch Navo's focus"
    );

    // Results list must be refocused so keyboard navigation works immediately.
    let cursor_before = rig.view.read_with(cx, |view, cx| {
        view.find.book().read(cx).active().and_then(|t| t.cursor)
    });
    rig.press_in(cx, find, "down");
    let cursor_after = rig.view.read_with(cx, |view, cx| {
        view.find.book().read(cx).active().and_then(|t| t.cursor)
    });
    assert_ne!(
        cursor_before, cursor_after,
        "FindWindow results list must regain focus after Esc cancels the op dialog"
    );
}

#[gpui_kit::test]
fn confirming_op_dialog_copies_and_moves_files_cleanly(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let _ = rig.add_tab(
        cx,
        "needle",
        vec![
            found_from_fs(&rig.fs, "docs/report.txt", "needle in report"),
            found_from_fs(&rig.fs, "a.txt", "needle in a"),
        ],
    );
    cx.update_window(rig.window, |_, window, cx| window.blur(cx))
        .expect("navo window");

    let find = rig.open_find(cx);

    // Copy docs/report.txt (Row 0 = Folder("docs"), Row 1 = File("report.txt")).
    rig.press_in(cx, find, "down");
    rig.press_in(cx, find, "f5");
    rig.press_in(cx, find, "enter");
    settle(cx, &rig.view);

    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_none())
    );
    assert!(rig.view.read_with(cx, |view, _| view.find.op().is_none()));
    assert!(
        rig.fs
            .metadata(&rig.fs.location("dest/docs/report.txt"))
            .is_ok()
    );
    assert!(
        rig.fs
            .metadata(&rig.fs.location("home/docs/report.txt"))
            .is_ok()
    );
    assert!(rig.is_window_active(cx, find));
    assert!(
        cx.update_window(rig.window, |_, window, cx| window.focused(cx))
            .expect("navo window")
            .is_none(),
        "confirming the Find op dialog must leave Navo's focus untouched"
    );

    // Move a.txt: jump to its File(1) row and press F6 then Enter.
    rig.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            book.active_mut().expect("tab").cursor = Some(Row::File(1));
            cx.notify();
        });
    });
    rig.press_in(cx, find, "f6");
    rig.press_in(cx, find, "enter");
    settle(cx, &rig.view);

    assert!(rig.view.read_with(cx, |view, _| view.find.op().is_none()));
    assert!(rig.fs.metadata(&rig.fs.location("dest/a.txt")).is_ok());
    assert!(rig.fs.metadata(&rig.fs.location("home/a.txt")).is_err());
}

#[gpui_kit::test]
fn multi_root_single_root_selection_preserves_relative_folders_on_copy(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let other_root = rig.fs.location("other");
    let unrelated_base = rig.fs.location("dest");
    let file = found_from_fs(&rig.fs, "docs/report.txt", "needle in report");
    let batch = FoundBatch {
        files: vec![file],
        progress: FindProgress {
            scanned: 1,
            hits: 1,
            matched: 1,
            skipped: 0,
            current: None,
        },
    };
    let home_root = rig.home.clone();
    rig.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            let id = book.add("needle in:home in:other", unrelated_base);
            let tab = book.tab_mut(id).expect("tab");
            tab.roots = vec![home_root, other_root];
            tab.store.push(0, &batch).expect("batch fits");
            tab.progress = batch.progress.clone();
            tab.rebuild_rows(Instant::now());
            cx.notify();
        });
    });

    let find = rig.open_find(cx);
    rig.press_in(cx, find, "down");
    rig.press_in(cx, find, "f5");
    rig.press_in(cx, find, "enter");
    settle(cx, &rig.view);

    assert!(
        rig.fs
            .metadata(&rig.fs.location("dest/docs/report.txt"))
            .is_ok(),
        "copying hits from one root of a multi-root search must preserve relative folders"
    );
}
