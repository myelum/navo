use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Role, TestAppContext, px, size};
use navo_core::find::{FileHits, FindQuery, LineHit};
use navo_core::{EntryKind, Location, ProviderPath};
use navo_fs::find::{FindProgress, FoundBatch, FoundFile};
use navo_fs::{Attributes, FsEntry};

use super::super::NavoWindow;
use super::{fake, open_options, options_for, settle, two_panes};
use crate::command_center::ContentSource;
use crate::find_results::book::{Notice, UnreachableRoot};
use crate::find_results::rows::LinesShown;

struct Rig {
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
    walk_rx: mpsc::Receiver<(Location, FindQuery)>,
}

fn rig(cx: &mut TestAppContext) -> Rig {
    let fs = fake();
    let state = two_panes(&fs);
    let (window, view) = open_options(cx, options_for(fs, state));
    settle(cx, &view);
    let (tx, walk_rx) = mpsc::sync_channel(16);
    view.update(cx, |view, _| {
        view.command_center.content_source =
            ContentSource::with_walk(Arc::new(move |root, query, _, _| {
                let _ = tx.send((root.clone(), query.clone()));
                Ok(FindProgress::default())
            }));
    });
    Rig {
        window,
        view,
        walk_rx,
    }
}

fn sample_hit_batch(skipped: u64) -> FoundBatch {
    FoundBatch {
        files: vec![FoundFile {
            relative: ProviderPath::from_text("src/lib.rs"),
            entry: FsEntry {
                name: ProviderPath::from_text("lib.rs"),
                kind: EntryKind::File,
                size: 128,
                modified_ms: Some(1_700_000_000_000),
                attributes: Attributes::default(),
            },
            hits: FileHits {
                hits: vec![LineHit {
                    line: 10,
                    column: 1,
                    text: "let needle = 1;".into(),
                }],
                total: 1,
                skipped: None,
            },
            origin: Default::default(),
        }],
        progress: FindProgress {
            scanned: 10,
            hits: 1,
            matched: 1,
            skipped,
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

    fn push_sample(&self, cx: &mut TestAppContext, id: u64, skipped: u64) {
        let batch = sample_hit_batch(skipped);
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
}

#[gpui_kit::test]
fn empty_state_shows_no_hits_and_one_key_fix_actions(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let _ = rig.add_tab(cx, "needle ext:rs");
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let empty = window.find("find-state-empty");
        assert!(empty.visible());
        assert_eq!(empty.role(), Some(Role::Status));
        assert_eq!(empty.label(), Some("No hits"));
        assert!(window.find("find-state-empty-fix").visible());
        window.click("find-state-empty-fix", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    let (_, walked) = rig
        .walk_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("removing active filter restarts search");
    assert_eq!(walked.text, "needle");
    assert!(walked.ext.is_empty());

    // When no filter is active and hit lines are off, the one-key fix restores Alt+H lines.
    let plain = rig.add_tab(cx, "needle");
    rig.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            book.tab_mut(plain).expect("tab").mode.lines = LinesShown::Off;
            cx.notify();
        });
    });
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        window.click("find-state-empty-fix", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    let lines = rig.view.read_with(cx, |view, cx| {
        view.find
            .book()
            .read(cx)
            .tab(plain)
            .expect("tab")
            .mode
            .lines
    });
    assert_eq!(lines, LinesShown::On);
}

#[gpui_kit::test]
fn bad_token_banner_shows_error_and_ctrl_l_edit_above_visible_results(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle size:bad");
    rig.push_sample(cx, id, 0);
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let banner = window.find("find-state-bad-token");
        assert!(banner.visible());
        assert_eq!(banner.role(), Some(Role::Alert));
        let expected_err = navo_l10n::t!("find-token-error-size");
        assert!(
            banner
                .label()
                .is_some_and(|label| label.contains(&expected_err)),
            "expected bad token error in {:?}",
            banner.label()
        );
        // Results remain visible beneath the banner.
        assert!(window.find("find-results-list").visible());
        assert!(window.find(("find-row", 0usize)).visible());

        window.click("find-state-edit-query", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("find-query-input").visible());
    })
    .expect("find window");
}

