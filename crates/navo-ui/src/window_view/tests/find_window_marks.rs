use std::sync::Arc;
use std::time::Instant;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, px, size};
use navo_core::find::{FileHits, LineHit};
use navo_core::{Location, ProviderPath};
use navo_fs::find::{FindProgress, FoundBatch, FoundFile};
use navo_fs::{FakeFs, Provider};

use super::super::{FileHooks, FileStamp, FileText, Head, NavoWindow, StartOptions};
use super::{fake, home_beside_dest, open_options, options_for, settle};
use crate::find_results::rows::Row;

const SAMPLE_TEXT: &str = "line 1\nline 2\nline 3\nline 4 needle\nline 5\nline 6\n";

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
    let bytes = SAMPLE_TEXT.as_bytes().to_vec();
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let options = StartOptions {
        files: FileHooks {
            read: Arc::new(move |_| {
                Ok(FileText {
                    stamp: Some(FileStamp {
                        len,
                        modified_ms: 1,
                    }),
                    ..FileText::plain(SAMPLE_TEXT)
                })
            }),
            head: Arc::new(move |_| {
                Ok(Head {
                    bytes: bytes.clone(),
                    len,
                })
            }),
            paged: Arc::new(|_| Err("No paged view here.".to_owned())),
            ..FileHooks::none()
        },
        ..options_for(Arc::clone(&fs), state)
    };
    let (window, view) = open_options(cx, options);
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

fn found_with_lines(fs: &FakeFs, relative: &str, lines: &[(u64, &str)]) -> FoundFile {
    let entry = fs
        .metadata(&fs.location(&format!("home/{relative}")))
        .expect("fake fs entry");
    let hits: Vec<LineHit> = lines
        .iter()
        .map(|&(line, text)| LineHit {
            line,
            column: 1,
            text: text.to_owned(),
        })
        .collect();
    let total = u32::try_from(hits.len()).unwrap_or(u32::MAX);
    FoundFile {
        relative: ProviderPath::from_text(relative),
        entry,
        hits: FileHits {
            hits,
            total,
            skipped: None,
        },
        origin: Default::default(),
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

    fn wait_for_viewer_editor(&self, cx: &mut TestAppContext) {
        for _ in 0..50 {
            cx.run_until_parked();
            settle(cx, &self.view);
            if self
                .view
                .read_with(cx, |view, cx| view.viewer_cursor_line(cx).is_some())
            {
                break;
            }
        }
        cx.update_window(self.window, |_, window, cx| window.render_frame(cx))
            .expect("navo window");
    }

    fn is_window_active(&self, cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
        cx.update_window(handle, |_, window, _| window.is_window_active())
            .expect("window")
    }

    fn marks(&self, cx: &TestAppContext) -> Vec<u32> {
        self.view.read_with(cx, |view, cx| {
            view.find
                .book()
                .read(cx)
                .active()
                .map(|tab| tab.marks.iter().copied().collect())
                .unwrap_or_default()
        })
    }

    fn cursor(&self, cx: &TestAppContext) -> Option<Row> {
        self.view.read_with(cx, |view, cx| {
            view.find
                .book()
                .read(cx)
                .active()
                .and_then(|tab| tab.cursor)
        })
    }
}

#[gpui_kit::test]
fn space_marks_file_and_line_rows_advances_cursor_and_feeds_f5(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let _ = rig.add_tab(
        cx,
        "needle",
        vec![
            found_with_lines(
                &rig.fs,
                "docs/report.txt",
                &[(2, "needle one"), (5, "needle two")],
            ),
            found_with_lines(&rig.fs, "a.txt", &[(1, "needle three")]),
        ],
    );
    let find = rig.open_find(cx);

    // Row 0 is Folder("docs"): Space is a safe no-op.
    assert_eq!(rig.cursor(cx), Some(Row::Folder(0)));
    rig.press_in(cx, find, "space");
    assert!(rig.marks(cx).is_empty());
    assert_eq!(rig.cursor(cx), Some(Row::Folder(0)));

    // Row 1 is File(0): Space marks file 0 and advances cursor to Row 2 (Line 0).
    rig.press_in(cx, find, "down");
    assert_eq!(rig.cursor(cx), Some(Row::File(0)));
    rig.press_in(cx, find, "space");
    assert_eq!(rig.marks(cx), vec![0]);
    assert_eq!(rig.cursor(cx), Some(Row::Line { file: 0, nth: 0 }));

    // Visual mark indicator renders on the marked file row.
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(("find-file-mark", 0usize)).visible());
    })
    .expect("find window");

    // Row 2 is Line { file: 0, nth: 0 }: Space toggles file 0 OFF and advances to Line 1.
    rig.press_in(cx, find, "space");
    assert!(rig.marks(cx).is_empty());
    assert_eq!(rig.cursor(cx), Some(Row::Line { file: 0, nth: 1 }));

    // Row 3 is Line { file: 0, nth: 1 }: Space toggles file 0 back ON and advances to Folder(1).
    rig.press_in(cx, find, "space");
    assert_eq!(rig.marks(cx), vec![0]);
    assert_eq!(rig.cursor(cx), Some(Row::Folder(1)));

    // Row 5 is File(1): Space marks file 1 too.
    rig.press_in(cx, find, "down");
    assert_eq!(rig.cursor(cx), Some(Row::File(1)));
    rig.press_in(cx, find, "space");
    assert_eq!(rig.marks(cx), vec![0, 1]);
    assert_eq!(rig.cursor(cx), Some(Row::Line { file: 1, nth: 0 }));

    // Pressing F5 feeds BOTH marked files into the pending copy operation.
    rig.press_in(cx, find, "f5");
    let sources: Vec<String> = rig.view.read_with(cx, |view, _| {
        view.browser
            .pending()
            .expect("pending copy of marked files")
            .sources
            .iter()
            .map(|loc| loc.as_str().to_owned())
            .collect()
    });
    assert_eq!(sources.len(), 2);
    assert!(sources[0].ends_with("home/docs/report.txt"));
    assert!(sources[1].ends_with("home/a.txt"));
}

