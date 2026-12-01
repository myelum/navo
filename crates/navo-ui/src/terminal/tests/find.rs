//! Headless tests for NV13i: Find in terminal scrollback across a 10,000-line ring, match counter
//! (`"1 of 2"` -> `F3` -> `"2 of 2"`), case (`Alt+C`) and regex (`Alt+R`) toggles, inline error
//! on invalid regex without panicking, ruler find-hit ticks, and `Esc` closing without sending
//! `0x1b` to the PTY.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, Role, SharedString, TestAppContext,
    WindowBounds, WindowOptions, px, size,
};
use navo_term::{FakeBackend, FakeHandle, Session, ShellKind, ShellSpec, Sink, Size};

use crate::terminal::{
    SessionSpawner, SpawnOptions, TerminalDrawer, TerminalDrawerConfig, spawn_default_session,
};
use crate::tokens::{self, Mode};

fn bash_shell() -> ShellSpec {
    ShellSpec {
        kind: ShellKind::Bash,
        program: PathBuf::from("/bin/bash"),
        args: Vec::new(),
        label: String::from("bash"),
    }
}

fn open_find_drawer(
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<TerminalDrawer>, FakeHandle) {
    let handles: Arc<Mutex<Vec<FakeHandle>>> = Arc::new(Mutex::new(Vec::new()));
    let capture = Arc::clone(&handles);
    let spawner: SessionSpawner = Rc::new(move |_spec, _cwd, _size, sink: Arc<dyn Sink>| {
        let (backend, handle) = FakeBackend::new(sink);
        capture.lock().unwrap().push(handle);
        Ok(Session::with_backend(Box::new(backend)))
    });
    let mut drawer_slot = None;
    let cwd = PathBuf::from("/workspace");
    let detected = vec![bash_shell()];

    let window = cx.update(|cx| {
        gpui_kit::init(cx);
        tokens::apply(Mode::Light, cx);
        crate::window_view::bind_app_keys(cx);
        let options = SpawnOptions {
            cwd: cwd.clone(),
            size: Size { cols: 80, rows: 20 },
            scrollback: navo_term::grid::DEFAULT_SCROLLBACK,
            spawner: Rc::clone(&spawner),
        };
        let initial = spawn_default_session("", &detected, &options, cx);
        let window_opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(900.0), px(420.0)),
            })),
            ..Default::default()
        };
        cx.open_window(window_opts, |window, cx| {
            let cwd_for_new = cwd.clone();
            let config = TerminalDrawerConfig {
                initial_session: initial,
                detected_shells: detected,
                configured_shell: SharedString::default(),
                scrollback: navo_term::grid::DEFAULT_SCROLLBACK,
                spawner: Rc::clone(&spawner),
                cwd_provider: Rc::new(move |_| cwd_for_new.clone()),
                sync_target: Some(cwd),
                on_hide: Rc::new(|_, _| {}),
                on_empty: Rc::new(|_, _| {}),
            };
            let drawer = cx.new(|cx| TerminalDrawer::with_config(config, cx));
            let focus = drawer.read(cx).focus_handle();
            window.focus(&focus, cx);
            drawer_slot = Some(drawer.clone());
            drawer
        })
        .expect("open drawer window")
    });
    let handle = handles.lock().unwrap().remove(0);
    (window.into(), drawer_slot.expect("drawer"), handle)
}

fn find_count_label(cx: &mut TestAppContext, window: AnyWindowHandle) -> Option<String> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find("terminal-find-count")
            .and_then(|node| node.label().map(str::to_owned))
    })
    .unwrap()
}

