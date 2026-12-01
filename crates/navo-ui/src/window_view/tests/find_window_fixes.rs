//! Review fixes for the results window: typing in the query editor, a modal confirm dialog,
//! unsaved viewer edits on F3, search-time file identity, plans in flight and archive hits.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, px, size};
use navo_core::find::{FileHits, FindQuery, LineHit};
use navo_core::{AppState, Command, Direction, Location, ProviderPath, apply};
use navo_fs::archive::{ArchiveEntry, ArchiveFormat, ArchiveKind, ArchiveListing};
use navo_fs::find::{FindProgress, FoundBatch, FoundFile, FoundOrigin, walk_files};
use navo_fs::{CancelToken, FakeFs, LocalFs, Provider, ProviderOps};

use super::super::{FileHooks, FileStamp, FileText, Head, NavoWindow, StartOptions};
use super::{fake, home_beside_dest, open_options, options_for, press, settle, type_in};
use crate::browser::JobStatus;
use crate::find_results::rows::Row;

const TEXT: &str = "line 1\nline 2\nline 3\nline 4 needle\nline 5\n";

struct Rig {
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
    fs: Arc<FakeFs>,
    home: Location,
}

fn editable_files(len: u64) -> FileHooks {
    FileHooks {
        read: Arc::new(move |_| {
            Ok(FileText {
                stamp: Some(FileStamp {
                    len,
                    modified_ms: 1,
                }),
                ..FileText::plain(TEXT)
            })
        }),
        head: Arc::new(move |_| {
            Ok(Head {
                bytes: TEXT.as_bytes().to_vec(),
                len,
            })
        }),
        paged: Arc::new(|_| Err("No paged view here.".to_owned())),
        ..FileHooks::none()
    }
}

fn start(cx: &mut TestAppContext, options: StartOptions) -> (AnyWindowHandle, Entity<NavoWindow>) {
    let (window, view) = open_options(cx, options);
    settle(cx, &view);
    view.update(cx, |view, _| {
        view.browser
            .set_find_walk(Arc::new(|_, _, _, _| Ok(FindProgress::default())));
    });
    (window, view)
}

fn rig(cx: &mut TestAppContext) -> Rig {
    let fs = fake();
    let home = fs.location("home");
    let state = home_beside_dest(&fs);
    let len = u64::try_from(TEXT.len()).unwrap_or(u64::MAX);
    let options = StartOptions {
        files: editable_files(len),
        ..options_for(Arc::clone(&fs), state)
    };
    let (window, view) = start(cx, options);
    Rig {
        window,
        view,
        fs,
        home,
    }
}

/// A hit as the walk would report it for a file of the fake disk, file ID included.
fn hit(fs: &FakeFs, relative: &str, lines: &[u64]) -> FoundFile {
    let location = fs.location(&format!("home/{relative}"));
    let entry = fs.metadata(&location).expect("fake fs entry");
    let identity = fs.file_identity(&location).expect("identity");
    let hits: Vec<LineHit> = lines
        .iter()
        .map(|&line| LineHit {
            line,
            column: 1,
            text: format!("needle on {line}"),
        })
        .collect();
    FoundFile {
        relative: ProviderPath::from_text(relative),
        entry,
        hits: FileHits {
            total: u32::try_from(hits.len()).unwrap_or(u32::MAX),
            hits,
            skipped: None,
        },
        origin: identity.map_or(FoundOrigin::Disk, FoundOrigin::Identity),
    }
}

fn open_find(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<NavoWindow>,
) -> AnyWindowHandle {
    let owner = view.clone();
    cx.update_window(window, |_, window, cx| {
        owner.update(cx, |view, cx| view.open_find(window, cx));
    })
    .expect("navo window");
    cx.run_until_parked();
    let handle = view
        .read_with(cx, |view, _| view.find.window_handle())
        .expect("find window handle");
    cx.simulate_window_resize(handle, size(px(640.), px(420.)));
    cx.run_until_parked();
    handle
}

