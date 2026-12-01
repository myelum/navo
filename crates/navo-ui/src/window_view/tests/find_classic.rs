//! Tests for the Classic Find overlay: General, Text, Filters, Saved tabs and Alt+F7 routing.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Role, TestAppContext};
use navo_core::Location;
use navo_core::find::{GitRules, TextEncoding};
use navo_fs::find::FindProgress;

use super::super::{
    DriveHooks, DriveIcon, DriveInfo, FindHooks, NavoWindow, SavedSearch, SearchHooks, StartOptions,
};
use super::{fake, open_options, options_for, settle, two_panes};
use crate::command_center::ContentSource;
use crate::settings::{Change, Field, Value};

struct Rig {
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
}

fn test_drives() -> Vec<DriveInfo> {
    vec![DriveInfo {
        root: Location::new("/mnt/data").expect("drive location"),
        letter: Some('D'),
        icon: DriveIcon::Fixed,
        label: Some("Data".to_owned()),
        remote: None,
        connected: true,
        space: None,
    }]
}

fn rig(cx: &mut TestAppContext) -> Rig {
    let fs = fake();
    let state = two_panes(&fs);
    let options = StartOptions {
        drives: DriveHooks {
            refresh: Arc::new(test_drives),
            ..DriveHooks::none()
        },
        ..options_for(fs, state)
    };
    let (window, view) = open_options(cx, options);
    view.update(cx, |view, _| {
        view.command_center.content_source =
            ContentSource::with_walk(Arc::new(|_, _, _, _| Ok(FindProgress::default())));
    });
    settle(cx, &view);
    Rig { window, view }
}

impl Rig {
    fn open_classic(&self, cx: &mut TestAppContext) {
        let view = self.view.clone();
        cx.update_window(self.window, |_, window, cx| {
            view.update(cx, |view, cx| view.open_classic_find(window, cx));
        })
        .expect("navo window");
        cx.executor().advance_clock(Duration::from_millis(120));
        cx.run_until_parked();
    }

    fn render(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
        })
        .expect("navo window");
        cx.run_until_parked();
    }

    fn press(&self, cx: &mut TestAppContext, key: &str) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        })
        .expect("navo window");
        cx.run_until_parked();
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) {
        let id = id.into();
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .expect("navo window");
        cx.run_until_parked();
    }

    fn type_into(&self, cx: &mut TestAppContext, id: &'static str, text: &str) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .expect("navo window");
        cx.run_until_parked();
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.input(text, cx);
        })
        .expect("navo window");
        cx.run_until_parked();
    }

    fn core_pane_focused(&self, cx: &mut TestAppContext) -> bool {
        let pane = self
            .view
            .read_with(cx, |view, _| view.browser.state().focused_pane());
        let focus = self.view.update(cx, |view, cx| view.handle(pane, cx));
        cx.update_window(self.window, |_, window, _| focus.is_focused(window))
            .expect("navo window")
    }
}

