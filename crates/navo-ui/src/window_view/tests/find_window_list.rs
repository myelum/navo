use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Role, ScrollDelta, TestAppContext, point, px, size,
};
use navo_core::find::{FileHits, LineHit};
use navo_core::{EntryKind, Location, ProviderPath};
use navo_fs::find::{FindProgress, FoundBatch, FoundFile};
use navo_fs::{Attributes, FsEntry};

use super::super::NavoWindow;
use super::{fake, open_options, options_for, settle, two_panes};
use crate::find_results::rows::Row;
use crate::find_results::run::{FindRun, RunEvent};

struct Rig {
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
}

fn rig(cx: &mut TestAppContext) -> Rig {
    let fs = fake();
    let state = two_panes(&fs);
    let (window, view) = open_options(cx, options_for(fs, state));
    settle(cx, &view);
    Rig { window, view }
}

fn make_file(relative: &str, size: u64, modified_ms: Option<i64>, lines: &[&str]) -> FoundFile {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    let hits: Vec<LineHit> = lines
        .iter()
        .enumerate()
        .map(|(idx, text)| LineHit {
            line: (idx + 1) as u64,
            column: 1,
            text: (*text).to_owned(),
        })
        .collect();
    FoundFile {
        relative: ProviderPath::from_text(relative),
        entry: FsEntry {
            name: ProviderPath::from_text(name),
            kind: EntryKind::File,
            size,
            modified_ms,
            attributes: Attributes::default(),
        },
        hits: FileHits {
            total: u32::try_from(hits.len()).unwrap_or(u32::MAX),
            hits,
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

    fn add_tab(&self, cx: &mut TestAppContext, text: &str) -> u64 {
        self.view.update(cx, |view, cx| {
            view.find.book().update(cx, |book, cx| {
                let id = book.add(text, Location::new("/tmp/find").expect("test location"));
                cx.notify();
                id
            })
        })
    }

    fn push_files(&self, cx: &mut TestAppContext, id: u64, files: Vec<FoundFile>) {
        let total_hits: u64 = files.iter().map(|file| u64::from(file.hits.total)).sum();
        let matched = files.len() as u64;
        let batch = FoundBatch {
            files,
            progress: FindProgress {
                scanned: matched,
                hits: total_hits,
                matched,
                skipped: 0,
                current: None,
            },
        };
        self.view.update(cx, |view, cx| {
            view.find.book().update(cx, |book, cx| {
                let tab = book.tab_mut(id).expect("tab");
                tab.store.push(0, &batch).expect("batch fits");
                tab.progress = batch.progress.clone();
                tab.rebuild_rows(Instant::now());
                cx.notify();
            });
        });
    }

    fn press_in(&self, cx: &mut TestAppContext, handle: AnyWindowHandle, key: &str) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        })
        .expect("find window");
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn list_renders_folder_file_line_and_more_rows_with_clipped_matches(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle");
    let far_line = format!(
        "{}needle after long prefix",
        "prefix_segment_with_café_text_".repeat(3)
    );
    rig.push_files(
        cx,
        id,
        vec![
            make_file(
                "src/main.rs",
                2_048,
                Some(1_700_000_000_000),
                &[
                    &far_line,
                    "second needle line",
                    "third needle line",
                    "fourth needle line",
                    "fifth needle line",
                ],
            ),
            make_file(
                "tests/smoke.rs",
                512,
                Some(1_700_000_000_000),
                &["one needle here"],
            ),
        ],
    );
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let list = window.find("find-results-list");
        assert!(list.visible());
        assert_eq!(list.role(), Some(Role::List));

        for idx in 0..9usize {
            let row = window.find(("find-row", idx));
            assert!(row.visible());
            assert_eq!(row.bounds().size.height, px(24.));
        }

        let big_bar = window.find(("find-folder-bar", 0usize)).bounds().size.width;
        let small_bar = window.find(("find-folder-bar", 1usize)).bounds().size.width;
        assert!(big_bar > small_bar);

        let line_row = window.find(("find-row", 2usize));
        let clipped_label = line_row.label().unwrap_or("");
        assert!(
            clipped_label.contains('…') && clipped_label.contains("needle"),
            "expected clipped ellipsis + match, got: {clipped_label}"
        );

        let more = window.find(("find-more-row", 0usize));
        assert!(more.visible());
        assert_eq!(more.label(), Some("+2 more"));
    })
    .expect("find window");

    // Clicking More expands hidden lines for file 0.
    cx.update_window(find, |_, window, cx| {
        window.click(("find-more-row", 0usize), cx);
    })
    .expect("find window");
    cx.run_until_parked();

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("find-more-row", 0usize)).is_none());
        let row_count = rig.view.read_with(cx, |view, cx| {
            view.find.book().read(cx).tab(id).unwrap().rows.len()
        });
        assert_eq!(row_count, 10);
    })
    .expect("find window");
}