fn add_tab(
    cx: &mut TestAppContext,
    view: &Entity<NavoWindow>,
    base: Location,
    files: Vec<FoundFile>,
) {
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
    view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            let id = book.add("needle", base);
            let tab = book.tab_mut(id).expect("tab");
            tab.store.push(0, &batch).expect("batch fits");
            tab.progress = batch.progress.clone();
            tab.rebuild_rows(Instant::now());
            cx.notify();
        });
    });
}

fn set_cursor(cx: &mut TestAppContext, view: &Entity<NavoWindow>, row: Row) {
    view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            book.active_mut().expect("tab").cursor = Some(row);
            cx.notify();
        });
    });
}

fn cursor(cx: &TestAppContext, view: &Entity<NavoWindow>) -> Option<Row> {
    view.read_with(cx, |view, cx| {
        view.find.book().read(cx).active().and_then(|t| t.cursor)
    })
}

fn marks(cx: &TestAppContext, view: &Entity<NavoWindow>) -> Vec<u32> {
    view.read_with(cx, |view, cx| {
        view.find
            .book()
            .read(cx)
            .active()
            .map(|tab| tab.marks.iter().copied().collect())
            .unwrap_or_default()
    })
}

fn edit_text(cx: &TestAppContext, view: &Entity<NavoWindow>) -> Option<String> {
    view.read_with(cx, |view, cx| {
        view.find
            .view()
            .and_then(|find| find.read(cx).edit_text(cx))
    })
}

/// Keys pressed one after another with no turn of the executor between them, so a queued plan
/// has not landed when the next key arrives.
fn press_at_once(cx: &mut TestAppContext, handle: AnyWindowHandle, keys: &[&str]) {
    cx.update_window(handle, |_, window, cx| {
        for key in keys {
            window.render_frame(cx);
            window.press(key, cx);
        }
    })
    .expect("find window");
}

fn navo_has_dialog(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> bool {
    view.update(cx, |view, cx| view.dialog(cx).is_some())
}

fn exists(fs: &FakeFs, path: &str) -> bool {
    fs.metadata(&fs.location(path)).is_ok()
}

#[gpui_kit::test]
fn space_in_the_query_editor_types_a_space_and_marks_nothing(cx: &mut TestAppContext) {
    let rig = rig(cx);
    add_tab(
        cx,
        &rig.view,
        rig.home.clone(),
        vec![hit(&rig.fs, "a.txt", &[1])],
    );
    let find = open_find(cx, rig.window, &rig.view);
    set_cursor(cx, &rig.view, Row::File(0));

    press(cx, find, &rig.view, "ctrl-l");
    for key in ["f", "o", "o", "space", "b", "a", "r"] {
        press(cx, find, &rig.view, key);
    }

    assert_eq!(edit_text(cx, &rig.view).as_deref(), Some("foo bar"));
    assert!(marks(cx, &rig.view).is_empty(), "no row may be marked");

    press(cx, find, &rig.view, "f5");
    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_none()),
        "F5 while editing the query must not plan a copy"
    );
}

#[gpui_kit::test]
fn results_shortcuts_are_off_while_the_confirm_dialog_is_open(cx: &mut TestAppContext) {
    let rig = rig(cx);
    add_tab(
        cx,
        &rig.view,
        rig.home.clone(),
        vec![hit(&rig.fs, "a.txt", &[1, 2])],
    );
    let find = open_find(cx, rig.window, &rig.view);
    set_cursor(cx, &rig.view, Row::File(0));
    press(cx, find, &rig.view, "f5");
    let focused = rig
        .view
        .read_with(cx, |view, _| view.browser.state().focused_pane());

    for key in ["ctrl-l", "ctrl-u", "down", "up", "ctrl-r"] {
        press(cx, find, &rig.view, key);
    }

    assert_eq!(edit_text(cx, &rig.view), None, "Ctrl+L must not edit");
    let after = rig
        .view
        .read_with(cx, |view, _| view.browser.state().focused_pane());
    assert_eq!(after, focused, "Ctrl+U must not swap panes");
    assert_eq!(cursor(cx, &rig.view), Some(Row::File(0)));
    assert!(marks(cx, &rig.view).is_empty());
    assert!(rig.view.read_with(cx, |view, _| view.find.op().is_some()));

    // Closing the dialog brings the shortcuts back.
    press(cx, find, &rig.view, "escape");
    press(cx, find, &rig.view, "down");
    assert_ne!(cursor(cx, &rig.view), Some(Row::File(0)));
}