#[gpui_kit::test]
fn find_in_10000_line_ring_reports_1_of_2_and_f3_moves_to_2_of_2(cx: &mut TestAppContext) {
    let (window, drawer, handle) = open_find_drawer(cx);

    // Fill a 10,000-line scrollback ring with exactly two "FAILED" lines far apart.
    let mut payload = String::with_capacity(220_000);
    for i in 0..10_000 {
        if i == 100 {
            payload.push_str("step 100: test alpha FAILED\r\n");
        } else if i == 9_500 {
            payload.push_str("step 9500: test beta FAILED\r\n");
        } else {
            payload.push_str("ok line\r\n");
        }
    }
    handle.emit(payload.as_bytes());
    cx.run_until_parked();

    // Open find bar via Ctrl+Shift+F and type "FAILED".
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.simulate_keystrokes(window, "ctrl-shift-f");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-find-bar").is_some(),
            "Ctrl+Shift+F must open the terminal find bar"
        );
    })
    .unwrap();

    cx.simulate_keystrokes(window, "F A I L E D");
    cx.run_until_parked();
    assert_eq!(
        find_count_label(cx, window).as_deref(),
        Some("1 of 2"),
        "searching FAILED across 10,000-line ring must report 1 of 2"
    );

    // Viewport must have scrolled up into scrollback to show match 1; ruler has find ticks.
    let session = drawer.read_with(cx, |d, _| d.active_session().expect("session"));
    let offset_first = session.read_with(cx, |s, _| s.snapshot().display_offset);
    assert!(
        offset_first > 0,
        "finding match near line 100 must scroll up into scrollback (offset={offset_first})"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(("terminal-ruler-tick", 0usize)).is_some(),
            "find matches must render ticks on the 10 px ruler"
        );
    })
    .unwrap();

    // F3 advances from "1 of 2" to "2 of 2"; Shift+F3 steps back to "1 of 2".
    cx.simulate_keystrokes(window, "f3");
    cx.run_until_parked();
    assert_eq!(
        find_count_label(cx, window).as_deref(),
        Some("2 of 2"),
        "F3 must advance from 1 of 2 to 2 of 2"
    );

    let offset_second = session.read_with(cx, |s, _| s.snapshot().display_offset);
    assert!(
        offset_second < offset_first,
        "match 2 near line 9500 must scroll closer to bottom than match 1 ({offset_second} < {offset_first})"
    );

    cx.simulate_keystrokes(window, "shift-f3");
    cx.run_until_parked();
    assert_eq!(find_count_label(cx, window).as_deref(), Some("1 of 2"));

    // Case-sensitive toggle (Alt+C) distinguishes "failed" from "FAILED".
    cx.simulate_keystrokes(window, "ctrl-a");
    cx.simulate_keystrokes(window, "f a i l e d");
    cx.run_until_parked();
    assert_eq!(find_count_label(cx, window).as_deref(), Some("1 of 2"));

    cx.simulate_keystrokes(window, "alt-c");
    cx.run_until_parked();
    assert_eq!(
        find_count_label(cx, window).as_deref(),
        Some("No matches"),
        "Alt+C case-sensitive search for lowercase 'failed' must report No matches"
    );
}

#[gpui_kit::test]
fn invalid_regex_shows_inline_error_without_panicking(cx: &mut TestAppContext) {
    let (window, _drawer, handle) = open_find_drawer(cx);
    handle.emit(b"error 42 happened\r\nwarning 7\r\n");
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.simulate_keystrokes(window, "ctrl-shift-f");
    cx.run_until_parked();
    cx.simulate_keystrokes(window, "alt-r");
    cx.run_until_parked();
    cx.simulate_keystrokes(window, "[ u n c l o s e d");
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let err = window
            .try_find("terminal-find-error")
            .expect("invalid regex must show an inline Fluent error without panicking");
        assert_eq!(err.role(), Some(Role::Status));
        assert!(
            err.label().is_some_and(|text| !text.is_empty()),
            "inline regex error must have non-empty copy"
        );
    })
    .unwrap();

    // Replacing with a valid regex clears the error and reports matches.
    cx.simulate_keystrokes(window, "ctrl-a");
    cx.simulate_keystrokes(window, "e r r o r space [ 0 - 9 ] +");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-find-error").is_none(),
            "valid regex must clear the inline error"
        );
    })
    .unwrap();
    assert_eq!(find_count_label(cx, window).as_deref(), Some("1 of 1"));
}

#[gpui_kit::test]
fn escape_closes_find_bar_without_sending_0x1b_to_pty(cx: &mut TestAppContext) {
    let (window, _drawer, handle) = open_find_drawer(cx);
    handle.emit(b"alpha beta gamma\r\n");
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.simulate_keystrokes(window, "ctrl-shift-f");
    cx.run_until_parked();
    cx.simulate_keystrokes(window, "a l p h a");
    cx.run_until_parked();

    // Press Esc while find bar is open -> closes bar and sends ZERO bytes to PTY.
    cx.simulate_keystrokes(window, "escape");
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-find-bar").is_none(),
            "Esc must close the find bar"
        );
    })
    .unwrap();
    assert!(
        handle.written().is_empty(),
        "Esc closing the find bar must NEVER send 0x1b to the PTY, got {:?}",
        handle.written()
    );

    // Now that the find bar is closed, Esc reaches the shell PTY as 0x1b.
    cx.simulate_keystrokes(window, "escape");
    cx.run_until_parked();
    assert_eq!(
        handle.written(),
        b"\x1b",
        "Esc with find bar closed must reach the PTY normally"
    );
}
