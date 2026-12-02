use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use crate::window_view::NavoWindow;
use crate::window_view::tests::{press, settle};
use crate::window_view::viewer::map::tests::SAMPLE;
use crate::window_view::viewer::tests::{map_rich, redraw, text_of};

type Rig = (AnyWindowHandle, Entity<NavoWindow>);

pub(super) fn keys(cx: &mut TestAppContext, (window, view): &Rig, keys: &[&str]) {
    for key in keys {
        press(cx, *window, view, key);
    }
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx, view);
        redraw(cx, *window);
    }
}

pub(super) fn hints(cx: &mut TestAppContext, window: AnyWindowHandle) -> String {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let bar = window.within("fkeys");
        (0usize..24)
            .filter_map(|at| Some(bar.try_find(("fkey", at))?.label()?.to_owned()))
            .collect::<Vec<_>>()
            .join(" | ")
    })
    .expect("window")
}

pub(super) fn is_on(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    id: (&'static str, usize),
) -> bool {
    cx.update_window(window, |_, window, _| {
        window.find(id).selected() == Some(true)
    })
    .expect("window")
}

#[gpui_kit::test]
fn the_map_view_takes_the_same_keys(cx: &mut TestAppContext) {
    let (window, view) = map_rich::open_in(cx, SAMPLE, (None, Some(map_rich::preset(1))));
    let rig = (window, view);
    keys(cx, &rig, &["tab"]);
    assert!(hints(cx, window).contains("Region"));
    keys(cx, &rig, &["right"]);
    assert!(text_of(cx, window, "map-inspector-name").starts_with('.'));
    keys(cx, &rig, &["alt-z"]);
    assert!(is_on(cx, window, ("space-scale", 1)));
}