#[gpui_kit::test]
fn results_shortcuts_are_off_while_the_plan_is_still_running(cx: &mut TestAppContext) {
    let rig = rig(cx);
    add_tab(
        cx,
        &rig.view,
        rig.home.clone(),
        vec![hit(&rig.fs, "a.txt", &[1, 2])],
    );
    let find = open_find(cx, rig.window, &rig.view);
    set_cursor(cx, &rig.view, Row::File(0));

    press_at_once(cx, find, &["f6", "ctrl-l", "space", "down"]);

    assert_eq!(edit_text(cx, &rig.view), None);
    assert!(marks(cx, &rig.view).is_empty());
    assert_eq!(cursor(cx, &rig.view), Some(Row::File(0)));
}

fn dirty_report(cx: &mut TestAppContext, rig: &Rig) -> AnyWindowHandle {
    add_tab(
        cx,
        &rig.view,
        rig.home.clone(),
        vec![
            hit(&rig.fs, "docs/report.txt", &[4, 2]),
            hit(&rig.fs, "a.txt", &[1]),
        ],
    );
    let find = open_find(cx, rig.window, &rig.view);
    set_cursor(cx, &rig.view, Row::Line { file: 0, nth: 0 });
    press(cx, find, &rig.view, "f3");
    wait_for_editor(cx, rig);
    press(cx, rig.window, &rig.view, "ctrl-e");
    type_in(cx, rig.window, &rig.view, "x");
    assert!(viewer_text(cx, rig).contains('x'), "the buffer is edited");
    find
}

fn wait_for_editor(cx: &mut TestAppContext, rig: &Rig) {
    for _ in 0..50 {
        settle(cx, &rig.view);
        if rig
            .view
            .read_with(cx, |view, cx| view.viewer_cursor_line(cx).is_some())
        {
            break;
        }
    }
    cx.update_window(rig.window, |_, window, cx| window.render_frame(cx))
        .expect("navo window");
}

fn viewer_text(cx: &TestAppContext, rig: &Rig) -> String {
    rig.view
        .read_with(cx, |view, cx| view.viewer_text(cx))
        .unwrap_or_default()
}

fn viewer_path(cx: &TestAppContext, rig: &Rig) -> String {
    rig.view.read_with(cx, |view, _| {
        view.viewer_location()
            .map(|location| location.as_str().to_owned())
            .unwrap_or_default()
    })
}

#[gpui_kit::test]
fn f3_on_the_open_file_keeps_unsaved_edits_and_jumps_to_the_line(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let find = dirty_report(cx, &rig);
    let edited = viewer_text(cx, &rig);

    set_cursor(cx, &rig.view, Row::Line { file: 0, nth: 1 });
    press(cx, find, &rig.view, "f3");
    wait_for_editor(cx, &rig);

    assert_eq!(viewer_text(cx, &rig), edited, "unsaved edits must survive");
    assert_eq!(
        rig.view
            .read_with(cx, |view, cx| view.viewer_cursor_line(cx)),
        Some(1),
        "line 2 is editor line 1"
    );
    assert!(
        cx.update_window(rig.window, |_, window, _| window.is_window_active())
            .expect("navo window")
    );
}