#[gpui_kit::test]
fn classic_general_and_text_fields_build_query_and_enter_opens_find_results(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx);
    rig.open_classic(cx);

    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("find-classic-dialog").visible());
        assert!(window.find("find-classic-names").visible());
        assert!(window.find("find-classic-folder-add").visible());
        assert!(window.find("find-classic-depth").visible());
        assert!(window.find(("find-classic-drive", 0usize)).visible());
    })
    .expect("navo window");

    // General tab: names, extra folder, drive picker, remove initial folder, depth.
    rig.type_into(cx, "find-classic-names", "*.rs");
    rig.type_into(cx, "find-classic-folder-add", "/tmp/extra");
    rig.click(cx, "find-classic-folder-add-btn");
    rig.click(cx, ("find-classic-drive", 0usize));
    rig.click(cx, ("find-classic-folder-remove", 0usize));
    rig.type_into(cx, "find-classic-depth", "3");

    // Switch to Text tab via Alt+T access key.
    rig.press(cx, "alt-t");
    rig.type_into(cx, "find-classic-text", "needle");
    rig.click(cx, "find-classic-case");
    rig.click(cx, "find-classic-word");
    rig.click(cx, "find-classic-not");
    rig.click(cx, "find-classic-enc-utf8");

    // Live token preview reflects every General + Text field.
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        let preview = window.find("find-classic-token-preview");
        let label = preview.label().unwrap_or_default().to_owned();
        assert!(label.contains("needle"), "preview missing text: {label}");
        assert!(
            label.contains("name:*.rs"),
            "preview missing names: {label}"
        );
        assert!(
            label.contains("in:/tmp/extra"),
            "preview missing added folder: {label}"
        );
        assert!(
            label.contains("in:/mnt/data"),
            "preview missing drive root: {label}"
        );
        assert!(label.contains("depth:3"), "preview missing depth: {label}");
        assert!(label.contains("case:on"), "preview missing case: {label}");
        assert!(label.contains("word:on"), "preview missing word: {label}");
        assert!(label.contains("not:on"), "preview missing not: {label}");
        assert!(
            label.contains("enc:utf8"),
            "preview missing encoding: {label}"
        );
    })
    .expect("navo window");

    // Enter submits: closes Classic overlay and opens Find results window with a new tab.
    rig.press(cx, "enter");

    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("find-classic-dialog").is_none());
    })
    .expect("navo window");

    rig.view.read_with(cx, |view, cx| {
        assert!(view.find.is_open(), "Find results window should be open");
        let book = view.find.book().read(cx);
        assert_eq!(book.len(), 1);
        let tab = book.active().expect("active results tab");
        assert_eq!(tab.query.text, "needle");
        assert_eq!(tab.query.name.as_deref(), Some("*.rs"));
        assert_eq!(tab.query.within, ["/tmp/extra", "/mnt/data"]);
        assert_eq!(tab.query.depth, Some(3));
        assert!(tab.query.case);
        assert!(tab.query.word);
        assert!(tab.query.invert);
        assert_eq!(tab.query.encodings, [TextEncoding::Utf8]);
    });
}

#[gpui_kit::test]
fn classic_invalid_fields_show_inline_error_and_prevent_submit(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.open_classic(cx);

    rig.press(cx, "alt-t");
    rig.type_into(cx, "find-classic-hex", "zz");
    rig.press(cx, "enter");

    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find("find-classic-dialog").visible(),
            "overlay must stay open on validation error"
        );
        let err = window.find("find-classic-error");
        assert!(err.visible());
        assert_eq!(err.role(), Some(Role::Alert));
    })
    .expect("navo window");

    rig.view.read_with(cx, |view, cx| {
        assert!(!view.find.is_open());
        assert!(view.find.book().read(cx).is_empty());
    });
}

#[gpui_kit::test]
fn classic_escape_closes_overlay_and_restores_pane_focus(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.open_classic(cx);
    rig.render(cx);

    rig.press(cx, "escape");

    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("find-classic-dialog").is_none());
    })
    .expect("navo window");
    assert!(
        rig.core_pane_focused(cx),
        "pane focus should be restored after closing Classic Find"
    );
}

#[derive(Default)]
struct SavedStore {
    next_id: i64,
    items: Vec<SavedSearch>,
}

