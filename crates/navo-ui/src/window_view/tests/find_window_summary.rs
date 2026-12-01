use std::sync::mpsc;
use std::time::Instant;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Role, TestAppContext, px, size};
use navo_core::find::{FileHits, LineHit};
use navo_core::{EntryKind, Location, ProviderPath};
use navo_fs::find::{FindProgress, FoundBatch, FoundFile};
use navo_fs::{Attributes, FsEntry};

use super::super::NavoWindow;
use super::{fake, open_options, options_for, settle, two_panes};
use crate::find_results::rows::{LinesShown, Row};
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

fn sample_batch(files: &[(&str, u32)], scanned: u64) -> FoundBatch {
    let found_files: Vec<FoundFile> = files
        .iter()
        .map(|(relative, hit_count)| {
            let name = relative.rsplit('/').next().unwrap_or(relative);
            let hits = (1..=*hit_count)
                .map(|line| LineHit {
                    line: u64::from(line),
                    column: 1,
                    text: format!("match on line {line}"),
                })
                .collect();
            FoundFile {
                relative: ProviderPath::from_text(relative),
                entry: FsEntry {
                    name: ProviderPath::from_text(name),
                    kind: EntryKind::File,
                    size: 64,
                    modified_ms: Some(1_000),
                    attributes: Attributes::default(),
                },
                hits: FileHits {
                    hits,
                    total: *hit_count,
                    skipped: None,
                },
                origin: Default::default(),
            }
        })
        .collect();
    let total_hits: u64 = files.iter().map(|(_, count)| u64::from(*count)).sum();
    FoundBatch {
        files: found_files,
        progress: FindProgress {
            scanned,
            hits: total_hits,
            matched: files.len() as u64,
            skipped: 0,
            current: None,
        },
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

    fn push_hits(&self, cx: &mut TestAppContext, id: u64, files: &[(&str, u32)], scanned: u64) {
        let batch = sample_batch(files, scanned);
        self.view.update(cx, |view, cx| {
            view.find.book().update(cx, |book, cx| {
                let tab = book.tab_mut(id).expect("tab");
                tab.store.push(0, &batch).expect("synthetic batch fits");
                tab.progress = batch.progress.clone();
                tab.rebuild_rows(Instant::now());
                cx.notify();
            });
        });
    }

    fn set_running(&self, cx: &mut TestAppContext, id: u64) -> mpsc::SyncSender<RunEvent> {
        let (send, receive) = mpsc::sync_channel(4);
        self.view.update(cx, |view, cx| {
            view.find.book().update(cx, |book, cx| {
                book.tab_mut(id).expect("tab").run = Some(FindRun::from_receiver(receive));
                cx.notify();
            });
        });
        send
    }

    fn stop_tab(&self, cx: &mut TestAppContext, id: u64) {
        self.view.update(cx, |view, cx| {
            view.find.book().update(cx, |book, cx| {
                book.tab_mut(id).expect("tab").stop();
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
fn summary_row_renders_counts_and_files_searched_while_running(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle");
    rig.push_hits(cx, id, &[("src/a.rs", 3), ("src/b.rs", 2)], 42);
    let _keep_alive = rig.set_running(cx, id);
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let row = window.find("find-summary-row");
        assert_eq!(row.bounds().size.height, px(28.));

        let summary = window.find("find-summary-text");
        assert!(summary.visible());
        assert_eq!(summary.role(), Some(Role::Status));
        assert_eq!(
            summary.label(),
            Some("5 hits in 2 files · 42 files searched")
        );
    })
    .expect("find window");

    // Singular counts and idle state without scanned count.
    let single = rig.add_tab(cx, "once");
    rig.push_hits(cx, single, &[("src/one.rs", 1)], 1);
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("find-summary-text").label(),
            Some("1 hit in 1 file · 1 file searched")
        );
    })
    .expect("find window");

    let idle = rig.add_tab(cx, "cached");
    rig.push_hits(cx, idle, &[("src/a.rs", 4), ("src/b.rs", 2)], 0);
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("find-summary-text").label(),
            Some("6 hits in 2 files")
        );
    })
    .expect("find window");
}

#[gpui_kit::test]
fn progress_track_shows_2px_bar_while_running_and_clears_when_finished(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle");
    let _keep_alive = rig.set_running(cx, id);
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let query = window.find("find-query-row").bounds();
        let track = window.find("find-progress-track");
        assert_eq!(track.bounds().size.height, px(2.));
        assert_eq!(track.bounds().origin.y, query.bottom());
        assert_eq!(track.role(), Some(Role::ProgressIndicator));

        let bar = window.find("find-progress-bar");
        assert!(bar.visible());
        assert_eq!(bar.bounds().size.height, px(2.));
    })
    .expect("find window");

    // Respects reduced motion cleanly without hiding the active indicator.
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("find-progress-bar").visible());
    })
    .expect("find window");

    // Stopping clears the active progress indicator while preserving the 2 px track slot.
    rig.stop_tab(cx, id);
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let track = window.find("find-progress-track");
        assert_eq!(track.bounds().size.height, px(2.));
        assert_eq!(track.role(), None);
        assert!(window.try_find("find-progress-bar").is_none());
    })
    .expect("find window");
}

