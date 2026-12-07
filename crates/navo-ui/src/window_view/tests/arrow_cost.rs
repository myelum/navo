use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Keystroke, TestAppContext, VisualTestContext, px,
    size,
};
use navo_core::PaneId;

use super::mouse_cost::child_renders;
use super::{fake, home_beside_dest, open_options_sized, options_for};
use crate::window_view::NavoWindow;

fn open_large_two_panes(
    cx: &mut TestAppContext,
    count: usize,
) -> (AnyWindowHandle, Entity<NavoWindow>, [PaneId; 2]) {
    let fs = fake();
    for index in 0..count {
        fs.add_file(&format!("home/item_{index:04}.txt"), (index as u64) + 1);
    }
    let state = home_beside_dest(&fs);
    let opened = open_options_sized(cx, options_for(fs, state), px(1000.));
    let visual = VisualTestContext::from_window(opened.0, cx);
    visual.simulate_resize(size(px(1000.), px(600.)));
    visual.run_until_parked();
    cx.update_window(opened.0, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("window");
    cx.run_until_parked();
    cx.update_window(opened.0, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("window");
    drain_frames(cx, opened.0);
    // Warm up the first arrow press so one-time startup focus/layout settles before measuring.
    dispatch_key(cx, opened.0, "down");
    flush_frame(cx, opened.0);
    dispatch_key(cx, opened.0, "up");
    flush_frame(cx, opened.0);
    let panes = opened.1.read_with(cx, |view, _| view.panes());
    (opened.0, opened.1, [panes[0], panes[1]])
}

fn drain_frames(cx: &mut TestAppContext, window: AnyWindowHandle) {
    for _ in 0..30 {
        cx.executor().advance_clock(Duration::from_millis(16));
        let ran = cx
            .update_window(window, |_, window, cx| window.simulate_next_frame(cx))
            .expect("window");
        cx.run_until_parked();
        if ran == 0 {
            return;
        }
    }
    panic!("the window kept asking for frames");
}

fn dispatch_key(cx: &mut TestAppContext, window: AnyWindowHandle, key: &'static str) {
    cx.update_window(window, move |_, window, cx| {
        let keystroke = Keystroke::parse(key).expect("keystroke");
        assert!(window.dispatch_keystroke(keystroke, cx), "unhandled {key}");
    })
    .expect("window");
}

fn flush_frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(16));
    let _ = cx
        .update_window(window, |_, window, cx| window.simulate_next_frame(cx))
        .expect("window");
    cx.run_until_parked();
}

fn cursor_row(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> u64 {
    view.read_with(cx, |view, _| {
        view.browser.state().active_tab().view().cursor
    })
}

fn row_visible(cx: &mut TestAppContext, window: AnyWindowHandle, pane: PaneId, row: usize) -> bool {
    cx.update_window(window, |_, window, _| {
        window
            .within(("list", pane.get()))
            .try_find(("row", row))
            .is_some_and(|node| node.visible())
    })
    .expect("window")
}

#[gpui_kit::test]
fn arrow_keys_redraw_only_the_focused_pane_on_the_first_frame(cx: &mut TestAppContext) {
    let (window, view, [left, right]) = open_large_two_panes(cx, 500);
    let before = child_renders();

    dispatch_key(cx, window, "down");
    flush_frame(cx, window);

    let after = child_renders();
    let extra_frames = cx
        .update_window(window, |_, window, cx| window.simulate_next_frame(cx))
        .expect("window");
    assert_eq!(extra_frames, 0, "cursor move must not queue a second frame");
    assert_eq!(cursor_row(cx, &view), 1);
    assert_eq!(
        (
            after.title - before.title,
            after.panes[&right] - before.panes[&right],
            after.panes[&left] - before.panes[&left],
        ),
        (0, 0, 1),
        "only the focused pane redraws (title, right, left)"
    );
    assert!(
        row_visible(cx, window, left, 1),
        "new cursor row must already be painted on the first frame"
    );
}

#[gpui_kit::test]
fn rapid_arrow_navigation_through_large_folder_stays_pane_local_and_scrolls(
    cx: &mut TestAppContext,
) {
    let (window, view, [left, right]) = open_large_two_panes(cx, 1_000);
    let before = child_renders();

    for _ in 0..100 {
        dispatch_key(cx, window, "down");
        flush_frame(cx, window);
    }
    for _ in 0..50 {
        dispatch_key(cx, window, "up");
        flush_frame(cx, window);
    }

    let after = child_renders();
    assert_eq!(cursor_row(cx, &view), 50);
    assert_eq!(
        after.title - before.title,
        0,
        "150 rapid arrow moves must not re-render title bar"
    );
    assert_eq!(
        after.panes[&right] - before.panes[&right],
        0,
        "150 rapid arrow moves must not re-render sibling pane"
    );
    let left_renders = after.panes[&left] - before.panes[&left];
    assert!(
        (150..=152).contains(&left_renders),
        "150 rapid arrow moves should render only the focused pane once per move (got {left_renders})"
    );
    assert!(
        row_visible(cx, window, left, 50),
        "scrolled cursor row must be visible"
    );
    assert!(
        !row_visible(cx, window, left, 0),
        "viewport must have scrolled past row 0"
    );
}

#[gpui_kit::test]
fn shift_arrow_range_select_stays_pane_local_and_updates_selection_bar(cx: &mut TestAppContext) {
    let (window, view, [left, right]) = open_large_two_panes(cx, 200);
    let before = child_renders();

    for _ in 0..5 {
        dispatch_key(cx, window, "shift-down");
        flush_frame(cx, window);
    }

    let after = child_renders();
    let marked = view.read_with(cx, |view, _| {
        view.browser.state().active_tab().selection().marked()
    });
    assert_eq!(marked, vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(cursor_row(cx, &view), 5);
    assert_eq!(after.title - before.title, 0);
    assert_eq!(after.panes[&right] - before.panes[&right], 0);
    assert!(after.panes[&left] >= before.panes[&left] + 5);
    let has_bar = cx
        .update_window(window, |_, window, _| {
            window.try_find(("selection-bar", left.get())).is_some()
        })
        .expect("window");
    assert!(has_bar, "selection bar must appear on the first frame");
}

#[gpui_kit::test]
fn rapid_arrow_moves_with_many_marked_items_reuse_cached_totals(cx: &mut TestAppContext) {
    let (window, view, [left, right]) = open_large_two_panes(cx, 1_000);
    dispatch_key(cx, window, "ctrl-a");
    drain_frames(cx, window);

    let before = child_renders();
    let (before_computed, before_marked) = view.read_with(cx, |view, _| {
        let totals = view.totals.borrow();
        totals.counts()
    });

    for _ in 0..40 {
        dispatch_key(cx, window, "down");
        flush_frame(cx, window);
    }

    let after = child_renders();
    let (after_computed, after_marked) = view.read_with(cx, |view, _| {
        let totals = view.totals.borrow();
        totals.counts()
    });
    assert_eq!(cursor_row(cx, &view), 40);
    assert_eq!(after.title - before.title, 0);
    assert_eq!(after.panes[&right] - before.panes[&right], 0);
    assert_eq!(after.panes[&left] - before.panes[&left], 40);
    assert_eq!(
        after_computed, before_computed,
        "folder totals must stay cached"
    );
    assert_eq!(
        after_marked, before_marked,
        "marked totals must stay cached while selection is unchanged"
    );
}
