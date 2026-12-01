use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, Role, TestAppContext, px, size,
};
use navo_core::find::{FileHits, LineHit};
use navo_core::{EntryKind, Location, ProviderPath};
use navo_fs::find::{FindProgress, FoundBatch, FoundFile};
use navo_fs::{Attributes, FsEntry};

use super::super::{FindHooks, NavoWindow, SearchHooks, StartOptions};
use super::{fake, open_options, options_for, settle, two_panes};
use crate::find_results::rows::Row;

#[derive(Default)]
struct HookLog {
    searches: Vec<(String, String, Option<String>)>,
    snapshots: Vec<(String, String, Option<String>, Vec<String>)>,
    fail_with: Option<String>,
}

struct Rig {
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
    log: Arc<Mutex<HookLog>>,
}

fn rig(cx: &mut TestAppContext, fail_with: Option<&str>) -> Rig {
    let log = Arc::new(Mutex::new(HookLog {
        fail_with: fail_with.map(str::to_owned),
        ..HookLog::default()
    }));
    let search_log = Arc::clone(&log);
    let snapshot_log = Arc::clone(&log);
    let fs = fake();
    let state = two_panes(&fs);
    let options = StartOptions {
        search: SearchHooks {
            find: FindHooks {
                save_search: Arc::new(move |name, query, base| {
                    let mut guard = search_log.lock().expect("log lock");
                    guard.searches.push((
                        name.to_owned(),
                        query.to_owned(),
                        base.map(str::to_owned),
                    ));
                    if let Some(err) = &guard.fail_with {
                        return Err(err.clone());
                    }
                    Ok(1)
                }),
                save_snapshot: Arc::new(move |name, query, base, paths| {
                    let mut guard = snapshot_log.lock().expect("log lock");
                    guard.snapshots.push((
                        name.to_owned(),
                        query.to_owned(),
                        base.map(str::to_owned),
                        paths.to_vec(),
                    ));
                    if let Some(err) = &guard.fail_with {
                        return Err(err.clone());
                    }
                    Ok(2)
                }),
                ..FindHooks::none()
            },
            ..SearchHooks::none()
        },
        ..options_for(fs, state)
    };
    let (window, view) = open_options(cx, options);
    settle(cx, &view);
    Rig { window, view, log }
}

fn batch_for(files: &[(&str, u32)]) -> FoundBatch {
    let items: Vec<FoundFile> = files
        .iter()
        .map(|(relative, hits)| {
            let name = relative.rsplit('/').next().unwrap_or(relative);
            let lines = (1..=*hits)
                .map(|line| LineHit {
                    line: u64::from(line),
                    column: 1,
                    text: format!("hit {line}"),
                })
                .collect();
            FoundFile {
                relative: ProviderPath::from_text(relative),
                entry: FsEntry {
                    name: ProviderPath::from_text(name),
                    kind: EntryKind::File,
                    size: 32,
                    modified_ms: Some(1_000),
                    attributes: Attributes::default(),
                },
                hits: FileHits {
                    hits: lines,
                    total: *hits,
                    skipped: None,
                },
                origin: Default::default(),
            }
        })
        .collect();
    FoundBatch {
        files: items,
        progress: FindProgress {
            scanned: files.len() as u64,
            hits: files.iter().map(|(_, n)| u64::from(*n)).sum(),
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

    fn add_tab(&self, cx: &mut TestAppContext, text: &str, roots: &[&str]) -> u64 {
        let parsed: Vec<Location> = roots
            .iter()
            .map(|path| Location::new(*path).expect("root location"))
            .collect();
        let book = self.view.read_with(cx, |view, _| view.find.book().clone());
        book.update(cx, |book, cx| {
            let id = book.add(text, Location::new("/tmp/find").expect("test location"));
            if !parsed.is_empty() {
                book.tab_mut(id).expect("tab").roots = parsed;
            }
            cx.notify();
            id
        })
    }

    fn push_root_files(&self, cx: &mut TestAppContext, id: u64, root: u32, files: &[(&str, u32)]) {
        let batch = batch_for(files);
        self.view.update(cx, |view, cx| {
            view.find.book().update(cx, |book, cx| {
                let tab = book.tab_mut(id).expect("tab");
                tab.store.push(root, &batch).expect("batch fits");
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

    fn type_in(&self, cx: &mut TestAppContext, handle: AnyWindowHandle, text: &str) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.input(text, cx);
        })
        .expect("find window");
        cx.run_until_parked();
    }
}

fn assert_background_shortcuts_blocked(
    rig: &Rig,
    cx: &mut TestAppContext,
    find: AnyWindowHandle,
    id: u64,
) {
    let active_pane_before = rig
        .view
        .read_with(cx, |view, _| view.browser.state().focused_pane());
    for key in ["f5", "f6", "f3", "ctrl-l", "ctrl-u"] {
        rig.press_in(cx, find, key);
    }
    rig.view.read_with(cx, |view, cx| {
        let tab = view.find.book().read(cx).tab(id).expect("tab");
        assert!(
            tab.marks.is_empty(),
            "Space must not mark while Keep is open"
        );
        assert!(
            view.find.op().is_none(),
            "F5/F6 must not start op while Keep is open"
        );
        assert!(
            view.viewer.is_none(),
            "F3 must not open viewer while Keep is open"
        );
        assert_eq!(
            view.browser.state().focused_pane(),
            active_pane_before,
            "Ctrl+U must not swap target pane while Keep is open"
        );
    });
}

#[gpui_kit::test]
fn keep_opens_via_ctrl_s_and_button_defaults_name_and_blocks_background_keys(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx, None);
    let id = rig.add_tab(cx, "needle ext:rs", &["/tmp/find"]);
    rig.push_root_files(cx, id, 0, &[("src/lib.rs", 1)]);
    let find = rig.open_find(cx);

    rig.press_in(cx, find, "down");
    assert!(rig.view.read_with(cx, |view, cx| matches!(
        view.find.book().read(cx).tab(id).expect("tab").cursor,
        Some(Row::File(0))
    )));

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        window.click("find-summary-keep", cx);
    })
    .expect("find window");
    cx.run_until_parked();
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("find-keep-popover").visible());
        assert!(window.find("find-keep-name").visible());
    })
    .expect("find window");

    rig.press_in(cx, find, "escape");
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("find-keep-popover").is_none());
    })
    .expect("find window");

    rig.press_in(cx, find, "ctrl-s");
    rig.type_in(cx, find, "my");
    rig.press_in(cx, find, "space");
    rig.type_in(cx, find, "rust search");
    assert_background_shortcuts_blocked(&rig, cx, find, id);

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("find-query-input").is_none());
        window.click("find-keep-save", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    let saved = rig.log.lock().expect("log lock").searches.clone();
    assert_eq!(
        saved,
        vec![(
            "my rust search".to_owned(),
            "needle ext:rs".to_owned(),
            Some("/tmp/find".to_owned()),
        )]
    );
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("find-keep-popover").is_none());
        let notice = window.find("find-state-keep-notice");
        assert!(notice.visible());
        assert_eq!(notice.role(), Some(Role::Status));
        assert!(
            notice
                .label()
                .is_some_and(|label| label.contains("my rust search")),
            "expected saved search name in {:?}",
            notice.label()
        );
    })
    .expect("find window");
}

