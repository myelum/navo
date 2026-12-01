use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, px, size};
use navo_core::find::{FileHits, LineHit};
use navo_core::{AppState, Command, Direction, EntryKind, Location, ProviderPath, apply};
use navo_fs::find::{FindProgress, FoundBatch, FoundFile, search_root};
use navo_fs::{Attributes, FsEntry};

use super::super::NavoWindow;
use super::{fake, home_beside_dest, open_options, options_for, settle};

struct Rig {
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
    home: Location,
}

fn rig(cx: &mut TestAppContext) -> Rig {
    let fs = fake();
    let home = fs.location("home");
    let state = home_beside_dest(&fs);
    let (window, view) = open_options(cx, options_for(fs, state));
    settle(cx, &view);
    view.update(cx, |view, _| {
        view.browser
            .set_find_walk(Arc::new(|_, _, _, _| Ok(FindProgress::default())));
    });
    Rig { window, view, home }
}

fn report_batch() -> FoundBatch {
    FoundBatch {
        files: vec![FoundFile {
            relative: ProviderPath::from_text("docs/report.txt"),
            entry: FsEntry {
                name: ProviderPath::from_text("report.txt"),
                kind: EntryKind::File,
                size: 7,
                modified_ms: Some(1_700_000_000_000),
                attributes: Attributes::default(),
            },
            hits: FileHits {
                hits: vec![LineHit {
                    line: 1,
                    column: 1,
                    text: "needle in report".into(),
                }],
                total: 1,
                skipped: None,
            },
        }],
        progress: FindProgress {
            scanned: 2,
            hits: 1,
            matched: 1,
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

    fn add_tab_with_report(&self, cx: &mut TestAppContext, text: &str) -> u64 {
        let base = self.home.clone();
        let batch = report_batch();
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
        .expect("find window");
        settle(cx, &self.view);
    }

    fn active_location(&self, cx: &TestAppContext) -> String {
        self.view.read_with(cx, |view, _| {
            view.browser
                .state()
                .active_tab()
                .location()
                .as_str()
                .to_owned()
        })
    }

    fn is_window_active(&self, cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
        cx.update_window(handle, |_, window, _| window.is_window_active())
            .expect("window")
    }
}

#[gpui_kit::test]
fn enter_reveals_cursor_file_in_active_pane_and_keeps_find_window_focused(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let _ = rig.add_tab_with_report(cx, "needle");
    let find = rig.open_find(cx);

    // Row 0 is Folder("docs"), Row 1 is File("report.txt").
    rig.press_in(cx, find, "down");
    rig.press_in(cx, find, "enter");

    assert!(
        rig.active_location(cx).ends_with("home/docs"),
        "expected home/docs, got {}",
        rig.active_location(cx)
    );
    assert!(rig.is_window_active(cx, find));
}

#[gpui_kit::test]
fn shift_enter_reveals_cursor_file_and_activates_navo(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let _ = rig.add_tab_with_report(cx, "needle");
    let find = rig.open_find(cx);

    rig.press_in(cx, find, "down");
    rig.press_in(cx, find, "shift-enter");

    assert!(
        rig.active_location(cx).ends_with("home/docs"),
        "expected home/docs, got {}",
        rig.active_location(cx)
    );
    assert!(rig.is_window_active(cx, rig.window));
}

#[gpui_kit::test]
fn ctrl_u_and_swap_chip_swap_target_pane_and_footer_shows_cursor_path(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let _ = rig.add_tab_with_report(cx, "needle");
    let find = rig.open_find(cx);
    let pane_before = rig
        .view
        .read_with(cx, |view, _| view.browser.state().focused_pane());

    rig.press_in(cx, find, "down");

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let footer = window.find("find-footer");
        assert!(footer.visible());
        assert_eq!(footer.bounds().size.height, px(30.));
        let path = window.find("find-footer-path");
        assert!(
            path.label()
                .is_some_and(|label| label.ends_with("home/docs/report.txt")),
            "unexpected cursor path: {:?}",
            path.label()
        );
        let chip = window.find("find-footer-pane-chip");
        assert!(
            chip.label()
                .is_some_and(|label| label.contains("Left") && label.contains("Right")),
            "unexpected pane chip: {:?}",
            chip.label()
        );
    })
    .expect("find window");

    // Ctrl+U swaps target pane without leaving the Find window.
    rig.press_in(cx, find, "ctrl-u");
    let pane_after = rig
        .view
        .read_with(cx, |view, _| view.browser.state().focused_pane());
    assert_ne!(pane_before, pane_after);
    assert!(rig.is_window_active(cx, find));

    // Clicking the swap control swaps back to the original pane.
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        window.click("find-footer-swap", cx);
    })
    .expect("find window");
    cx.run_until_parked();
    let pane_restored = rig
        .view
        .read_with(cx, |view, _| view.browser.state().focused_pane());
    assert_eq!(pane_before, pane_restored);
}