fn rig_with_saved(
    cx: &mut TestAppContext,
    initial: Vec<SavedSearch>,
) -> (Rig, Arc<Mutex<SavedStore>>) {
    let next_id = initial.iter().map(|s| s.id).max().unwrap_or(0) + 1;
    let store = Arc::new(Mutex::new(SavedStore {
        next_id,
        items: initial,
    }));
    let list_store = Arc::clone(&store);
    let save_store = Arc::clone(&store);
    let delete_store = Arc::clone(&store);
    let fs = fake();
    let state = two_panes(&fs);
    let options = StartOptions {
        drives: DriveHooks {
            refresh: Arc::new(test_drives),
            ..DriveHooks::none()
        },
        search: SearchHooks {
            find: FindHooks {
                saved: Arc::new(move || list_store.lock().expect("saved lock").items.clone()),
                save_search: Arc::new(move |name, query, base| {
                    let mut guard = save_store.lock().expect("saved lock");
                    let id = guard.next_id;
                    guard.next_id += 1;
                    guard.items.push(SavedSearch {
                        id,
                        name: name.to_owned(),
                        query: query.to_owned(),
                        base: base.map(str::to_owned),
                    });
                    Ok(id)
                }),
                delete_saved: Arc::new(move |id| {
                    let mut guard = delete_store.lock().expect("saved lock");
                    guard.items.retain(|item| item.id != id);
                    Ok(())
                }),
                ..FindHooks::none()
            },
            ..SearchHooks::none()
        },
        ..options_for(fs, state)
    };
    let (window, view) = open_options(cx, options);
    view.update(cx, |view, _| {
        view.command_center.content_source =
            ContentSource::with_walk(Arc::new(|_, _, _, _| Ok(FindProgress::default())));
    });
    settle(cx, &view);
    (Rig { window, view }, store)
}

#[gpui_kit::test]
fn classic_filters_tab_builds_tokens_and_submits_query(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.open_classic(cx);

    rig.press(cx, "alt-f");
    rig.type_into(cx, "find-classic-ext", "rs,toml");
    rig.type_into(cx, "find-classic-size", "<50MB");
    rig.type_into(cx, "find-classic-modified", "<7d");
    rig.type_into(cx, "find-classic-attrs", "hidden,-readonly");
    rig.click(cx, "find-classic-archives");
    rig.click(cx, "find-classic-git-off");
    rig.click(cx, "find-classic-docs");

    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        let label = window
            .find("find-classic-token-preview")
            .label()
            .unwrap_or_default()
            .to_owned();
        assert!(label.contains("ext:rs,toml"), "missing ext: {label}");
        assert!(label.contains("size:<"), "missing size: {label}");
        assert!(label.contains("mod:<7d"), "missing mod: {label}");
        assert!(
            label.contains("attr:hidden,-readonly"),
            "missing attrs: {label}"
        );
        assert!(label.contains("arc:on"), "missing arc: {label}");
        assert!(label.contains("git:off"), "missing git: {label}");
        assert!(label.contains("docs:on"), "missing docs: {label}");
    })
    .expect("navo window");

    rig.press(cx, "enter");

    rig.view.read_with(cx, |view, cx| {
        assert!(view.find.is_open());
        let book = view.find.book().read(cx);
        let tab = book.active().expect("active results tab");
        assert_eq!(tab.query.ext, ["rs", "toml"]);
        assert!(tab.query.size.is_some());
        assert!(tab.query.modified.is_some());
        assert_eq!(tab.query.attrs.len(), 2);
        assert!(tab.query.archives);
        assert_eq!(tab.query.git_rules, GitRules::Off);
        assert!(tab.query.docs);
    });
}

