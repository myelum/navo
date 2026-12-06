//! The bar over the focused list while items are marked.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, InputEvent as _, Modifiers, ScrollDelta,
    ScrollEvent, TestAppContext, point, px,
};
use navo_core::{AppState, OpKind};
use navo_fs::FakeFs;

use super::{fake, home_beside_dest, open_options_sized, open_with, options_for, press, settle};
use crate::window_view::NavoWindow;

struct Rig {
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
}

fn rig(cx: &mut TestAppContext) -> Rig {
    let fs = fake();
    let state = home_beside_dest(&fs);
    let (window, view) = open_with(cx, fs, state, Rc::default());
    Rig { window, view }
}

impl Rig {
    fn press(&self, cx: &mut TestAppContext, key: &str) {
        press(cx, self.window, &self.view, key);
    }

    fn pane(&self, cx: &mut TestAppContext) -> u64 {
        self.view
            .read_with(cx, |view, _| view.browser.state().focused_pane().get())
    }

    fn shows_bar(&self, cx: &mut TestAppContext) -> bool {
        let pane = self.pane(cx);
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(("selection-bar", pane)).is_some()
        })
        .expect("window")
    }

    fn click(&self, cx: &mut TestAppContext, button: &'static str) {
        let pane = self.pane(cx);
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within(("selection-bar", pane))
                .click((button, pane), cx);
        })
        .expect("window");
        settle(cx, &self.view);
    }

    fn marked(&self, cx: &mut TestAppContext) -> Vec<u64> {
        self.view.read_with(cx, |view, _| {
            view.browser.state().active_tab().selection().marked()
        })
    }

    fn cursor(&self, cx: &mut TestAppContext) -> u64 {
        self.view.read_with(cx, |view, _| {
            view.browser.state().active_tab().view().cursor
        })
    }
}

#[gpui_kit::test]
fn the_bar_shows_only_while_something_is_marked(cx: &mut TestAppContext) {
    let rig = rig(cx);
    assert!(!rig.shows_bar(cx));
    rig.press(cx, "insert");
    assert!(rig.shows_bar(cx));
    rig.press(cx, "ctrl-shift-a");
    assert!(!rig.shows_bar(cx));
}

#[gpui_kit::test]
fn the_clear_button_unmarks_everything(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "insert");
    rig.click(cx, "selection-clear");
    assert!(rig.marked(cx).is_empty());
    assert!(!rig.shows_bar(cx));
}

#[gpui_kit::test]
fn the_copy_and_delete_buttons_ask_like_their_keys(cx: &mut TestAppContext) {
    for (button, kind) in [
        ("selection-copy", OpKind::Copy),
        ("selection-delete", OpKind::Recycle),
    ] {
        let rig = rig(cx);
        rig.press(cx, "insert");
        rig.click(cx, button);
        let pending = rig
            .view
            .read_with(cx, |view, _| view.browser.pending().map(|p| p.plan.kind));
        assert_eq!(pending, Some(kind), "{button}");
    }
}

#[gpui_kit::test]
fn rename_goes_back_to_the_marked_item_after_the_cursor_moved_on(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "insert");
    assert_eq!((rig.marked(cx), rig.cursor(cx)), (vec![0], 1));
    rig.click(cx, "selection-rename");
    assert_eq!(rig.cursor(cx), 0);
    assert!(rig.view.read_with(cx, |view, _| view.prompt.is_some()));
}

#[gpui_kit::test]
fn renaming_several_items_opens_the_batch_tool(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "insert");
    rig.press(cx, "insert");
    assert_eq!(rig.marked(cx), vec![0, 1]);
    rig.click(cx, "selection-rename");
    assert!(
        rig.view
            .read_with(cx, |view, _| view.multi_rename_inputs().is_some())
    );
}

fn tall_folder() -> (Arc<FakeFs>, AppState) {
    let fs = fake();
    for index in 0..80 {
        fs.add_file(&format!("home/file-{index:02}.txt"), 10);
    }
    let state = home_beside_dest(&fs);
    (fs, state)
}

#[gpui_kit::test]
fn the_cursor_row_stays_above_the_bar(cx: &mut TestAppContext) {
    let (fs, state) = tall_folder();
    let (window, view) = open_with(cx, fs, state, Rc::default());
    let rig = Rig { window, view };
    rig.press(cx, "end");
    rig.press(cx, "insert");
    let (pane, cursor) = (rig.pane(cx), rig.cursor(cx));
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        let bar = window.find(("selection-bar", pane)).bounds();
        let row = window
            .within(("list", pane))
            .find(("row", usize::try_from(cursor).expect("row")))
            .bounds();
        assert!(
            row.bottom() <= bar.top(),
            "the cursor row {row:?} is under the bar {bar:?}"
        );
    })
    .expect("window");
}

#[gpui_kit::test]
fn the_bar_fits_the_smallest_window(cx: &mut TestAppContext) {
    let fs = fake();
    let state = home_beside_dest(&fs);
    let (window, view) = open_options_sized(cx, options_for(fs, state), px(800.));
    let rig = Rig { window, view };
    rig.press(cx, "insert");
    let pane = rig.pane(cx);
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        let card = window.find(("pane", pane)).bounds();
        let bar = window.find(("selection-bar", pane)).bounds();
        assert!(
            bar.left() >= card.left() && bar.right() <= card.right(),
            "the bar {bar:?} leaves the pane {card:?}"
        );
        let clear: ElementId = ("selection-clear", pane).into();
        assert!(window.try_find(clear).is_some());
    })
    .expect("window");
}