#[gpui_kit::test]
fn saving_saved_search_with_default_name_and_enter_passes_query_and_roots(cx: &mut TestAppContext) {
    let rig = rig(cx, None);
    let _ = rig.add_tab(cx, "needle in:/tmp/r1 in:/tmp/r2", &["/tmp/r1", "/tmp/r2"]);
    let find = rig.open_find(cx);

    rig.press_in(cx, find, "ctrl-s");
    rig.press_in(cx, find, "enter");

    let saved = rig.log.lock().expect("log lock").searches.clone();
    assert_eq!(
        saved,
        vec![(
            "needle in:/tmp/r1 in:/tmp/r2".to_owned(),
            "needle in:/tmp/r1 in:/tmp/r2".to_owned(),
            Some("/tmp/find".to_owned()),
        )]
    );
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("find-keep-popover").is_none());
        assert!(window.find("find-state-keep-notice").visible());
    })
    .expect("find window");
}

#[gpui_kit::test]
fn saving_snapshot_passes_exact_file_paths_even_after_trim(cx: &mut TestAppContext) {
    let rig = rig(cx, None);
    let id = rig.add_tab(cx, "needle in:/tmp/r1 in:/tmp/r2", &["/tmp/r1", "/tmp/r2"]);
    rig.push_root_files(cx, id, 0, &[("src/lib.rs", 2)]);
    rig.push_root_files(cx, id, 1, &[("main.rs", 1)]);
    // Trimming all hit lines must never drop snapshot file paths.
    rig.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, _| {
            book.tab_mut(id)
                .expect("tab")
                .store
                .trim_lines(0)
                .expect("trim");
        });
    });
    let find = rig.open_find(cx);

    rig.press_in(cx, find, "ctrl-s");
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        window.click("find-keep-kind-snapshot", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("find-keep-kind-snapshot").selected(),
            Some(true)
        );
        window.click("find-keep-save", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    let snaps = rig.log.lock().expect("log lock").snapshots.clone();
    assert_eq!(
        snaps,
        vec![(
            "needle in:/tmp/r1 in:/tmp/r2".to_owned(),
            "needle in:/tmp/r1 in:/tmp/r2".to_owned(),
            Some("/tmp/find".to_owned()),
            vec![
                "/tmp/r1/src/lib.rs".to_owned(),
                "/tmp/r2/main.rs".to_owned()
            ],
        )]
    );
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("find-keep-popover").is_none());
        let notice = window.find("find-state-keep-notice");
        assert!(notice.visible());
        assert!(
            notice
                .label()
                .is_some_and(|label| label.contains("2 files")),
            "expected snapshot count in {:?}",
            notice.label()
        );
    })
    .expect("find window");
}