#[gpui_kit::test]
fn file_row_columns_show_on_wide_window_and_hide_size_modified_under_560px(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle");
    rig.push_files(
        cx,
        id,
        vec![make_file(
            "src/main.rs",
            2_048,
            Some(1_700_000_000_000),
            &["needle line"],
        )],
    );
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("find-file-hits", 0usize)).bounds().size.width,
            px(52.)
        );
        assert_eq!(
            window.find(("find-file-size", 0usize)).bounds().size.width,
            px(72.)
        );
        assert_eq!(
            window
                .find(("find-file-modified", 0usize))
                .bounds()
                .size
                .width,
            px(112.)
        );
    })
    .expect("find window");

    cx.simulate_window_resize(find, size(px(500.), px(420.)));
    cx.run_until_parked();
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(("find-file-hits", 0usize)).visible());
        assert!(window.try_find(("find-file-size", 0usize)).is_none());
        assert!(window.try_find(("find-file-modified", 0usize)).is_none());
    })
    .expect("find window");
}

#[gpui_kit::test]
fn sticky_folder_band_shows_and_hides_as_wheel_scrolls_whole_rows(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle");
    let mut files = Vec::new();
    for idx in 0..6 {
        files.push(make_file(
            &format!("alpha/file_{idx}.rs"),
            100,
            None,
            &["needle one", "needle two"],
        ));
    }
    for idx in 0..4 {
        files.push(make_file(
            &format!("beta/file_{idx}.rs"),
            100,
            None,
            &["needle one"],
        ));
    }
    rig.push_files(cx, id, files);
    let find = rig.open_find(cx);
    cx.simulate_window_resize(find, size(px(520.), px(300.)));
    cx.run_until_parked();

    // At top = 0 (Folder(0)), sticky band is hidden.
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("find-sticky-band").is_none());
    })
    .expect("find window");

    // Wheel down 1 notch moves by 3 whole rows and reveals sticky band for "alpha".
    cx.update_window(find, |_, window, cx| {
        window.scroll("find-results-list", ScrollDelta::Lines(point(0., -1.)), cx);
    })
    .expect("find window");
    cx.run_until_parked();

    let top_after_down = rig.view.read_with(cx, |view, cx| {
        view.find.book().read(cx).tab(id).expect("tab").scroll.top
    });
    assert_eq!(top_after_down, 3);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let band = window.find("find-sticky-band");
        assert!(band.visible());
        assert_eq!(band.bounds().size.height, px(24.));
        assert_eq!(band.label(), Some("alpha"));
    })
    .expect("find window");

    // Wheel up 1 notch returns to top = 0 and hides sticky band again.
    cx.update_window(find, |_, window, cx| {
        window.scroll("find-results-list", ScrollDelta::Lines(point(0., 1.)), cx);
    })
    .expect("find window");
    cx.run_until_parked();

    let top_after_up = rig.view.read_with(cx, |view, cx| {
        view.find.book().read(cx).tab(id).expect("tab").scroll.top
    });
    assert_eq!(top_after_up, 0);
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("find-sticky-band").is_none());
    })
    .expect("find window");
}

#[gpui_kit::test]
fn live_poll_drains_batches_every_16ms_and_keeps_cursor_identity_stable(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle");
    let (send, receive) = mpsc::sync_channel(8);
    rig.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            book.tab_mut(id).expect("tab").run = Some(FindRun::from_receiver(receive));
            cx.notify();
        });
    });
    let find = rig.open_find(cx);

    // Send first batch and advance clock past poll (16ms) + row rebuild cadence.
    send.send(RunEvent::Batch {
        root: 0,
        batch: FoundBatch {
            files: vec![make_file("src/a.rs", 10, None, &["needle a"])],
            progress: FindProgress {
                scanned: 5,
                hits: 1,
                matched: 1,
                skipped: 0,
                current: None,
            },
        },
    })
    .expect("send batch 1");
    cx.executor().advance_clock(Duration::from_millis(20));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();

    // Move cursor to Row::File(0) via Down key.
    rig.press_in(cx, find, "down");
    let cursor_before = rig.view.read_with(cx, |view, cx| {
        view.find.book().read(cx).tab(id).expect("tab").cursor
    });
    assert_eq!(cursor_before, Some(Row::File(0)));

    // Send second batch and Done; verify poll drains and cursor stays on Row::File(0).
    send.send(RunEvent::Batch {
        root: 0,
        batch: FoundBatch {
            files: vec![make_file("src/b.rs", 20, None, &["needle b"])],
            progress: FindProgress {
                scanned: 12,
                hits: 2,
                matched: 2,
                skipped: 0,
                current: None,
            },
        },
    })
    .expect("send batch 2");
    send.send(RunEvent::Done(Ok(FindProgress {
        scanned: 12,
        hits: 2,
        matched: 2,
        skipped: 0,
        current: None,
    })))
    .expect("send done");

    cx.executor().advance_clock(Duration::from_millis(20));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();

    rig.view.read_with(cx, |view, cx| {
        let book = view.find.book().read(cx);
        let tab = book.tab(id).expect("tab");
        assert!(!tab.is_running());
        assert_eq!(tab.store.file_count(), 2);
        assert_eq!(tab.cursor, Some(Row::File(0)));
    });
}

