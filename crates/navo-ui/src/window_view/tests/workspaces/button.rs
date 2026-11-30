//! The workspace pills in the title bar and the card tray they open.

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Modifiers, TestAppContext};

use super::super::fkeys::hold;
use super::super::press;
use super::{ALT, rig, shape, tray};
use crate::window_view::NavoWindow;

/// The pill of workspace `n`: its spoken name and whether it is the selected one.
fn pill(cx: &mut TestAppContext, window: AnyWindowHandle, n: usize) -> Option<(String, bool)> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(("title-workspace", n)).map(|el| {
            let label = el.label().unwrap_or_default().to_owned();
            (label, el.selected() == Some(true))
        })
    })
    .expect("window")
}

fn active_number(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> usize {
    view.read_with(cx, |view, _| {
        let state = view.browser.state();
        let core = state.window(state.focused_window()).expect("core window");
        core.active_workspace() + 1
    })
}

fn click_pill(cx: &mut TestAppContext, window: AnyWindowHandle, n: usize) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(("title-workspace", n), cx);
        window.render_frame(cx);
    })
    .expect("window");
    cx.run_until_parked();
}

/// Clicks the pill of the current workspace, which opens or closes the card tray.
fn click_current(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<NavoWindow>) {
    let n = active_number(cx, view);
    click_pill(cx, window, n);
}

fn pinned(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> bool {
    view.read_with(cx, |view, _| view.workspace_keys.pinned)
}

fn active_name(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> String {
    view.read_with(cx, |view, _| {
        let state = view.browser.state();
        let core = state.window(state.focused_window()).expect("core window");
        core.workspaces()[core.active_workspace()].name.clone()
    })
}

#[gpui_kit::test]
fn the_title_bar_has_a_pill_per_workspace_and_selects_the_current_one(cx: &mut TestAppContext) {
    let (window, view) = rig(cx);
    let name = active_name(cx, &view);
    let (label, is_selected) = pill(cx, window, 1).expect("first pill");
    assert!(label.contains(&name) && label.contains("1 of 2"), "{label}");
    assert!(is_selected);
    assert_eq!(
        pill(cx, window, 2).map(|(_, selected)| selected),
        Some(false)
    );
    assert_eq!(pill(cx, window, 3), None);
}

#[gpui_kit::test]
fn a_click_on_another_pill_switches_to_that_workspace(cx: &mut TestAppContext) {
    let (window, view) = rig(cx);
    click_pill(cx, window, 2);
    assert_eq!(shape(cx, &view), (1, 2));
    assert!(!tray(cx, &view) && !pinned(cx, &view));
    assert_eq!(
        pill(cx, window, 2).map(|(_, selected)| selected),
        Some(true)
    );
}

#[gpui_kit::test]
fn the_plus_pill_creates_a_workspace(cx: &mut TestAppContext) {
    let (window, view) = rig(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("title-workspace-new", cx);
        window.render_frame(cx);
    })
    .expect("window");
    cx.run_until_parked();
    assert_eq!(shape(cx, &view), (2, 3));
}

#[gpui_kit::test]
fn a_click_pins_the_tray_past_the_alt_release(cx: &mut TestAppContext) {
    let (window, view) = rig(cx);
    click_current(cx, window, &view);
    assert!(tray(cx, &view) && pinned(cx, &view));
    hold(cx, window, ALT);
    hold(cx, window, Modifiers::default());
    assert!(tray(cx, &view));
    assert_eq!(shape(cx, &view), (0, 2));
}

#[gpui_kit::test]
fn alt_number_and_release_still_switch_while_pinned(cx: &mut TestAppContext) {
    let (window, view) = rig(cx);
    click_current(cx, window, &view);
    hold(cx, window, ALT);
    press(cx, window, &view, "alt-2");
    hold(cx, window, Modifiers::default());
    assert_eq!(shape(cx, &view), (1, 2));
    assert!(tray(cx, &view) && pinned(cx, &view));
    assert_eq!(
        pill(cx, window, 2).map(|(_, selected)| selected),
        Some(true)
    );
}

#[gpui_kit::test]
fn a_second_click_closes_the_pinned_tray(cx: &mut TestAppContext) {
    let (window, view) = rig(cx);
    click_current(cx, window, &view);
    click_current(cx, window, &view);
    assert!(!tray(cx, &view) && !pinned(cx, &view));
}

#[gpui_kit::test]
fn escape_closes_the_pinned_tray(cx: &mut TestAppContext) {
    let (window, view) = rig(cx);
    click_current(cx, window, &view);
    press(cx, window, &view, "escape");
    assert!(!tray(cx, &view) && !pinned(cx, &view));
    click_current(cx, window, &view);
    assert!(tray(cx, &view));
}

#[gpui_kit::test]
fn the_app_menu_workspaces_entry_opens_and_pins_the_tray(cx: &mut TestAppContext) {
    let (window, view) = rig(cx);
    press(cx, window, &view, "f10");
    press(cx, window, &view, "w");
    press(cx, window, &view, "enter");
    assert!(view.read_with(cx, |view, _| view.app_menu.is_none()));
    assert!(tray(cx, &view) && pinned(cx, &view));
    hold(cx, window, ALT);
    hold(cx, window, Modifiers::default());
    assert!(tray(cx, &view));
}

#[gpui_kit::test]
fn a_card_foot_button_works_while_pinned_without_alt(cx: &mut TestAppContext) {
    let (window, view) = rig(cx);
    let first = active_name(cx, &view);
    click_current(cx, window, &view);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within(("workspace-card", 1usize))
            .click(("workspace-move-right", 1usize), cx);
        window.render_frame(cx);
    })
    .expect("window");
    cx.run_until_parked();
    let second = view.read_with(cx, |view, _| {
        let state = view.browser.state();
        let core = state.window(state.focused_window()).expect("core window");
        core.workspaces()[1].name.clone()
    });
    assert_eq!(second, first);
    assert!(tray(cx, &view) && pinned(cx, &view));
}