#[gpui_kit::test]
fn classic_saved_tab_loads_deletes_and_saves_via_background_hooks(cx: &mut TestAppContext) {
    let (rig, store) = rig_with_saved(
        cx,
        vec![
            SavedSearch {
                id: 1,
                name: "Rust TODOs".to_owned(),
                query: "TODO ext:rs case:on arc:on".to_owned(),
                base: Some("/tmp/proj".to_owned()),
            },
            SavedSearch {
                id: 2,
                name: "Old Logs".to_owned(),
                query: "error ext:log".to_owned(),
                base: Some("/tmp/logs".to_owned()),
            },
        ],
    );
    rig.open_classic(cx);

    // Switch to Saved tab via Alt+S; background hook loads both items.
    rig.press(cx, "alt-s");
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(("find-classic-saved-row", 1usize)).visible());
        assert!(window.find(("find-classic-saved-row", 2usize)).visible());
    })
    .expect("navo window");

    // Load saved search #1 -> populates form fields and token preview.
    rig.click(cx, ("find-classic-saved-load", 1usize));
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        let label = window
            .find("find-classic-token-preview")
            .label()
            .unwrap_or_default()
            .to_owned();
        assert!(label.contains("TODO"), "loaded text missing: {label}");
        assert!(label.contains("ext:rs"), "loaded ext missing: {label}");
        assert!(label.contains("case:on"), "loaded case missing: {label}");
        assert!(label.contains("arc:on"), "loaded arc missing: {label}");
        assert!(
            label.contains("in:/tmp/proj"),
            "loaded base folder missing: {label}"
        );
    })
    .expect("navo window");

    // Switch back to Saved tab, delete #2, verify list refreshes and notice appears.
    rig.press(cx, "alt-s");
    rig.click(cx, ("find-classic-saved-delete", 2usize));
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(("find-classic-saved-row", 1usize)).visible());
        assert!(
            window
                .try_find(("find-classic-saved-row", 2usize))
                .is_none()
        );
        let notice = window.find("find-classic-saved-notice");
        assert!(notice.visible());
        assert_eq!(notice.role(), Some(Role::Status));
    })
    .expect("navo window");
    assert_eq!(store.lock().expect("saved lock").items.len(), 1);

    // Save current query under a new name -> persists via hook and appears in list.
    rig.type_into(cx, "find-classic-save-name", "My Saved");
    rig.click(cx, "find-classic-save-btn");
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(("find-classic-saved-row", 3usize)).visible());
        let notice = window.find("find-classic-saved-notice");
        assert!(notice.visible());
        assert_eq!(notice.role(), Some(Role::Status));
    })
    .expect("navo window");
    let items = store.lock().expect("saved lock").items.clone();
    assert_eq!(items.len(), 2);
    assert_eq!(items[1].name, "My Saved");
    assert!(items[1].query.contains("TODO"));
    assert!(items[1].query.contains("ext:rs"));
}

#[gpui_kit::test]
fn alt_f7_with_palette_setting_opens_command_center_content_mode(cx: &mut TestAppContext) {
    let rig = rig(cx);
    assert_eq!(
        rig.view.read_with(cx, |view, _| view
            .values
            .get(Field::SearchAltF7Opens)
            .clone()),
        Value::Pick(0)
    );

    rig.press(cx, "alt-f7");
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();

    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("find-classic-dialog").is_none(),
            "Pick(0) must not open Classic Find"
        );
        assert!(
            window.find("command-center").visible(),
            "Pick(0) must open Command Center"
        );
        assert!(
            window.find("command-center-scope").visible(),
            "Pick(0) must open Command Center in Content mode"
        );
    })
    .expect("navo window");
}

#[gpui_kit::test]
fn alt_f7_with_classic_setting_opens_classic_prefilled_and_ctrl_k_stays_palette(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx);
    let expected_folder = rig.view.read_with(cx, |view, _| {
        view.browser
            .state()
            .active_tab()
            .base_or_location()
            .as_str()
            .to_owned()
    });
    rig.view.update(cx, |view, _| {
        view.values = view.values.with(&Change {
            field: Field::SearchAltF7Opens,
            value: Value::Pick(1),
        });
    });

    rig.press(cx, "alt-f7");
    cx.executor().advance_clock(Duration::from_millis(120));
    cx.run_until_parked();

    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find("find-classic-dialog").visible(),
            "Pick(1) must open Classic Find overlay"
        );
        assert!(
            window.try_find("command-center").is_none(),
            "Pick(1) must not open Command Center"
        );
        let label = window
            .find("find-classic-token-preview")
            .label()
            .unwrap_or_default()
            .to_owned();
        assert!(
            label.contains(&expected_folder),
            "Classic Find must pre-populate active pane folder ({expected_folder}), got: {label}"
        );
    })
    .expect("navo window");

    // Closing Classic Find and pressing Ctrl+K must still open the Command Center palette.
    rig.press(cx, "escape");
    rig.press(cx, "ctrl-k");
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();

    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("find-classic-dialog").is_none());
        assert!(window.find("command-center").visible());
    })
    .expect("navo window");
}

