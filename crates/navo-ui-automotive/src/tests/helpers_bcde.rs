//! Shared headless GPUI test helpers for `P3b`–`P3e` automotive viewer tests.

use std::time::Duration;

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
use navo_ui::test_support::{
    Log, Setup, fake_with, hooks, press, press_only, redraw, settle, window_with,
};
use navo_ui::window_view::{Kinds, NavoWindow};

use crate::register;

/// Opens `name` in a headless `NavoWindow` with all registered automotive kinds enabled.
pub(crate) fn open_named(
    cx: &mut TestAppContext,
    name: &str,
    setup: Setup,
) -> (AnyWindowHandle, Entity<NavoWindow>) {
    let len = setup.len.unwrap_or(setup.bytes.len() as u64);
    let files = hooks(setup, &Log::default());
    let kinds = register(Kinds::builtin(), true);
    let (window, view) = window_with(cx, fake_with(name, len), files, kinds);
    press(cx, window, &view, "down");
    press_only(cx, window, "f3");
    settle(cx, &view);
    redraw(cx, window);
    (window, view)
}

/// Advances the test clock and settles background work and frames so async loads and drawers finish.
pub(crate) fn rest(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<NavoWindow>) {
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx, view);
        redraw(cx, window);
    }
}
