//! Regression tests for command-block anchors, Find focus and scanning, shell hook boundaries
//! and soft-wrapped text in the built-in terminal.

use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ClipboardItem, Entity, TestAppContext, px};
use navo_term::FakeHandle;

use super::blocks::{
    clipboard_text, open_drawer, open_drawer_with, osc_command_done, osc_command_running,
    osc_prompt_ready,
};
use crate::terminal::{TerminalDrawer, TerminalSession};

fn session_of(cx: &mut TestAppContext, drawer: &Entity<TerminalDrawer>) -> Entity<TerminalSession> {
    drawer.read_with(cx, |d, _| d.active_session().expect("session"))
}

fn type_bytes(cx: &mut TestAppContext, drawer: &Entity<TerminalDrawer>, bytes: &[u8]) {
    session_of(cx, drawer).update(cx, |s, _| s.send_bytes(bytes).expect("send"));
}

fn settle(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
}

type Opened = (AnyWindowHandle, Entity<TerminalDrawer>, FakeHandle);

/// Renders once and lets the debounced resize to the measured size happen before any output,
/// so no column reflow can land in the middle of a test.
fn sized(cx: &mut TestAppContext, opened: Opened) -> Opened {
    cx.update_window(opened.0, |_, window, cx| window.render_frame(cx))
        .unwrap();
    settle(cx);
    opened
}

fn open(cx: &mut TestAppContext, integrated: bool) -> Opened {
    let opened = open_drawer(cx, px(900.0), integrated);
    sized(cx, opened)
}

fn cols(cx: &mut TestAppContext, drawer: &Entity<TerminalDrawer>) -> usize {
    session_of(cx, drawer).read_with(cx, |s, _| s.grid_metrics().columns)
}

fn keys(cx: &mut TestAppContext, window: AnyWindowHandle, keystrokes: &str) {
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.simulate_keystrokes(window, keystrokes);
    cx.run_until_parked();
}

fn label_of(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    id: (&'static str, u64),
) -> Option<String> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(id)
            .and_then(|node| node.label().map(str::to_owned))
    })
    .unwrap()
}

fn find_count(cx: &mut TestAppContext, window: AnyWindowHandle) -> Option<String> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find("terminal-find-count")
            .and_then(|node| node.label().map(str::to_owned))
    })
    .unwrap()
}

fn has_mark(cx: &mut TestAppContext, window: AnyWindowHandle, id: u64) -> bool {
    label_of(cx, window, ("terminal-gutter-mark", id)).is_some()
}

fn run_block(handle: &FakeHandle, command: &str, tag: &str, lines: usize) {
    handle.emit(&osc_prompt_ready());
    handle.emit(format!("$ {command}\r\n").as_bytes());
    handle.emit(&osc_command_running(command));
    for n in 1..=lines {
        handle.emit(format!("{tag}-{n}\r\n").as_bytes());
    }
    handle.emit(&osc_command_done(0));
}

fn idle_prompt(handle: &FakeHandle) {
    handle.emit(&osc_prompt_ready());
    handle.emit(b"$ ");
}

#[gpui_kit::test]
fn paste_while_find_has_focus_goes_to_the_query_and_never_to_the_pty(cx: &mut TestAppContext) {
    let (window, _drawer, handle) = open(cx, false);
    handle.emit(b"needle in output\r\n");
    cx.run_until_parked();
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("needle\n".to_owned())));

    keys(cx, window, "ctrl-shift-f");
    keys(cx, window, "ctrl-shift-v");
    settle(cx);

    assert!(
        handle.written().is_empty(),
        "paste with Find focused must send zero bytes to the PTY, got {:?}",
        String::from_utf8_lossy(&handle.written())
    );
    assert_eq!(find_count(cx, window).as_deref(), Some("1 of 1"));
}

