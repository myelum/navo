use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, TestAppContext, VisualTestContext, px, size,
};
use navo_core::{AppState, Location, ProviderPath};
use navo_term::{FakeBackend, FakeHandle, Session, ShellKind, ShellSpec};

use crate::settings::{Change, Field, Value, Values};
use crate::terminal::{SessionSpawner, TerminalPlacement, popout_background};
use crate::tokens::{Mode, Theme};
use crate::window_view::NavoWindow;

struct SpawnLog {
    handles: Mutex<Vec<FakeHandle>>,
    cwds: Mutex<Vec<PathBuf>>,
    replies: Mutex<Vec<u8>>,
}

fn recording_spawner() -> (SessionSpawner, Arc<SpawnLog>) {
    let log = Arc::new(SpawnLog {
        handles: Mutex::new(Vec::new()),
        cwds: Mutex::new(Vec::new()),
        replies: Mutex::new(Vec::new()),
    });
    let capture = Arc::clone(&log);
    let spawner: SessionSpawner = Rc::new(move |_spec, cwd, _size, sink| {
        let reply_log = Arc::clone(&capture);
        sink.attach_reply(Arc::new(move |bytes| {
            reply_log.replies.lock().unwrap().extend_from_slice(bytes);
        }));
        let (backend, handle) = FakeBackend::new(sink);
        capture.handles.lock().unwrap().push(handle);
        capture.cwds.lock().unwrap().push(cwd.to_path_buf());
        Ok(Session::with_backend(Box::new(backend)))
    });
    (spawner, log)
}

fn bash_shell() -> ShellSpec {
    ShellSpec {
        kind: ShellKind::Bash,
        program: PathBuf::from("/bin/bash"),
        args: Vec::new(),
        label: String::from("Bash"),
    }
}

fn wire_stateful_save(options: &mut crate::window_view::StartOptions) {
    let live = Arc::new(Mutex::new(options.settings.values.clone()));
    options.settings.save = Arc::new(move |changes| {
        let mut values = live.lock().unwrap();
        *values = changes
            .iter()
            .fold(values.clone(), |all, one| all.with(one));
        crate::window_view::SaveReport::saved(values.clone())
    });
}

fn open_navo_with_terminal(
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<NavoWindow>, Arc<SpawnLog>) {
    let fs = crate::window_view::tests::fake();
    let mut options = crate::window_view::tests::options_for(
        fs,
        crate::window_view::tests::two_panes(&crate::window_view::tests::fake()),
    );
    options.settings.values = Values::default().with(&Change {
        field: Field::ModuleTerminal,
        value: Value::Flag(true),
    });
    wire_stateful_save(&mut options);
    let (window, view) = crate::window_view::tests::open_options(cx, options);
    crate::window_view::tests::settle(cx, &view);

    let (spawner, log) = recording_spawner();
    view.update(cx, |view, _| {
        view.set_terminal_detected_shells(vec![bash_shell()]);
        view.set_terminal_session_spawner(spawner);
    });
    (window, view, log)
}

fn render(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("render window");
}

fn popout_window(cx: &TestAppContext, main: AnyWindowHandle) -> Option<AnyWindowHandle> {
    cx.windows().into_iter().find(|&w| w != main)
}

fn assert_same_session(
    cx: &TestAppContext,
    view: &Entity<NavoWindow>,
    log: &SpawnLog,
    expected_placement: TerminalPlacement,
    session_id: u64,
    expected_row: &str,
) {
    assert_eq!(
        view.read_with(cx, |v, _| v.terminal_placement()),
        expected_placement
    );
    assert_eq!(
        view.read_with(cx, |v, cx| v.terminal_active_session_id(cx)),
        Some(session_id),
        "moving to {expected_placement:?} must preserve the exact same session entity"
    );
    assert!(
        view.read_with(cx, |v, cx| v.terminal_active_visible_text(cx))
            .contains(expected_row),
        "rows must remain intact in {expected_placement:?}"
    );
    assert_eq!(
        log.handles.lock().unwrap().len(),
        1,
        "moving to {expected_placement:?} must not spawn a new backend"
    );
}

