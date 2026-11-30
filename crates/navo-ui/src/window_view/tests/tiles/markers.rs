use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, TestAppContext, VisualTestContext, Window, px, size,
};
use navo_core::{AppState, PaneId};
use navo_fs::FakeFs;

use super::super::{fake, open_options_sized, options_for, switched_on, two_panes};
use super::three_panes;
use crate::settings::Field;
use crate::tokens::{self, Mode};
use crate::window_view::NavoWindow;

fn open_wide(
    cx: &mut TestAppContext,
    pick: fn(&FakeFs) -> AppState,
) -> (AnyWindowHandle, Entity<NavoWindow>) {
    let fs = fake();
    let state = pick(&fs);
    let options = switched_on(options_for(fs, state), Field::WindowTabsWithOne);
    let opened = open_options_sized(cx, options, px(1280.));
    VisualTestContext::from_window(opened.0, cx).simulate_resize(size(px(1280.), px(800.)));
    cx.run_until_parked();
    opened
}

fn roles(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> (Vec<PaneId>, PaneId, PaneId) {
    view.read_with(cx, |view, _| {
        let target = view.browser.target_pane().expect("target");
        let panes = view.core_layout().expect("layout").numbered();
        (panes, view.browser.state().focused_pane(), target)
    })
}

fn centre_y(window: &Window, id: (&'static str, u64)) -> f32 {
    f32::from(window.find(id).bounds().center().y)
}

#[gpui_kit::test]
fn three_panes_number_every_pane_and_tag_only_the_target(cx: &mut TestAppContext) {
    let (window, view) = open_wide(cx, three_panes);
    let (panes, _, target) = roles(cx, &view);
    for mode in [Mode::Light, Mode::Dark] {
        cx.update(|cx| tokens::apply(mode, cx));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            for (index, pane) in panes.iter().enumerate() {
                let id = pane.get();
                assert!(
                    window.find(("pane-number", id)).visible(),
                    "pane {}",
                    index + 1
                );
                let tagged = window.try_find(("pane-tag-target", id)).is_some();
                assert_eq!(tagged, *pane == target);
            }
            let id = target.get();
            let line = centre_y(window, ("pane-back", id));
            for mark in ["pane-number", "pane-tag-target"] {
                assert!((centre_y(window, (mark, id)) - line).abs() <= 1., "{mark}");
            }
        })
        .expect("window");
    }
}

#[gpui_kit::test]
fn two_panes_show_no_numbers_but_tag_the_target(cx: &mut TestAppContext) {
    let (window, view) = open_wide(cx, two_panes);
    let (panes, _, target) = roles(cx, &view);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        for pane in &panes {
            let id = pane.get();
            assert!(window.try_find(("pane-number", id)).is_none());
            let tagged = window.try_find(("pane-tag-target", id)).is_some();
            assert_eq!(tagged, *pane == target);
        }
    })
    .expect("window");
}

#[gpui_kit::test]
fn one_pane_mode_shows_no_markers_on_the_shown_pane(cx: &mut TestAppContext) {
    let (window, view) = open_wide(cx, three_panes);
    VisualTestContext::from_window(window, cx).simulate_resize(size(px(800.), px(800.)));
    cx.run_until_parked();
    let (_, focused, _) = roles(cx, &view);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let id = focused.get();
        assert!(window.try_find(("pane-number", id)).is_none());
        assert!(window.try_find(("pane-tag-target", id)).is_none());
    })
    .expect("window");
}