#[gpui_kit::test]
fn one_workspace_pill_opens_the_tray_and_new_creates_the_second(cx: &mut TestAppContext) {
    let (window, view) = super::super::open(cx, std::rc::Rc::default());
    hold(cx, window, Modifiers::default());
    cx.update(|cx| cx.set_reduce_motion(true));
    assert_eq!(shape(cx, &view), (0, 1));
    click_current(cx, window, &view);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("workspace-tray").visible());
        assert!(window.find(("workspace-card", 1usize)).visible());
        assert!(window.find("workspace-new").visible());
        window.click("workspace-new-switch", cx);
        window.render_frame(cx);
    })
    .expect("window");
    cx.run_until_parked();
    assert_eq!(shape(cx, &view), (1, 2));
}

#[gpui_kit::test]
fn one_workspace_pill_opens_the_tray_from_the_path_field(cx: &mut TestAppContext) {
    let (window, view) = super::super::open(cx, std::rc::Rc::default());
    hold(cx, window, Modifiers::default());
    cx.update(|cx| cx.set_reduce_motion(true));
    press(cx, window, &view, "alt-d");
    assert!(view.read_with(cx, |view, _| view.path_edit.is_some()));
    click_current(cx, window, &view);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("workspace-tray").visible());
        assert!(window.find(("workspace-card", 1usize)).visible());
        assert!(window.find("workspace-new").visible());
    })
    .expect("window");
    assert!(tray(cx, &view) && pinned(cx, &view));
}

#[gpui_kit::test]
fn one_workspace_pill_opens_the_tray_while_no_pane_has_focus(cx: &mut TestAppContext) {
    let (window, view) = super::super::open(cx, std::rc::Rc::default());
    hold(cx, window, Modifiers::default());
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| window.blur(cx))
        .expect("window");
    click_current(cx, window, &view);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("workspace-tray").visible());
        assert!(window.find("workspace-new").visible());
    })
    .expect("window");
    assert!(tray(cx, &view) && pinned(cx, &view));
}