#[gpui_kit::test]
fn f3_on_line_row_activates_navo_and_opens_viewer_at_line_and_esc_returns_to_navo(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx);
    let _ = rig.add_tab(
        cx,
        "needle",
        vec![found_with_lines(
            &rig.fs,
            "docs/report.txt",
            &[(4, "line 4 needle")],
        )],
    );
    let find = rig.open_find(cx);

    // Row 0 is Folder("docs"): F3 is a safe no-op.
    rig.press_in(cx, find, "f3");
    assert!(
        rig.view.read_with(cx, |view, _| view.viewer.is_none()),
        "F3 on a folder row must not open the viewer"
    );
    assert!(rig.is_window_active(cx, find));

    // Move to Row 2: Line { file: 0, nth: 0 } (1-based line 4).
    rig.press_in(cx, find, "down");
    rig.press_in(cx, find, "down");
    assert_eq!(rig.cursor(cx), Some(Row::Line { file: 0, nth: 0 }));

    rig.press_in(cx, find, "f3");
    rig.wait_for_viewer_editor(cx);

    assert!(rig.is_window_active(cx, rig.window));
    let location = rig
        .view
        .read_with(cx, |view, _| view.viewer_location().cloned());
    assert!(
        location
            .as_ref()
            .is_some_and(|loc| loc.as_str().ends_with("home/docs/report.txt")),
        "unexpected viewer location: {location:?}"
    );
    assert_eq!(
        rig.view
            .read_with(cx, |view, cx| view.viewer_cursor_line(cx)),
        Some(3),
        "1-based line 4 should land on 0-based editor line 3"
    );

    // Esc in the viewer closes it and returns focus to Navo (today's rule).
    rig.press_in(cx, rig.window, "escape");
    assert!(rig.view.read_with(cx, |view, _| view.viewer.is_none()));
    assert!(rig.is_window_active(cx, rig.window));
}

#[gpui_kit::test]
fn f3_on_hex_tab_opens_viewer_without_line_jump(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let _ = rig.add_tab(
        cx,
        "hex:6e656564",
        vec![found_with_lines(
            &rig.fs,
            "docs/report.txt",
            &[(4, "line 4 needle")],
        )],
    );
    let find = rig.open_find(cx);

    // Row 2 is Line { file: 0, nth: 0 } (line 4), but query is a hex: search.
    rig.press_in(cx, find, "down");
    rig.press_in(cx, find, "down");
    assert_eq!(rig.cursor(cx), Some(Row::Line { file: 0, nth: 0 }));

    rig.press_in(cx, find, "f3");
    rig.wait_for_viewer_editor(cx);

    assert!(rig.is_window_active(cx, rig.window));
    let location = rig
        .view
        .read_with(cx, |view, _| view.viewer_location().cloned());
    assert!(
        location
            .as_ref()
            .is_some_and(|loc| loc.as_str().ends_with("home/docs/report.txt")),
        "unexpected viewer location: {location:?}"
    );
    assert_eq!(
        rig.view
            .read_with(cx, |view, cx| view.viewer_cursor_line(cx)),
        Some(0),
        "hex: tab must open the viewer without jumping to a line number"
    );
}

#[gpui_kit::test]
fn space_and_f3_on_empty_list_are_safe_noops(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let _ = rig.add_tab(cx, "missing", Vec::new());
    let find = rig.open_find(cx);

    rig.press_in(cx, find, "space");
    rig.press_in(cx, find, "f3");

    assert!(rig.marks(cx).is_empty());
    assert!(rig.view.read_with(cx, |view, _| view.viewer.is_none()));
    assert!(rig.is_window_active(cx, find));
}