#[gpui_kit::test]
fn folders_flat_and_lines_toggles_update_tab_mode_via_click_and_keys(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle");
    rig.push_hits(cx, id, &[("src/a.rs", 2), ("tests/b.rs", 1)], 10);
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("find-summary-folders").selected(), Some(true));
        assert_eq!(window.find("find-summary-flat").selected(), Some(false));
        assert_eq!(window.find("find-summary-lines").checked(), Some(true));
        window.click("find-summary-flat", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    rig.view.read_with(cx, |view, cx| {
        let book = view.find.book().read(cx);
        let tab = book.tab(id).expect("tab");
        assert!(!tab.mode.grouped);
        assert!(!tab.rows.iter().any(|row| matches!(row, Row::Folder(_))));
    });

    // Clicking Flat again stays Flat; Alt+G switches back to Folders.
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("find-summary-flat").selected(), Some(true));
        window.click("find-summary-flat", cx);
    })
    .expect("find window");
    cx.run_until_parked();
    rig.view.read_with(cx, |view, cx| {
        assert!(!view.find.book().read(cx).tab(id).expect("tab").mode.grouped);
    });

    rig.press_in(cx, find, "alt-g");
    rig.view.read_with(cx, |view, cx| {
        let book = view.find.book().read(cx);
        let tab = book.tab(id).expect("tab");
        assert!(tab.mode.grouped);
        assert!(tab.rows.iter().any(|row| matches!(row, Row::Folder(_))));
    });

    // Clicking Lines hides hit lines; Alt+H turns them back on.
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        window.click("find-summary-lines", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    rig.view.read_with(cx, |view, cx| {
        let book = view.find.book().read(cx);
        let tab = book.tab(id).expect("tab");
        assert_eq!(tab.mode.lines, LinesShown::Off);
        assert!(!tab.rows.iter().any(|row| matches!(row, Row::Line { .. })));
    });
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("find-summary-lines").checked(), Some(false));
    })
    .expect("find window");

    rig.press_in(cx, find, "alt-h");
    rig.view.read_with(cx, |view, cx| {
        let book = view.find.book().read(cx);
        let tab = book.tab(id).expect("tab");
        assert_eq!(tab.mode.lines, LinesShown::On);
        assert!(tab.rows.iter().any(|row| matches!(row, Row::Line { .. })));
    });
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("find-summary-lines").checked(), Some(true));
    })
    .expect("find window");
}

#[gpui_kit::test]
fn keep_button_and_ctrl_s_invoke_keep_action_cleanly(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let _ = rig.add_tab(cx, "needle");
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let keep = window.find("find-summary-keep");
        assert_eq!(keep.role(), Some(Role::Button));
        assert_eq!(keep.checked(), Some(false));
        window.click("find-summary-keep", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("find-summary-keep").checked(), Some(true));
    })
    .expect("find window");

    // Escape dismisses Keep without leaving the Find window.
    rig.press_in(cx, find, "escape");
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("find-summary-keep").checked(), Some(false));
        assert!(window.is_window_active());
    })
    .expect("find window");

    // Ctrl+S triggers the exact same Keep action.
    rig.press_in(cx, find, "ctrl-s");
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("find-summary-keep").checked(), Some(true));
    })
    .expect("find window");
}

#[gpui_kit::test]
fn summary_controls_fit_at_minimum_420px_window_width(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle");
    rig.push_hits(cx, id, &[("src/a.rs", 60), ("src/b.rs", 15)], 12_345);
    let _keep_alive = rig.set_running(cx, id);
    let find = rig.open_find(cx);
    cx.simulate_window_resize(find, size(px(420.), px(300.)));
    cx.run_until_parked();

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let row = window.find("find-summary-row").bounds();
        let text = window.find("find-summary-text").bounds();
        let folders = window.find("find-summary-folders").bounds();
        let flat = window.find("find-summary-flat").bounds();
        let lines = window.find("find-summary-lines").bounds();
        let keep = window.find("find-summary-keep").bounds();

        assert!(text.right() <= folders.left());
        assert!(folders.right() <= flat.left());
        assert!(flat.right() <= lines.left());
        assert!(lines.right() <= keep.left());
        assert!(keep.right() <= row.right());
    })
    .expect("find window");
}