#[gpui_kit::test]
fn pixel_wheel_accumulates_smoothly_without_jumping_three_rows_per_event(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle");
    let files: Vec<FoundFile> = (0..12)
        .map(|idx| {
            make_file(
                &format!("alpha/f{idx}.rs"),
                100,
                None,
                &["needle 1", "needle 2"],
            )
        })
        .collect();
    rig.push_files(cx, id, files);
    let find = rig.open_find(cx);
    cx.simulate_window_resize(find, size(px(520.), px(300.)));
    cx.run_until_parked();

    // Two 10 px pixel-delta events total 20 px (< 24 px row height): top must stay 0.
    for _ in 0..2 {
        cx.update_window(find, |_, window, cx| {
            window.scroll(
                "find-results-list",
                ScrollDelta::Pixels(point(px(0.), px(-10.))),
                cx,
            );
        })
        .expect("find window");
        cx.run_until_parked();
    }
    let top_after_20px = rig.view.read_with(cx, |view, cx| {
        view.find.book().read(cx).tab(id).expect("tab").scroll.top
    });
    assert_eq!(top_after_20px, 0);

    // A third 10 px event reaches 30 px (>= 24 px): advances by exactly 1 whole row.
    cx.update_window(find, |_, window, cx| {
        window.scroll(
            "find-results-list",
            ScrollDelta::Pixels(point(px(0.), px(-10.))),
            cx,
        );
    })
    .expect("find window");
    cx.run_until_parked();
    let top_after_30px = rig.view.read_with(cx, |view, cx| {
        view.find.book().read(cx).tab(id).expect("tab").scroll.top
    });
    assert_eq!(top_after_30px, 1);
}

#[gpui_kit::test]
fn expanding_file_with_unstored_hits_replaces_dead_more_button_with_status(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle");
    let mut capped = make_file(
        "src/big.rs",
        1024,
        None,
        &["needle 1", "needle 2", "needle 3", "needle 4"],
    );
    capped.hits.total = 10;
    rig.push_files(cx, id, vec![capped]);
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let more = window.find(("find-more-row", 0usize));
        assert_eq!(more.role(), Some(Role::Button));
        assert_eq!(more.label(), Some("+7 more"));
        window.click(("find-more-row", 0usize), cx);
    })
    .expect("find window");
    cx.run_until_parked();

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("find-more-row", 0usize)).is_none());
        let status = window.find(("find-not-stored-row", 0usize));
        assert_eq!(status.role(), Some(Role::Status));
        assert_eq!(status.label(), Some("+6 not stored"));
    })
    .expect("find window");
}