#[gpui_kit::test]
fn f3_on_another_file_warns_before_dropping_unsaved_edits(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let find = dirty_report(cx, &rig);
    let edited = viewer_text(cx, &rig);

    set_cursor(cx, &rig.view, Row::File(1));
    press(cx, find, &rig.view, "f3");
    wait_for_editor(cx, &rig);

    assert!(viewer_path(cx, &rig).ends_with("docs/report.txt"));
    assert_eq!(viewer_text(cx, &rig), edited, "unsaved edits must survive");
    assert!(
        cx.update_window(rig.window, |_, window, _| window.is_window_active())
            .expect("navo window"),
        "the warning is shown in Navo"
    );
}

#[gpui_kit::test]
fn move_refuses_a_hit_replaced_by_a_file_of_equal_size_and_time(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let seen = hit(&rig.fs, "a.txt", &[1]);
    let before = rig.fs.metadata(&rig.fs.location("home/a.txt")).expect("a");
    add_tab(cx, &rig.view, rig.home.clone(), vec![seen]);
    let find = open_find(cx, rig.window, &rig.view);
    set_cursor(cx, &rig.view, Row::File(0));
    press(cx, find, &rig.view, "f6");
    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_some())
    );

    rig.fs.remove("home/a.txt");
    rig.fs.add_file("home/a.txt", 3);
    let after = rig.fs.metadata(&rig.fs.location("home/a.txt")).expect("a");
    assert_eq!(before, after, "same kind, size and time");
    press(cx, find, &rig.view, "enter");
    settle(cx, &rig.view);

    assert!(exists(&rig.fs, "home/a.txt"), "the replacement must stay");
    assert!(!exists(&rig.fs, "dest/a.txt"), "nothing may be moved");
    assert!(rig.view.read_with(cx, |view, _| {
        view.browser
            .jobs()
            .iter()
            .any(|job| matches!(job.status, JobStatus::Failed(_)))
    }));
}

#[gpui_kit::test]
fn a_second_f6_while_planning_is_ignored_and_the_dialog_stays_in_find(cx: &mut TestAppContext) {
    let rig = rig(cx);
    add_tab(
        cx,
        &rig.view,
        rig.home.clone(),
        vec![hit(&rig.fs, "a.txt", &[1])],
    );
    let find = open_find(cx, rig.window, &rig.view);
    set_cursor(cx, &rig.view, Row::File(0));

    press_at_once(cx, find, &["f6"]);
    let first = rig.view.read_with(cx, |view, _| view.find.op());
    press_at_once(cx, find, &["f6", "f5"]);
    assert_eq!(rig.view.read_with(cx, |view, _| view.find.op()), first);
    settle(cx, &rig.view);

    assert_eq!(rig.view.read_with(cx, |view, _| view.find.op()), first);
    assert_eq!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().map(|p| p.id)),
        first
    );
    assert!(!navo_has_dialog(cx, &rig.view));
}

#[gpui_kit::test]
fn closing_the_results_window_while_planning_drops_the_late_plan(cx: &mut TestAppContext) {
    let rig = rig(cx);
    add_tab(
        cx,
        &rig.view,
        rig.home.clone(),
        vec![hit(&rig.fs, "a.txt", &[1])],
    );
    let find = open_find(cx, rig.window, &rig.view);
    set_cursor(cx, &rig.view, Row::File(0));

    press_at_once(cx, find, &["f6"]);
    let view = rig.view.clone();
    cx.update_window(rig.window, |_, _, cx| {
        view.update(cx, |view, cx| view.close_find(cx));
    })
    .expect("navo window");
    settle(cx, &rig.view);

    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_none())
    );
    assert!(!navo_has_dialog(cx, &rig.view), "no dialog pops up in Navo");
}

#[gpui_kit::test]
fn escape_while_planning_cancels_the_plan_and_keeps_the_window(cx: &mut TestAppContext) {
    let rig = rig(cx);
    add_tab(
        cx,
        &rig.view,
        rig.home.clone(),
        vec![hit(&rig.fs, "a.txt", &[1])],
    );
    let find = open_find(cx, rig.window, &rig.view);
    set_cursor(cx, &rig.view, Row::File(0));

    press_at_once(cx, find, &["f6", "escape"]);
    settle(cx, &rig.view);

    assert!(rig.view.read_with(cx, |view, _| view.find.op().is_none()));
    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_none())
    );
    assert!(!navo_has_dialog(cx, &rig.view));
    assert!(rig.view.read_with(cx, |view, _| view.find.is_open()));
}