#[gpui_kit::test]
fn eviction_keeps_copy_output_on_its_own_command_and_clips_old_blocks(cx: &mut TestAppContext) {
    let opened = open_drawer_with(cx, px(900.0), true, 20);
    let (window, _drawer, handle) = sized(cx, opened);
    run_block(&handle, "one", "one", 20);
    run_block(&handle, "two", "two", 3);
    run_block(&handle, "three", "three", 15);
    idle_prompt(&handle);
    cx.run_until_parked();

    keys(cx, window, "ctrl-up");
    keys(cx, window, "ctrl-up");
    keys(cx, window, "ctrl-shift-o");
    settle(cx);
    assert_eq!(clipboard_text(cx).as_deref(), Some("two-1\ntwo-2\ntwo-3"));

    keys(cx, window, "ctrl-up");
    keys(cx, window, "ctrl-shift-o");
    settle(cx);
    let clipped = clipboard_text(cx).expect("partly evicted output");
    assert!(clipped.ends_with("one-20"), "{clipped:?}");
    assert!(!clipped.contains("two"), "{clipped:?}");

    run_block(&handle, "four", "four", 30);
    idle_prompt(&handle);
    cx.run_until_parked();
    keys(cx, window, "ctrl-up ctrl-up ctrl-up ctrl-up ctrl-up");
    keys(cx, window, "ctrl-shift-o");
    settle(cx);
    let oldest = clipboard_text(cx).expect("oldest retained output");
    assert!(
        !oldest.contains("one-"),
        "evicted block must drop: {oldest:?}"
    );
}

#[gpui_kit::test]
fn scrollback_clear_drops_stale_blocks(cx: &mut TestAppContext) {
    let (window, _drawer, handle) = open(cx, true);
    run_block(&handle, "old", "old", 30);
    handle.emit(b"\x1b[H\x1b[2J\x1b[3J");
    run_block(&handle, "new", "new", 2);
    idle_prompt(&handle);
    cx.run_until_parked();

    assert!(
        !has_mark(cx, window, 1),
        "cleared block must not stay marked"
    );
    keys(cx, window, "ctrl-up ctrl-up ctrl-up");
    keys(cx, window, "ctrl-shift-o");
    settle(cx);
    assert_eq!(clipboard_text(cx).as_deref(), Some("new-1\nnew-2"));
}

#[gpui_kit::test]
fn column_reflow_invalidates_blocks(cx: &mut TestAppContext) {
    let (window, drawer, handle) = open(cx, true);
    run_block(&handle, "wide", "wide", 2);
    idle_prompt(&handle);
    cx.run_until_parked();
    assert!(has_mark(cx, window, 1));

    session_of(cx, &drawer).update(cx, |s, cx| {
        s.resize(30, 12).expect("resize");
        cx.notify();
    });
    cx.run_until_parked();
    assert!(!has_mark(cx, window, 1), "reflow must invalidate anchors");
}

#[gpui_kit::test]
fn alternate_screen_hides_marks_and_passes_ctrl_up_to_the_pty(cx: &mut TestAppContext) {
    let (window, _drawer, handle) = open(cx, true);
    run_block(&handle, "vim", "line", 2);
    idle_prompt(&handle);
    handle.emit(b"\x1b[?1049h\x1b[Hfull screen app");
    cx.run_until_parked();

    assert!(
        !has_mark(cx, window, 1),
        "marks must hide on the alt screen"
    );
    keys(cx, window, "ctrl-up ctrl-down");
    assert_eq!(handle.written(), b"\x1b[1;5A\x1b[1;5B");
}

#[gpui_kit::test]
fn ctrl_up_reaches_the_pty_without_prompt_marks(cx: &mut TestAppContext) {
    let (window, _drawer, handle) = open(cx, false);
    keys(cx, window, "ctrl-up");
    assert_eq!(handle.written(), b"\x1b[1;5A");
}

#[gpui_kit::test]
fn find_counter_says_when_matches_are_capped(cx: &mut TestAppContext) {
    let (window, _drawer, handle) = open(cx, false);
    handle.emit("xxxxxxxx\r\n".repeat(7_000).as_bytes());
    cx.run_until_parked();
    keys(cx, window, "ctrl-shift-f");
    keys(cx, window, "x");
    settle(cx);
    assert_eq!(find_count(cx, window).as_deref(), Some("1 of 50,000+"));
}

#[gpui_kit::test]
fn find_matches_across_a_soft_wrapped_row_and_combining_marks(cx: &mut TestAppContext) {
    let (window, drawer, handle) = open(cx, false);
    let mut line = "a".repeat(cols(cx, &drawer) - 3);
    line.push_str("needle\r\ncafe\u{301}\r\n");
    handle.emit(line.as_bytes());
    cx.run_until_parked();
    keys(cx, window, "ctrl-shift-f");
    keys(cx, window, "n e e d l e");
    settle(cx);
    assert_eq!(find_count(cx, window).as_deref(), Some("1 of 1"));

    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("cafe\u{301}".to_owned())));
    keys(cx, window, "ctrl-a");
    keys(cx, window, "ctrl-v");
    settle(cx);
    assert_eq!(find_count(cx, window).as_deref(), Some("1 of 1"));
}