#[gpui_kit::test]
fn open_as_pane_tab_works_for_single_root_and_warns_for_multiple_roots(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let multi = rig.add_tab_with_report(cx, "needle in:home in:dest");
    let find = rig.open_find(cx);

    let tabs_before = rig.view.read_with(cx, |view, _| {
        let state = view.browser.state();
        state
            .pane(state.focused_pane())
            .map_or(0, |pane| pane.tabs().len())
    });

    // Multi-root tab refuses pane tab and displays notice while keeping Find window focused.
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        window.click("find-footer-pane-tab", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    let tabs_after_multi = rig.view.read_with(cx, |view, _| {
        let state = view.browser.state();
        state
            .pane(state.focused_pane())
            .map_or(0, |pane| pane.tabs().len())
    });
    assert_eq!(tabs_before, tabs_after_multi);
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let notice = window.find("find-state-pane-tab-notice");
        assert!(notice.visible());
        assert_eq!(notice.label(), Some("Pane tabs search one folder"));
    })
    .expect("find window");
    assert_eq!(
        rig.view.read_with(cx, |view, cx| view
            .find
            .book()
            .read(cx)
            .active()
            .map(|t| t.id)),
        Some(multi)
    );

    // Single-root tab opens a pane find tab in Navo and activates Navo.
    let _single = rig.add_tab_with_report(cx, "needle");
    rig.press_in(cx, find, "ctrl-shift-enter");
    rig.view.read_with(cx, |view, _| {
        let tab = view.browser.state().active_tab();
        assert_eq!(tab.location().provider().as_str(), "find");
        let results = view.browser.find_results(tab.id()).expect("find results");
        assert_eq!(results.query.text, "needle");
    });
    assert!(rig.is_window_active(cx, rig.window));
}

#[gpui_kit::test]
fn open_as_pane_tab_resolves_relative_in_root_once(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let searched = Arc::new(Mutex::new(Vec::<Location>::new()));
    let seen = Arc::clone(&searched);
    rig.view.update(cx, |view, _| {
        view.browser
            .set_find_walk(Arc::new(move |base, query, _, _| {
                let root = search_root(base, query.within.last().map(String::as_str))
                    .expect("valid search root");
                seen.lock().expect("lock").push(root);
                Ok(FindProgress::default())
            }));
    });

    let base = Location::new("/workspace/home").expect("local base");
    let expected = search_root(&base, Some("docs")).expect("resolved root");
    rig.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            let id = book.add("needle in:docs", base);
            let tab = book.tab_mut(id).expect("tab");
            tab.roots = vec![expected.clone()];
            cx.notify();
        });
    });

    let find = rig.open_find(cx);
    rig.press_in(cx, find, "ctrl-shift-enter");

    let roots = searched.lock().expect("lock");
    assert_eq!(roots.len(), 1, "expected one pane find run");
    assert_eq!(
        roots[0], expected,
        "expected single resolved in: root without doubling"
    );
    rig.view.read_with(cx, |view, _| {
        let tab = view.browser.state().active_tab();
        let results = view.browser.find_results(tab.id()).expect("find results");
        assert_eq!(results.query.text, "needle");
        assert_eq!(results.query.within, vec!["docs".to_owned()]);
    });
}

#[gpui_kit::test]
fn stacked_two_pane_layout_uses_numbered_pane_labels(cx: &mut TestAppContext) {
    let fs = fake();
    let home = fs.location("home");
    let mut state = AppState::new(home.clone());
    let _ = apply(
        &mut state,
        &Command::LayoutSplit {
            direction: Direction::Down,
        },
    );
    let (window, view) = open_options(cx, options_for(fs, state));
    settle(cx, &view);
    let rig = Rig { window, view, home };
    let _ = rig.add_tab_with_report(cx, "needle");
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let chip = window.find("find-footer-pane-chip");
        let label = chip.label().expect("pane chip label");
        assert!(
            label.contains("Pane 1") && label.contains("Pane 2"),
            "expected numbered labels in stacked layout, got {label:?}"
        );
        assert!(
            !label.contains("Left") && !label.contains("Right"),
            "stacked layout must not label panes Left/Right: {label:?}"
        );
    })
    .expect("find window");
}

#[gpui_kit::test]
fn footer_pane_chip_updates_when_navo_changes_active_pane(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let _ = rig.add_tab_with_report(cx, "needle");
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let chip = window.find("find-footer-pane-chip");
        let label = chip.label().expect("initial chip label");
        assert!(
            label.starts_with("Reveal in Left"),
            "expected Left initially, got {label:?}"
        );
    })
    .expect("find window");

    // Change the active pane directly inside Navo while the Find window stays open.
    rig.view.update(cx, |navo, cx| {
        let _ = navo.browser.focus_target_pane();
        cx.notify();
    });
    cx.run_until_parked();

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let chip = window.find("find-footer-pane-chip");
        let label = chip.label().expect("updated chip label");
        assert!(
            label.starts_with("Reveal in Right") && label.contains("Left"),
            "expected footer pane chip to refresh after Navo pane change, got {label:?}"
        );
    })
    .expect("find window");
}