#[gpui_kit::test]
fn unreachable_folders_banner_lists_roots_and_searches_the_rest(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle in:/good in:/missing");
    rig.push_sample(cx, id, 0);
    rig.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            book.tab_mut(id)
                .expect("tab")
                .unreachable
                .push(UnreachableRoot::Unresolved {
                    within: "/missing".into(),
                    error: "Folder not found".into(),
                });
            cx.notify();
        });
    });
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let banner = window.find("find-state-unreachable");
        assert!(banner.visible());
        assert!(
            banner
                .label()
                .is_some_and(|label| label.contains("/missing")),
            "expected unreachable path in {:?}",
            banner.label()
        );
        assert!(window.find("find-results-list").visible());
        assert!(window.find(("find-row", 0usize)).visible());
        window.click("find-state-search-rest", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    let (root, _) = rig
        .walk_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("search the rest restarts walk");
    assert_eq!(root.as_str(), "/good");
    let remaining_within = rig.view.read_with(cx, |view, cx| {
        view.find
            .book()
            .read(cx)
            .tab(id)
            .expect("tab")
            .query
            .within
            .clone()
    });
    assert_eq!(remaining_within, vec!["/good".to_owned()]);
}

#[gpui_kit::test]
fn all_unreachable_roots_hide_search_the_rest_and_never_search_base(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle in:/missing1 in:/missing2");
    rig.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            let tab = book.tab_mut(id).expect("tab");
            tab.unreachable.push(UnreachableRoot::Unresolved {
                within: "/missing1".into(),
                error: "Folder not found".into(),
            });
            tab.unreachable.push(UnreachableRoot::Unresolved {
                within: "/missing2".into(),
                error: "Folder not found".into(),
            });
            cx.notify();
        });
    });
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("find-state-unreachable").visible());
        assert!(window.try_find("find-state-search-rest").is_none());
    })
    .expect("find window");

    // When no `in:` tokens exist and the base itself failed, "Search the rest" is also hidden.
    let base_failed = rig.add_tab(cx, "needle");
    rig.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            book.tab_mut(base_failed)
                .expect("tab")
                .unreachable
                .push(UnreachableRoot::WalkFailed {
                    location: Location::new("/tmp/find").expect("test location"),
                    error: "Access denied".into(),
                });
            cx.notify();
        });
    });
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("find-state-unreachable").visible());
        assert!(window.try_find("find-state-search-rest").is_none());
    })
    .expect("find window");
}

#[gpui_kit::test]
fn skipped_files_notice_shows_count_toggles_details_and_keeps_results_visible(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle");
    rig.push_sample(cx, id, 3);
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let notice = window.find("find-state-skipped");
        assert!(notice.visible());
        assert_eq!(notice.label(), Some("3 files skipped"));
        assert!(window.try_find("find-state-skipped-list").is_none());
        assert!(window.find("find-results-list").visible());
        assert!(window.find(("find-row", 0usize)).visible());
        window.click("find-state-show-skipped", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("find-state-skipped-list").visible());
        assert!(window.find("find-results-list").visible());
        assert!(window.find(("find-row", 0usize)).visible());
    })
    .expect("find window");
}

#[gpui_kit::test]
fn trimmed_and_lines_stopped_notices_show_above_visible_results(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let id = rig.add_tab(cx, "needle");
    rig.push_sample(cx, id, 0);
    rig.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            book.tab_mut(id).expect("tab").notice = Some(Notice::Trimmed);
            cx.notify();
        });
    });
    let find = rig.open_find(cx);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("find-state-trimmed").visible());
        assert!(window.find("find-results-list").visible());
        assert!(window.find(("find-row", 0usize)).visible());
    })
    .expect("find window");

    rig.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            book.tab_mut(id).expect("tab").notice = Some(Notice::LinesStopped);
            cx.notify();
        });
    });
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("find-state-trimmed").is_none());
        assert!(window.find("find-state-lines-stopped").visible());
        assert!(window.find("find-results-list").visible());
        assert!(window.find(("find-row", 0usize)).visible());
    })
    .expect("find window");
}
