//! Tests for the Classic Find overlay: General, Text, Filters, Saved tabs and Alt+F7 routing.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Role, TestAppContext};
use navo_core::Location;
use navo_core::find::TextEncoding;
use navo_fs::find::FindProgress;

use super::super::{DriveHooks, DriveIcon, DriveInfo, NavoWindow, StartOptions};
use super::{fake, open_options, options_for, settle, two_panes};
use crate::command_center::ContentSource;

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