fn wheel_list(rig: &Rig, cx: &mut TestAppContext, delta_y: f32) {
    let pane = rig.pane(cx);
    let centre = cx
        .update_window(rig.window, |_, window, cx| {
            window.render_frame(cx);
            window.within(("list", pane)).find("list").bounds().center()
        })
        .expect("window");
    let wheel = ScrollEvent {
        position: centre,
        delta: ScrollDelta::Pixels(point(px(0.), px(delta_y))),
        modifiers: Modifiers::default(),
        ..Default::default()
    };
    cx.update_window(rig.window, |_, window, cx| {
        window.dispatch_event(
            crate::test_pointer::moved(None, centre, Modifiers::default()),
            cx,
        );
        window.dispatch_event(wheel.to_platform_input(), cx);
        window.render_frame(cx);
    })
    .expect("window");
    settle(cx, &rig.view);
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("window");
}

#[gpui_kit::test]
fn paging_down_and_jumping_to_end_with_marked_item_stays_visible_on_first_frame(
    cx: &mut TestAppContext,
) {
    for key in ["pagedown", "end"] {
        let (fs, state) = tall_folder();
        let (window, view) = open_with(cx, fs, state, Rc::default());
        let rig = Rig { window, view };
        rig.press(cx, "insert");
        let pane = rig.pane(cx);
        // Single frame immediately after key: must not be blank or shifted above the viewport.
        cx.update_window(rig.window, |_, window, cx| {
            window.render_frame(cx);
            let list_top = window.within(("list", pane)).find("list").bounds().top();
            window.press(key, cx);
            let cursor = rig.view.read(cx).browser.state().active_tab().view().cursor;
            let bar = window.find(("selection-bar", pane)).bounds();
            let row = window
                .within(("list", pane))
                .find(("row", usize::try_from(cursor).expect("row")))
                .bounds();
            assert!(
                row.top() >= list_top - px(1.),
                "{key}: cursor row {row:?} shifted above list top {list_top:?}"
            );
            assert!(
                row.bottom() <= bar.top(),
                "{key}: cursor row {row:?} is under the selection bar {bar:?}"
            );
        })
        .expect("window");
    }
}

#[gpui_kit::test]
fn scrolling_up_away_from_marked_item_keeps_top_row_visible(cx: &mut TestAppContext) {
    let (fs, state) = tall_folder();
    let (window, view) = open_with(cx, fs, state, Rc::default());
    let rig = Rig { window, view };
    rig.press(cx, "pagedown");
    rig.press(cx, "pagedown");
    rig.press(cx, "insert");
    let pane = rig.pane(cx);
    let unlifted_top = cx
        .update_window(rig.window, |_, window, cx| {
            window.render_frame(cx);
            window.find(("list", pane)).bounds().top()
        })
        .expect("window");
    wheel_list(&rig, cx, 4000.);
    cx.update_window(rig.window, |_, window, _| {
        let list = window.within(("list", pane)).find("list").bounds();
        let row0 = window.within(("list", pane)).find(("row", 0usize)).bounds();
        assert!(
            row0.top() >= unlifted_top && (row0.top() - list.top()).abs() <= px(1.),
            "row 0 {row0:?} should sit at top of list {list:?} (container top {unlifted_top:?})"
        );
    })
    .expect("window");
}

#[gpui_kit::test]
fn wheel_scrolling_down_from_lifted_cursor_moves_monotonically_without_clipping(
    cx: &mut TestAppContext,
) {
    let (fs, state) = tall_folder();
    let (window, view) = open_with(cx, fs, state, Rc::default());
    let rig = Rig { window, view };
    let pane = rig.pane(cx);
    let base_top = cx
        .update_window(rig.window, |_, window, cx| {
            window.render_frame(cx);
            window.within(("list", pane)).find("list").bounds().top()
        })
        .expect("window");
    rig.press(cx, "insert");
    // Move cursor to the bottom visible row so it is lifted above the selection bar.
    rig.press(cx, "pagedown");
    let tracked = usize::try_from(rig.cursor(cx)).expect("cursor");
    let mut prev_y = cx
        .update_window(rig.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within(("list", pane))
                .find(("row", tracked))
                .bounds()
                .top()
        })
        .expect("window");
    for step in 0..4 {
        wheel_list(&rig, cx, -28.);
        let (list_top, row_y) = cx
            .update_window(rig.window, |_, window, _| {
                let list_top = window.within(("list", pane)).find("list").bounds().top();
                let row_y = window
                    .within(("list", pane))
                    .find(("row", tracked))
                    .bounds()
                    .top();
                (list_top, row_y)
            })
            .expect("window");
        assert!(
            (list_top - base_top).abs() <= px(1.),
            "step {step}: list top {list_top:?} was clipped above base {base_top:?}"
        );
        assert!(
            row_y < prev_y,
            "step {step}: scrolling down must move row upward monotonically (prev={prev_y:?}, now={row_y:?})"
        );
        prev_y = row_y;
    }
    // Keyboard navigation back to the bottom still lifts the cursor above the selection bar.
    rig.press(cx, "end");
    let end_cursor = usize::try_from(rig.cursor(cx)).expect("cursor");
    cx.update_window(rig.window, |_, window, _| {
        let bar = window.find(("selection-bar", pane)).bounds();
        let row = window
            .within(("list", pane))
            .find(("row", end_cursor))
            .bounds();
        assert!(
            row.bottom() <= bar.top(),
            "keyboard End after wheel scroll must lift cursor {row:?} above bar {bar:?}"
        );
    })
    .expect("window");
}