#[gpui_kit::test]
fn moving_live_session_through_drawer_side_window_and_back_keeps_same_backend_and_rows(
    cx: &mut TestAppContext,
) {
    let (window, view, log) = open_navo_with_terminal(cx);

    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-`");
    render(cx, window);
    assert!(view.read_with(cx, |v, _| v.is_terminal_open()));
    let session_id = view
        .read_with(cx, |v, cx| v.terminal_active_session_id(cx))
        .expect("initial session id");
    let handle = log.handles.lock().unwrap()[0].clone();
    handle.emit(b"NV13J-SENTINEL-ROW-1\r\nNV13J-SENTINEL-ROW-2\r\n");
    cx.run_until_parked();
    render(cx, window);
    assert_same_session(
        cx,
        &view,
        &log,
        TerminalPlacement::Drawer,
        session_id,
        "NV13J-SENTINEL-ROW-1",
    );

    // 1. Drawer -> Side via Ctrl+Shift+M
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);
    assert_same_session(
        cx,
        &view,
        &log,
        TerminalPlacement::Side,
        session_id,
        "NV13J-SENTINEL-ROW-2",
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("terminal-side-split").is_some());
    })
    .unwrap();

    // 2. Side -> Window via Ctrl+Shift+M
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);
    let popout =
        popout_window(cx, window).expect("Ctrl+Shift+M from side must open pop-out window");
    cx.update_window(popout, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("terminal-popout-window").is_some());
        assert!(window.try_find("terminal-dock-back").is_some());
    })
    .unwrap();
    assert_same_session(
        cx,
        &view,
        &log,
        TerminalPlacement::Window,
        session_id,
        "NV13J-SENTINEL-ROW-1",
    );

    // Typing in pop-out window reaches the EXACT same fake backend.
    cx.simulate_keystrokes(popout, "x");
    cx.run_until_parked();
    assert!(handle.written().contains(&b'x'));

    // 3. Window -> Drawer via Ctrl+Shift+M
    cx.simulate_keystrokes(popout, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);
    assert!(popout_window(cx, window).is_none());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("terminal-drawer-split").is_some());
    })
    .unwrap();
    assert_same_session(
        cx,
        &view,
        &log,
        TerminalPlacement::Drawer,
        session_id,
        "NV13J-SENTINEL-ROW-2",
    );
    assert!(!handle.is_dropped());
}

#[gpui_kit::test]
fn closing_popout_window_docks_back_to_drawer_without_killing_session(cx: &mut TestAppContext) {
    let (window, view, log) = open_navo_with_terminal(cx);

    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-`");
    render(cx, window);

    let session_id = view
        .read_with(cx, |v, cx| v.terminal_active_session_id(cx))
        .expect("initial session id");
    let handle = log.handles.lock().unwrap()[0].clone();
    handle.emit(b"ALIVE-AFTER-CLOSE\r\n");
    cx.run_until_parked();

    // Drawer -> Side -> Window
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);

    let popout = popout_window(cx, window).expect("pop-out window must be open");
    render(cx, popout);

    // Simulate OS window close (X button) on pop-out window
    let closed = VisualTestContext::from_window(popout, cx).simulate_close();
    assert!(closed, "pop-out window must allow closing");
    cx.run_until_parked();
    render(cx, window);

    assert!(
        view.read_with(cx, |v, _| v.is_terminal_open()),
        "closing pop-out window must dock back to an open drawer"
    );
    assert_eq!(
        view.read_with(cx, |v, _| v.terminal_placement()),
        TerminalPlacement::Drawer
    );
    assert_eq!(
        view.read_with(cx, |v, cx| v.terminal_active_session_id(cx)),
        Some(session_id),
        "closing pop-out window must preserve the exact same session entity"
    );
    assert!(
        view.read_with(cx, |v, cx| v.terminal_active_visible_text(cx))
            .contains("ALIVE-AFTER-CLOSE"),
        "scrollback rows must survive pop-out window close"
    );
    assert!(
        !handle.is_dropped(),
        "closing pop-out window must NOT kill the live session backend"
    );
    assert_eq!(
        log.handles.lock().unwrap().len(),
        1,
        "closing pop-out window must keep the original backend"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-drawer-split").is_some(),
            "docked terminal must appear in the bottom drawer"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn side_panel_stacks_under_active_pane_below_760px(cx: &mut TestAppContext) {
    let fs = crate::window_view::tests::fake();
    let folder = Location::local(ProviderPath::from_text(r"C:\Projects\navo")).expect("local");
    let mut options = crate::window_view::tests::options_for(fs, AppState::new(folder));
    options.settings.values = Values::default().with(&Change {
        field: Field::ModuleTerminal,
        value: Value::Flag(true),
    });
    let (window, view) = crate::window_view::tests::open_options(cx, options);
    crate::window_view::tests::settle(cx, &view);

    let (spawner, _log) = recording_spawner();
    view.update(cx, |view, _| {
        view.set_terminal_detected_shells(vec![bash_shell()]);
        view.set_terminal_session_spawner(spawner);
    });

    // Resize main window below 760 px width, open terminal, switch to Side placement.
    cx.simulate_window_resize(window, size(px(680.0), px(640.0)));
    cx.run_until_parked();
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-`");
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();

    assert_eq!(
        view.read_with(cx, |v, _| v.terminal_placement()),
        TerminalPlacement::Side
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-drawer-split").is_some(),
            "below 760px width, Side placement must stack under the active pane"
        );
        assert!(
            window.try_find("terminal-side-split").is_none(),
            "below 760px width, horizontal side splitter must not be used"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn clicking_placement_switcher_and_dock_back_moves_same_session(cx: &mut TestAppContext) {
    let (window, view, log) = open_navo_with_terminal(cx);
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-`");
    render(cx, window);

    let session_id = view
        .read_with(cx, |v, cx| v.terminal_active_session_id(cx))
        .expect("initial session id");

    // Click Side placement radio button in header
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("terminal-place-side", cx);
    })
    .unwrap();
    cx.run_until_parked();
    render(cx, window);
    assert_eq!(
        view.read_with(cx, |v, _| v.terminal_placement()),
        TerminalPlacement::Side
    );

    // Click Window placement radio button in header
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("terminal-place-window", cx);
    })
    .unwrap();
    cx.run_until_parked();
    render(cx, window);
    assert_eq!(
        view.read_with(cx, |v, _| v.terminal_placement()),
        TerminalPlacement::Window
    );
    let popout = popout_window(cx, window).expect("pop-out window must open on button click");

    // Click Dock back in the pop-out window
    cx.update_window(popout, |_, window, cx| {
        window.render_frame(cx);
        window.click("terminal-dock-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    render(cx, window);

    assert!(
        popout_window(cx, window).is_none(),
        "Dock back must close pop-out window"
    );
    assert_eq!(
        view.read_with(cx, |v, _| v.terminal_placement()),
        TerminalPlacement::Drawer
    );
    assert_eq!(
        view.read_with(cx, |v, cx| v.terminal_active_session_id(cx)),
        Some(session_id)
    );
    assert_eq!(log.handles.lock().unwrap().len(), 1);
}

#[test]
fn popout_background_scales_alpha_only_below_100_and_never_in_high_contrast() {
    let base = Theme::new(Mode::Dark).terminal.background;
    assert_eq!(popout_background(base, 100, false).a, base.a);
    assert!((popout_background(base, 75, false).a - 0.75).abs() < 0.01);
    assert_eq!(popout_background(base, 75, true).a, base.a);
}

fn open_navo_with_values(
    cx: &mut TestAppContext,
    values: Values,
) -> (AnyWindowHandle, Entity<NavoWindow>, Arc<SpawnLog>) {
    let fs = crate::window_view::tests::fake();
    let folder = Location::local(ProviderPath::from_text("/tmp/navo-pane-folder")).expect("local");
    let mut options = crate::window_view::tests::options_for(fs, AppState::new(folder));
    options.settings.values = values.with(&Change {
        field: Field::ModuleTerminal,
        value: Value::Flag(true),
    });
    wire_stateful_save(&mut options);
    let (window, view) = crate::window_view::tests::open_options(cx, options);
    crate::window_view::tests::settle(cx, &view);

    let (spawner, log) = recording_spawner();
    view.update(cx, |view, _| {
        view.set_terminal_detected_shells(vec![bash_shell()]);
        view.set_terminal_session_spawner(spawner);
    });
    (window, view, log)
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
fn start_in_home_spawns_initial_and_new_sessions_in_home_folder(cx: &mut TestAppContext) {
    let expected_home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .expect("test environment must define HOME or USERPROFILE");
    let values = Values::default().with(&Change {
        field: Field::TerminalStartIn,
        value: Value::Pick(1),
    });
    let (window, _view, log) = open_navo_with_values(cx, values);

    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-`");
    cx.run_until_parked();
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-shift-t");
    cx.run_until_parked();
    render(cx, window);

    let cwds = log.cwds.lock().unwrap().clone();
    assert_eq!(cwds.len(), 2, "expected initial + Ctrl+Shift+T session");
    assert_eq!(
        cwds[0], expected_home,
        "initial session must start in user home folder when terminal.start-in = home"
    );
    assert_eq!(
        cwds[1], expected_home,
        "new session must start in user home folder when terminal.start-in = home"
    );
}

#[gpui_kit::test]
fn scrollback_setting_applies_to_initial_and_subsequent_sessions(cx: &mut TestAppContext) {
    let values = Values::default().with(&Change {
        field: Field::TerminalScrollback,
        value: Value::Number(120),
    });
    let (window, view, log) = open_navo_with_values(cx, values);

    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-`");
    cx.run_until_parked();
    render(cx, window);

    let first = log.handles.lock().unwrap()[0].clone();
    let mut payload = String::new();
    for i in 0..260 {
        payload.push_str(&format!("line-{i}\r\n"));
    }
    first.emit(payload.as_bytes());
    cx.run_until_parked();
    let history_1 = view
        .read_with(cx, |v, cx| v.terminal_active_history_len(cx))
        .expect("history len");
    assert_eq!(
        history_1, 120,
        "initial session scrollback must respect terminal.scrollback=120"
    );

    // Update scrollback live to 250 and spawn a second session.
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.apply_test_setting(
                Change {
                    field: Field::TerminalScrollback,
                    value: Value::Number(250),
                },
                window,
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();

    cx.simulate_keystrokes(window, "ctrl-shift-t");
    cx.run_until_parked();
    render(cx, window);
    let second = log.handles.lock().unwrap()[1].clone();
    let mut payload2 = String::new();
    for i in 0..400 {
        payload2.push_str(&format!("second-{i}\r\n"));
    }
    second.emit(payload2.as_bytes());
    cx.run_until_parked();
    let history_2 = view
        .read_with(cx, |v, cx| v.terminal_active_history_len(cx))
        .expect("history len 2");
    assert_eq!(
        history_2, 250,
        "new session scrollback must respect updated terminal.scrollback=250"
    );
}

#[gpui_kit::test]
fn changing_side_width_updates_side_splitter_live_and_preserves_width_on_resize(
    cx: &mut TestAppContext,
) {
    let (window, view, _log) = open_navo_with_terminal(cx);
    cx.simulate_window_resize(window, size(px(1280.0), px(720.0)));
    cx.run_until_parked();
    render(cx, window);

    cx.simulate_keystrokes(window, "ctrl-`");
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);
    assert_eq!(
        view.read_with(cx, |v, _| v.terminal_placement()),
        TerminalPlacement::Side
    );

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.apply_test_setting(
                Change {
                    field: Field::TerminalSideWidth,
                    value: Value::Number(600),
                },
                window,
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();
    render(cx, window);

    let expected_1280 = 1.0 - (600.0 / 1280.0);
    let ratio_1280 = view.read_with(cx, |v, cx| v.terminal_side_splitter_ratio(cx));
    assert!(
        (ratio_1280 - expected_1280).abs() < 0.015,
        "live terminal.side-width=600 must update side splitter ratio (got {ratio_1280}, expected ~{expected_1280})"
    );

    cx.simulate_window_resize(window, size(px(1600.0), px(720.0)));
    cx.run_until_parked();
    render(cx, window);

    let expected_1600 = 1.0 - (600.0 / 1600.0);
    let ratio_1600 = view.read_with(cx, |v, cx| v.terminal_side_splitter_ratio(cx));
    assert!(
        (ratio_1600 - expected_1600).abs() < 0.015,
        "resizing main window to 1600px must preserve saved 600px side width (got {ratio_1600}, expected ~{expected_1600})"
    );
}

#[gpui_kit::test]
fn scrollback_find_survives_popout_dock_back_and_placement_dismisses_popups(
    cx: &mut TestAppContext,
) {
    let (window, view, log) = open_navo_with_terminal(cx);
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-`");
    render(cx, window);

    let handle = log.handles.lock().unwrap()[0].clone();
    handle.emit(b"ALPHA-ONE\r\nBETA-TWO\r\nBETA-THREE\r\n");
    cx.run_until_parked();

    // Open shell picker via click, verify it is open, then move Drawer -> Side; popup must dismiss.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("terminal-shell-picker", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-shell-picker-menu").is_some(),
            "shell picker menu must open before testing placement dismissal"
        );
    })
    .unwrap();
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-shell-picker-menu").is_none(),
            "placement change must dismiss open shell picker"
        );
    })
    .unwrap();

    // Side -> Window (pop-out), open Find in pop-out window W2.
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);
    let popout = popout_window(cx, window).expect("pop-out window must open");
    render(cx, popout);

    cx.simulate_keystrokes(popout, "ctrl-shift-f");
    cx.run_until_parked();
    render(cx, popout);
    cx.simulate_keystrokes(popout, "A L P H A");
    cx.run_until_parked();
    assert_eq!(
        find_count_label(cx, popout).as_deref(),
        Some("1 of 1"),
        "Find in pop-out must find ALPHA"
    );

    // Dock back to main window W1 (destroys pop-out window W2).
    cx.update_window(popout, |_, window, cx| {
        window.render_frame(cx);
        window.click("terminal-dock-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    render(cx, window);
    assert!(popout_window(cx, window).is_none());

    // Re-focus Find in W1, replace query with BETA, verify Change and Enter still work.
    cx.simulate_keystrokes(window, "ctrl-shift-f");
    cx.run_until_parked();
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-a B E T A");
    cx.run_until_parked();
    assert_eq!(
        find_count_label(cx, window).as_deref(),
        Some("1 of 2"),
        "Find must stay alive in W1 after docking back from closed pop-out W2"
    );
    cx.simulate_keystrokes(window, "enter");
    cx.run_until_parked();
    assert_eq!(
        find_count_label(cx, window).as_deref(),
        Some("2 of 2"),
        "PressEnter in Find must still advance matches in W1 after docking back"
    );
    let _ = view;
}

#[gpui_kit::test]
fn sync_terminal_in_popout_focuses_popout_and_ctrl_comma_opens_settings(cx: &mut TestAppContext) {
    let (window, view, _log) = open_navo_with_values(cx, Values::default());
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-`");
    render(cx, window);

    // Move to Window (pop-out).
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);
    let popout = popout_window(cx, window).expect("pop-out window must open");
    render(cx, popout);

    // Move focus off drawer onto Find input inside pop-out, then press Ctrl+Shift+H in pop-out.
    let drawer = view
        .read_with(cx, |v, _| v.terminal_drawer_entity())
        .expect("drawer entity");
    cx.simulate_keystrokes(popout, "ctrl-shift-f");
    cx.run_until_parked();
    render(cx, popout);
    let focused_before = cx
        .update_window(popout, |_, popout_win, cx| {
            drawer.read(cx).is_focused(popout_win)
        })
        .unwrap();
    assert!(
        !focused_before,
        "Ctrl+Shift+F must move focus off drawer onto find input before testing SyncTerminal"
    );

    cx.simulate_keystrokes(popout, "ctrl-shift-h");
    cx.run_until_parked();
    render(cx, window);
    render(cx, popout);

    let focused_in_popout = cx
        .update_window(popout, |_, popout_win, cx| {
            drawer.read(cx).is_focused(popout_win)
        })
        .unwrap();
    let focused_in_main = cx
        .update_window(window, |_, main_win, cx| {
            drawer.read(cx).is_focused(main_win)
        })
        .unwrap();
    assert!(
        focused_in_popout,
        "Ctrl+Shift+H in pop-out must focus drawer in TerminalPopout"
    );
    assert!(
        !focused_in_main,
        "Ctrl+Shift+H in pop-out must not focus unmounted drawer in main_window"
    );

    // Pressing Ctrl+, inside TerminalPopout must open Settings.
    cx.simulate_keystrokes(popout, "ctrl-,");
    cx.run_until_parked();
    let window_count = cx.windows().len();
    assert!(
        window_count >= 3,
        "Ctrl+, in TerminalPopout must open Settings window (windows={window_count})"
    );
}

#[gpui_kit::test]
fn switching_terminal_scheme_updates_osc11_reply_rgb_on_existing_session(cx: &mut TestAppContext) {
    let (window, view, log) = open_navo_with_terminal(cx);
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-`");
    cx.run_until_parked();
    render(cx, window);

    let handle = log.handles.lock().unwrap()[0].clone();

    // Switch terminal.scheme from Navo (index 0) to One Dark (index 1).
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.apply_test_setting(
                Change {
                    field: Field::TerminalScheme,
                    value: Value::Pick(1),
                },
                window,
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();
    render(cx, window);

    // Emit OSC 11 background query; reply must reflect One Dark's dark background (#282c34 -> 2828/2c2c/3434).
    handle.emit(b"\x1b]11;?\x07");
    cx.run_until_parked();
    let written = String::from_utf8_lossy(&log.replies.lock().unwrap()).into_owned();
    let one_dark_rgb =
        crate::terminal::palette::theme_rgb(&crate::tokens::TerminalColors::from_scheme(
            crate::tokens::TerminalScheme::OneDark,
            Mode::Light,
            true,
            &Theme::new(Mode::Light).colors,
        ));
    let expected = format!(
        "rgb:{:02x}{:02x}/{:02x}{:02x}/{:02x}{:02x}",
        one_dark_rgb.bg.0,
        one_dark_rgb.bg.0,
        one_dark_rgb.bg.1,
        one_dark_rgb.bg.1,
        one_dark_rgb.bg.2,
        one_dark_rgb.bg.2,
    );
    assert!(
        written.contains(&expected),
        "OSC 11 reply after switching to One Dark must contain {expected}, got {written:?}"
    );
}

#[gpui_kit::test]
fn popout_grid_style_avoids_double_alpha_blend_and_keeps_opaque_scheme_colors(
    cx: &mut TestAppContext,
) {
    let (window, view, _log) = open_navo_with_terminal(cx);
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-`");
    cx.run_until_parked();
    render(cx, window);

    // Switch to One Dark scheme and 50% pop-out opacity.
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.apply_test_setting(
                Change {
                    field: Field::TerminalScheme,
                    value: Value::Pick(1),
                },
                window,
                cx,
            );
            v.apply_test_setting(
                Change {
                    field: Field::TerminalOpacity,
                    value: Value::Number(50),
                },
                window,
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();

    let drawer = view
        .read_with(cx, |v, _| v.terminal_drawer_entity())
        .expect("drawer");
    let one_dark = crate::tokens::TerminalColors::from_scheme(
        crate::tokens::TerminalScheme::OneDark,
        Mode::Light,
        true,
        &Theme::new(Mode::Light).colors,
    );

    // Docked: TerminalGrid paints its own rounded background.
    let (docked_style, _) = drawer.read_with(cx, |d, _| {
        d.build_grid_style("JetBrains Mono".into(), one_dark)
    });
    assert!(
        docked_style.paint_background,
        "docked TerminalGrid must paint its background"
    );
    assert_eq!(docked_style.colors.expect("colors").background.a, 1.0);

    // Pop-out: #terminal-drawer paints popout_background once; TerminalGrid skips double-blend
    // while preserving opaque colors.background for inverse video and block cursor contrast.
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);
    let popout = popout_window(cx, window).expect("pop-out window");
    render(cx, popout);

    let (popout_style, _) = drawer.read_with(cx, |d, _| {
        d.build_grid_style("JetBrains Mono".into(), one_dark)
    });
    assert!(
        !popout_style.paint_background,
        "pop-out TerminalGrid must not double-paint background over #terminal-drawer"
    );
    assert_eq!(
        popout_style.colors.expect("colors").background,
        one_dark.background,
        "pop-out TerminalColors must keep opaque scheme background for inverse/cursor contrast"
    );
}

#[test]
fn grid_style_supports_explicit_top_and_bottom_corner_radii() {
    let style = crate::terminal::GridStyle {
        top_radius: px(8.0),
        bottom_radius: px(8.0),
        ..crate::terminal::GridStyle::default()
    };
    assert_eq!(style.top_radius, px(8.0));
    assert_eq!(style.bottom_radius, px(8.0));
    assert!(style.paint_background);
}

#[gpui_kit::test]
fn alt_f4_in_popout_window_docks_back_without_sending_bytes_to_pty(cx: &mut TestAppContext) {
    let (window, view, log) = open_navo_with_terminal(cx);

    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-`");
    render(cx, window);

    let session_id = view
        .read_with(cx, |v, cx| v.terminal_active_session_id(cx))
        .expect("initial session id");
    let handle = log.handles.lock().unwrap()[0].clone();
    handle.emit(b"ALT-F4-ALIVE\r\n");
    cx.run_until_parked();

    // Drawer -> Side -> Window
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);

    let popout = popout_window(cx, window).expect("pop-out window must be open");
    render(cx, popout);

    // Press Alt+F4 while focused in the pop-out terminal window.
    cx.simulate_keystrokes(popout, "alt-f4");
    cx.run_until_parked();
    render(cx, window);

    assert!(
        handle.written().is_empty(),
        "Alt+F4 must not forward escape bytes to the PTY, got {:?}",
        String::from_utf8_lossy(&handle.written())
    );
    assert!(
        popout_window(cx, window).is_none(),
        "Alt+F4 must close the pop-out terminal window"
    );
    assert_same_session(
        cx,
        &view,
        &log,
        TerminalPlacement::Drawer,
        session_id,
        "ALT-F4-ALIVE",
    );
    assert!(!handle.is_dropped());
}