#[gpui_kit::test]
fn a_refused_plan_is_named_in_the_results_window(cx: &mut TestAppContext) {
    let rig = rig(cx);
    add_tab(
        cx,
        &rig.view,
        rig.home.clone(),
        vec![hit(&rig.fs, "a.txt", &[1])],
    );
    let find = open_find(cx, rig.window, &rig.view);
    set_cursor(cx, &rig.view, Row::File(0));
    rig.fs.add_file("home/a.txt", 99);

    press(cx, find, &rig.view, "f5");

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let notice = window.find("find-state-op-notice");
        let label = notice.label().expect("refusal label");
        assert!(
            label.contains("a.txt"),
            "the refusal names the file: {label:?}"
        );
    })
    .expect("find window");
    set_cursor(cx, &rig.view, Row::File(0));
    press(cx, find, &rig.view, "down");
    assert_ne!(cursor(cx, &rig.view), Some(Row::File(0)), "keys work again");
}

#[gpui_kit::test]
fn a_confirmed_move_clears_the_marks(cx: &mut TestAppContext) {
    let rig = rig(cx);
    add_tab(
        cx,
        &rig.view,
        rig.home.clone(),
        vec![hit(&rig.fs, "a.txt", &[1])],
    );
    let find = open_find(cx, rig.window, &rig.view);
    set_cursor(cx, &rig.view, Row::File(0));
    press(cx, find, &rig.view, "space");
    assert_eq!(marks(cx, &rig.view), vec![0]);

    press(cx, find, &rig.view, "f6");
    press(cx, find, &rig.view, "enter");
    settle(cx, &rig.view);

    assert!(exists(&rig.fs, "dest/a.txt"));
    assert!(marks(cx, &rig.view).is_empty());
}

/// A real folder holding `docs/bundle.zip` (member `sub/inside.txt`) and `plain.txt`, beside an
/// empty target folder, searched by the real walker.
struct Disk {
    _tree: tempfile::TempDir,
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
}

const ZIP_HEAD: &[u8] = b"PK\x03\x04\x14\x00\x00\x00\x08\x00";

fn zip_listing() -> ArchiveListing {
    let entry = |name: &str| ArchiveEntry {
        name: name.to_owned(),
        size: 6,
        packed: Some(6),
        modified: None,
        kind: ArchiveKind::File,
        is_encrypted: false,
        header_offset: None,
    };
    ArchiveListing {
        format: ArchiveFormat::Zip,
        entries: vec![entry("first.txt"), entry("sub/inside.txt")],
        truncated: false,
    }
}

fn write_zip(path: &std::path::Path) {
    use std::io::Write as _;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for name in ["first.txt", "sub/inside.txt"] {
        writer.start_file(name, options).expect("entry");
        let body: &[u8] = if name == "first.txt" {
            b"other"
        } else {
            b"needle"
        };
        writer.write_all(body).expect("bytes");
    }
    let bytes = writer.finish().expect("zip").into_inner();
    std::fs::write(path, bytes).expect("zip file");
}

fn local(path: &std::path::Path) -> Location {
    let text = path.to_str().expect("utf-8 temp path");
    Location::local(ProviderPath::from_text(text)).expect("location")
}