#[gpui_kit::test]
fn snapshot_over_100000_files_refuses_with_notice_and_skips_hook(cx: &mut TestAppContext) {
    let rig = rig(cx, None);
    let id = rig.add_tab(cx, "needle", &["/tmp/find"]);
    let huge = FoundBatch {
        files: (0..100_001)
            .map(|i| FoundFile {
                relative: ProviderPath::from_text(&format!("f{i}.txt")),
                entry: FsEntry {
                    name: ProviderPath::from_text(&format!("f{i}.txt")),
                    kind: EntryKind::File,
                    size: 1,
                    modified_ms: None,
                    attributes: Attributes::default(),
                },
                hits: FileHits {
                    hits: Vec::new(),
                    total: 1,
                    skipped: None,
                },
                origin: Default::default(),
            })
            .collect(),
        progress: FindProgress {
            scanned: 100_001,
            hits: 100_001,
            matched: 100_001,
            skipped: 0,
            current: None,
        },
    };
    rig.view.update(cx, |view, cx| {
        view.find.book().update(cx, |book, cx| {
            let tab = book.tab_mut(id).expect("tab");
            tab.store.push(0, &huge).expect("huge batch fits");
            tab.rebuild_rows(Instant::now());
            cx.notify();
        });
    });
    let find = rig.open_find(cx);

    rig.press_in(cx, find, "ctrl-s");
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        window.click("find-keep-kind-snapshot", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        window.click("find-keep-save", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    assert!(
        rig.log.lock().expect("log lock").snapshots.is_empty(),
        "oversized snapshot must not call save hook"
    );
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let notice = window.find("find-state-keep-notice");
        assert!(notice.visible());
        assert_eq!(notice.role(), Some(Role::Alert));
        assert!(window.find("find-keep-error").visible());
    })
    .expect("find window");
}

#[gpui_kit::test]
fn empty_name_rejected_hook_error_surfaces_notice_and_escape_restores_list_focus(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx, Some("duplicate collection name"));
    let id = rig.add_tab(cx, "needle", &["/tmp/find"]);
    rig.push_root_files(cx, id, 0, &[("a.rs", 1)]);
    let find = rig.open_find(cx);

    // Move cursor to the file row before opening Keep.
    rig.press_in(cx, find, "down");
    rig.press_in(cx, find, "ctrl-s");

    // Clearing the pre-selected name and saving must be rejected inline without calling the hook.
    rig.press_in(cx, find, "backspace");
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        window.click("find-keep-save", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    assert!(rig.log.lock().expect("log lock").searches.is_empty());
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("find-keep-error").visible());
    })
    .expect("find window");

    // Entering a valid name calls the failing hook and surfaces the error notice.
    rig.type_in(cx, find, "Dup");
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        window.click("find-keep-save", cx);
    })
    .expect("find window");
    cx.run_until_parked();

    assert_eq!(rig.log.lock().expect("log lock").searches.len(), 1);
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        let notice = window.find("find-state-keep-notice");
        assert!(notice.visible());
        assert_eq!(notice.role(), Some(Role::Alert));
        assert!(
            notice
                .label()
                .is_some_and(|label| label.contains("duplicate collection name")),
            "expected hook error in {:?}",
            notice.label()
        );
    })
    .expect("find window");

    // Escape closes the popover and restores focus to the results list (Space marks row 0).
    rig.press_in(cx, find, "escape");
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("find-keep-popover").is_none());
        assert!(window.is_window_active());
    })
    .expect("find window");

    rig.press_in(cx, find, "space");
    let marks = rig.view.read_with(cx, |view, cx| {
        view.find
            .book()
            .read(cx)
            .tab(id)
            .expect("tab")
            .marks
            .clone()
    });
    assert!(
        marks.contains(&0),
        "Space should mark file 0 once list focus is restored after Escape"
    );
}

#[gpui_kit::test]
fn clicking_snapshot_radio_keeps_enter_to_save_working(cx: &mut TestAppContext) {
    let rig = rig(cx, None);
    let id = rig.add_tab(cx, "needle", &["/tmp/find"]);
    rig.push_root_files(cx, id, 0, &[("src/lib.rs", 1)]);
    let find = rig.open_find(cx);

    rig.press_in(cx, find, "ctrl-s");
    // Even if focus leaves the name input (e.g. window/popover click), clicking Snapshot refocuses it.
    let at = cx
        .update_window(find, |_, window, cx| {
            window.blur(cx);
            window.render_frame(cx);
            window.find("find-keep-kind-snapshot").bounds().center()
        })
        .expect("find window");
    crate::test_pointer::click(cx, find, (at, Modifiers::default()));
    cx.run_until_parked();

    rig.press_in(cx, find, "enter");

    let snaps = rig.log.lock().expect("log lock").snapshots.clone();
    assert_eq!(
        snaps.len(),
        1,
        "pressing Enter after clicking Snapshot must submit the Keep popover"
    );
    assert_eq!(snaps[0].3, vec!["/tmp/find/src/lib.rs".to_owned()]);
    cx.update_window(find, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("find-keep-popover").is_none());
    })
    .expect("find window");
}