#[gpui_kit::test]
fn scrollbar_drag_fraction_agrees_with_max_top_not_total_len(cx: &mut TestAppContext) {
    use gpui_kit::base::ScrollbarHandle as _;

    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle");
    let files: Vec<FoundFile> = (0..10)
        .map(|idx| make_file(&format!("src/f{idx}.rs"), 10, None, &["needle 1"]))
        .collect();
    rig.push_files(cx, id, files);
    let find = rig.open_find(cx);
    cx.simulate_window_resize(find, size(px(520.), px(340.)));
    cx.run_until_parked();

    // Render once so ByteScroll measures viewport and sets content height.
    cx.update_window(find, |_, window, cx| window.render_frame(cx))
        .expect("find window");

    // Drag scrollbar handle to 50% of travel.
    let (visible, total) = rig.view.read_with(cx, |view, cx| {
        let book = view.find.book().read(cx);
        let tab = book.tab(id).expect("tab");
        (tab.scroll.visible, tab.rows.len())
    });
    let max_top = total.saturating_sub(visible);
    assert!(
        max_top >= 4,
        "need scrollable list: visible={visible}, total={total}"
    );

    let find_view = rig
        .view
        .read_with(cx, |view, _| view.find.view().cloned())
        .expect("find view");
    find_view.update(cx, |view, cx| {
        let travel = f32::from(view.list_scroll_handle().content_size().height)
            - f32::from(view.list_scroll_handle().viewport_bounds().size.height);
        view.list_scroll_handle()
            .set_offset(point(px(0.), px(-travel * 0.5)));
        cx.notify();
    });
    cx.update_window(find, |_, window, cx| window.render_frame(cx))
        .expect("find window");

    let top = rig.view.read_with(cx, |view, cx| {
        view.find.book().read(cx).tab(id).expect("tab").scroll.top
    });
    let expected = crate::find_results::scroll::Scroll::snap(0.5, max_top + 1);
    assert_eq!(top, expected);
}

#[test]
fn long_densely_matched_line_caps_window_before_collecting_spans() {
    let query = navo_core::find::FindQuery::parse("needle");
    let compiled = navo_core::find::Compiled::new(&query).expect("compiled");

    // 70 KB line with 10,000 matches: spans must only cover the ~512-char display window.
    let dense = "needle ".repeat(10_000);
    let (shown, spans) =
        crate::window_view::find_window::highlight_display_line(&dense, Some(&compiled));
    assert!(shown.chars().count() <= 513);
    assert!(shown.ends_with('…'));
    assert!(
        !spans.is_empty() && spans.len() < 100,
        "expected bounded spans inside 512-char window, got {}",
        spans.len()
    );
    for range in &spans {
        assert_eq!(&shown[range.clone()], "needle");
    }

    // 20 KB prefix before the first match followed by 50 KB of matches: clips leading and trailing.
    let far = format!("{}needle {}", "x".repeat(20_000), "needle ".repeat(7_000));
    let (shown_far, spans_far) =
        crate::window_view::find_window::highlight_display_line(&far, Some(&compiled));
    assert!(shown_far.starts_with('…'));
    assert!(shown_far.ends_with('…'));
    assert!(shown_far.chars().count() <= 513);
    assert!(!spans_far.is_empty() && spans_far.len() < 100);
    for range in &spans_far {
        assert_eq!(&shown_far[range.clone()], "needle");
    }
}

#[gpui_kit::test]
fn scrollable_list_keeps_hit_counts_clear_of_scrollbar(cx: &mut TestAppContext) {
    use gpui_kit::base::Scrollbar;

    let rig = rig(cx);
    let id = rig.add_tab(cx, "NAVO_BULK_HIT");
    let files: Vec<FoundFile> = (1..=50)
        .map(|i| {
            let mut file = make_file(
                &format!("chunk_{i:03}.txt"),
                4096,
                Some(1_700_000_000_000),
                &["NAVO_BULK_HIT line"],
            );
            file.hits.total = 600;
            file
        })
        .collect();
    rig.push_files(cx, id, files);
    let find = rig.open_find(cx);

    for width in [477.0_f32, 640.0_f32] {
        cx.simulate_window_resize(find, size(px(width), px(420.)));
        cx.run_until_parked();
        cx.update_window(find, |_, window, cx| window.render_frame(cx))
            .expect("measure viewport");
        cx.run_until_parked();
        cx.update_window(find, |_, window, cx| {
            window.render_frame(cx);
            let list = window.find("find-results-list").bounds();
            let safe_right = list.right() - Scrollbar::width();
            let folder_hits = window.find(("find-folder-hits", 0usize)).bounds();
            assert!(
                folder_hits.right() <= safe_right,
                "folder hit count collides with scrollbar at {width}px: hits={folder_hits:?} safe_right={safe_right:?} list={list:?}"
            );
            let file_hits = window.find(("find-file-hits", 0usize)).bounds();
            assert!(
                file_hits.right() <= safe_right,
                "file hit count collides with scrollbar at {width}px: hits={file_hits:?} safe_right={safe_right:?} list={list:?}"
            );
            if width >= 560.0 {
                let modified = window.find(("find-file-modified", 0usize)).bounds();
                assert!(
                    modified.right() <= safe_right,
                    "modified column collides with scrollbar at {width}px: modified={modified:?} safe_right={safe_right:?}"
                );
            }
        })
        .expect("find window");
    }
}