fn disk(cx: &mut TestAppContext) -> Disk {
    let tree = tempfile::tempdir().expect("temp dir");
    let source = tree.path().join("source");
    let dest = tree.path().join("dest");
    std::fs::create_dir_all(source.join("docs")).expect("docs");
    std::fs::create_dir_all(&dest).expect("dest");
    write_zip(&source.join("docs/bundle.zip"));
    std::fs::write(source.join("plain.txt"), b"needle").expect("plain");

    let mut state = AppState::new(local(&source));
    let _ = apply(
        &mut state,
        &Command::LayoutSplit {
            direction: Direction::Right,
        },
    );
    let _ = apply(
        &mut state,
        &Command::PaneNavigate {
            location: local(&dest),
        },
    );
    let new_pane = state.focused_pane();
    for direction in Direction::ALL {
        if state.focused_pane() != new_pane {
            break;
        }
        let _ = apply(&mut state, &Command::LayoutFocus { direction });
    }
    let files = FileHooks {
        head: Arc::new(|_| {
            Ok(Head {
                bytes: ZIP_HEAD.to_vec(),
                len: 200,
            })
        }),
        archive: Arc::new(|_, _| Ok(zip_listing())),
        ..FileHooks::none()
    };
    let options = StartOptions {
        provider: Arc::new(LocalFs::new()),
        files,
        ..options_for(fake(), state)
    };
    let (window, view) = start(cx, options);

    let base = local(&source);
    let mut found = Vec::new();
    walk_files(
        &base,
        &FindQuery::parse("needle arc:on"),
        &CancelToken::new(),
        |batch| {
            found.extend(batch.files);
            ControlFlow::Continue(())
        },
    )
    .expect("walk");
    found.sort_by_key(|file| file.relative.to_text());
    assert_eq!(found.len(), 2, "one archive member and one disk file");
    add_tab(cx, &view, base, found);
    Disk {
        _tree: tree,
        window,
        view,
    }
}

/// The hit-store ids of the archive member and the disk file.
fn disk_ids(cx: &TestAppContext, view: &Entity<NavoWindow>) -> (u32, u32) {
    view.read_with(cx, |view, cx| {
        let book = view.find.book().read(cx);
        let store = &book.active().expect("tab").store;
        let id_of = |name: &str| {
            (0..2)
                .find(|&id| store.file(id).is_some_and(|file| file.name == name))
                .expect("a stored hit")
        };
        (id_of("inside.txt"), id_of("plain.txt"))
    })
}

#[gpui_kit::test]
fn f3_on_an_archive_hit_opens_the_archive_at_its_member(cx: &mut TestAppContext) {
    let disk = disk(cx);
    let (member, _) = disk_ids(cx, &disk.view);
    let find = open_find(cx, disk.window, &disk.view);
    set_cursor(cx, &disk.view, Row::File(member));

    press(cx, find, &disk.view, "f3");
    for _ in 0..50 {
        settle(cx, &disk.view);
    }
    cx.update_window(disk.window, |_, window, cx| window.render_frame(cx))
        .expect("navo window");

    let (path, entry) = disk.view.read_with(cx, |view, cx| {
        (
            view.viewer_location().map(|at| at.as_str().to_owned()),
            view.viewer_archive_entry(cx),
        )
    });
    assert!(
        path.as_deref()
            .is_some_and(|path| path.ends_with("bundle.zip")),
        "the archive itself is viewed: {path:?}"
    );
    assert_eq!(entry.as_deref(), Some("sub/inside.txt"));
}

#[gpui_kit::test]
fn f5_on_a_mixed_selection_copies_the_disk_file_and_skips_the_member(cx: &mut TestAppContext) {
    let disk = disk(cx);
    let (member, plain) = disk_ids(cx, &disk.view);
    let find = open_find(cx, disk.window, &disk.view);
    disk.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            let tab = book.active_mut().expect("tab");
            tab.marks.insert(member);
            tab.marks.insert(plain);
            cx.notify();
        });
    });

    press(cx, find, &disk.view, "f5");
    settle(cx, &disk.view);

    let sources: Vec<String> = disk.view.read_with(cx, |view, _| {
        view.browser
            .pending()
            .map(|pending| {
                pending
                    .sources
                    .iter()
                    .map(|at| at.as_str().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    });
    assert_eq!(
        sources.len(),
        1,
        "only the disk file is planned: {sources:?}"
    );
    assert!(sources[0].ends_with("plain.txt"));
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("find-state-op-notice").visible());
    })
    .expect("find window");
}