#[gpui_kit::test]
fn copy_output_keeps_combining_marks(cx: &mut TestAppContext) {
    let (window, _drawer, handle) = open(cx, true);
    handle.emit(&osc_prompt_ready());
    handle.emit(b"$ menu\r\n");
    handle.emit(&osc_command_running("menu"));
    handle.emit("cafe\u{301}\r\n".as_bytes());
    handle.emit(&osc_command_done(0));
    idle_prompt(&handle);
    cx.run_until_parked();
    keys(cx, window, "ctrl-shift-o");
    settle(cx);
    assert_eq!(clipboard_text(cx).as_deref(), Some("cafe\u{301}"));
}

#[gpui_kit::test]
fn copy_command_copies_a_command_longer_than_256_bytes(cx: &mut TestAppContext) {
    let (window, _drawer, handle) = open(cx, true);
    let command = format!("echo {}", "b".repeat(400));
    run_block(&handle, &command, "out", 1);
    idle_prompt(&handle);
    cx.run_until_parked();
    keys(cx, window, "ctrl-up");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(("terminal-block-copy-command", 1u64), cx);
    })
    .unwrap();
    settle(cx);
    assert_eq!(clipboard_text(cx), Some(command));
}

/// The shipped Bash/Zsh/Fish hooks of the first release emit only `133;A`.
#[gpui_kit::test]
fn a_failed_command_with_only_prompt_marks_is_not_shown_as_success(cx: &mut TestAppContext) {
    let (window, drawer, handle) = open(cx, true);
    idle_prompt(&handle);
    type_bytes(cx, &drawer, b"false\r");
    handle.emit(b"false\r\n");
    idle_prompt(&handle);
    cx.run_until_parked();

    let label = label_of(cx, window, ("terminal-gutter-mark", 1)).expect("mark");
    assert_ne!(
        label,
        navo_l10n::tr("terminal-mark-ok"),
        "status is unknown"
    );
}

#[gpui_kit::test]
fn empty_enter_creates_no_command_block(cx: &mut TestAppContext) {
    let (window, drawer, handle) = open(cx, true);
    idle_prompt(&handle);
    type_bytes(cx, &drawer, b"\r");
    handle.emit(b"\r\n");
    handle.emit(&osc_command_done(1));
    idle_prompt(&handle);
    cx.run_until_parked();

    assert_eq!(
        label_of(cx, window, ("terminal-gutter-mark", 1)),
        Some(navo_l10n::tr("terminal-mark-idle")),
        "an empty Enter is not a command"
    );
}

#[gpui_kit::test]
fn wrapped_command_echo_is_not_part_of_its_output(cx: &mut TestAppContext) {
    let (window, drawer, handle) = open(cx, true);
    let command = format!("echo {}", "w".repeat(cols(cx, &drawer) + 40));
    idle_prompt(&handle);
    type_bytes(cx, &drawer, command.as_bytes());
    handle.emit(command.as_bytes());
    cx.run_until_parked();
    type_bytes(cx, &drawer, b"\r");
    handle.emit(b"\r\nresult\r\n");
    idle_prompt(&handle);
    cx.run_until_parked();
    keys(cx, window, "ctrl-shift-o");
    settle(cx);
    assert_eq!(clipboard_text(cx).as_deref(), Some("result"));
}

#[gpui_kit::test]
fn find_rescans_after_a_reflow(cx: &mut TestAppContext) {
    let (window, drawer, handle) = open(cx, false);
    handle.emit(b"needle in output\r\n");
    cx.run_until_parked();
    keys(cx, window, "ctrl-shift-f");
    keys(cx, window, "n e e d l e");
    settle(cx);
    assert_eq!(find_count(cx, window).as_deref(), Some("1 of 1"));

    session_of(cx, &drawer).update(cx, |s, cx| {
        s.resize(30, 12).expect("resize");
        cx.notify();
    });
    settle(cx);
    assert_eq!(find_count(cx, window).as_deref(), Some("1 of 1"));
}