#[gpui_kit::test]
fn classic_scrim_blocks_navo_background_shortcuts_drops_and_reentry(cx: &mut TestAppContext) {
    let rig = rig(cx);
    super::jobs::add(cx, &rig.view, super::jobs::running(99, 1024));
    rig.view.update(cx, |view, _| {
        view.job_ui.is_card_hidden = true;
    });
    rig.open_classic(cx);

    rig.view.read_with(cx, |view, _| {
        assert!(
            view.dialog_is_open(),
            "Classic Find must register as an open dialog"
        );
        assert!(
            view.drops_blocked(),
            "Classic Find must block external file drops"
        );
    });

    // Move focus off text inputs (click a checkbox on Text tab) so Ctrl+Z is not eaten by TextField.
    rig.press(cx, "alt-t");
    rig.click(cx, "find-classic-case");

    for key in [
        "ctrl-k",
        "f10",
        "ctrl-,",
        "ctrl-j",
        "ctrl-shift-j",
        "ctrl-z",
    ] {
        rig.press(cx, key);
    }

    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find("find-classic-dialog").visible(),
            "Classic Find must remain open behind blocked shortcuts"
        );
        assert!(
            window.try_find("command-center").is_none(),
            "Ctrl+K / Ctrl+Shift+J must not open Command Center behind Classic Find"
        );
    })
    .expect("navo window");

    rig.view.read_with(cx, |view, _| {
        assert!(
            !view.command_center.is_open(),
            "Command Center must not open behind Classic Find"
        );
        assert!(
            view.app_menu.is_none(),
            "F10 must not open App Menu behind Classic Find"
        );
        assert!(
            !view.settings.is_open(),
            "Ctrl+, must not open Settings behind Classic Find"
        );
        assert!(
            view.job_ui.is_card_hidden,
            "Ctrl+J must not toggle Jobs card behind Classic Find"
        );
        assert!(
            !view.find.is_open(),
            "Ctrl+Shift+J must not open Find Results behind Classic Find"
        );
        assert!(
            view.clipboard_notice().is_none(),
            "Ctrl+Z must not run Navo undo behind Classic Find"
        );
    });

    // Closing Classic Find and opening Command Center must guard open_classic_find against re-entry.
    rig.press(cx, "escape");
    rig.press(cx, "ctrl-k");
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    rig.open_classic(cx);
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("find-classic-dialog").is_none(),
            "open_classic_find must not open over an active Command Center"
        );
    })
    .expect("navo window");
}

#[gpui_kit::test]
fn classic_saved_with_relative_in_updates_base_before_submit(cx: &mut TestAppContext) {
    let (rig, _) = rig_with_saved(
        cx,
        vec![SavedSearch {
            id: 1,
            name: "Proj A src".to_owned(),
            query: "TODO in:src".to_owned(),
            base: Some("/proj-a".to_owned()),
        }],
    );
    rig.open_classic(cx);

    rig.press(cx, "alt-s");
    rig.click(cx, ("find-classic-saved-load", 1usize));
    rig.press(cx, "enter");

    rig.view.read_with(cx, |view, cx| {
        let book = view.find.book().read(cx);
        let tab = book.active().expect("submitted results tab");
        assert_eq!(
            tab.base.as_str(),
            "/proj-a",
            "loading a saved search must update Classic Find's base"
        );
        assert_eq!(
            tab.roots,
            vec![Location::new("/proj-a/src").expect("resolved root")],
            "relative in:src must resolve against the saved search base"
        );
    });
}
