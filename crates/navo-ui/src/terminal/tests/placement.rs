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
}

fn recording_spawner() -> (SessionSpawner, Arc<SpawnLog>) {
    let log = Arc::new(SpawnLog {
        handles: Mutex::new(Vec::new()),
    });
    let capture = Arc::clone(&log);
    let spawner: SessionSpawner = Rc::new(move |_spec, _cwd, _size, sink| {
        let (backend, handle) = FakeBackend::new(sink);
        capture.handles.lock().unwrap().push(handle);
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

#[gpui_kit::test]
fn moving_live_session_through_drawer_side_window_and_back_keeps_same_backend_and_rows(
    cx: &mut TestAppContext,
) {
    let (window, view, log) = open_navo_with_terminal(cx);

    // Open terminal drawer via Ctrl+`
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-`");
    render(cx, window);

    assert!(view.read_with(cx, |v, _| v.is_terminal_open()));
    assert_eq!(
        view.read_with(cx, |v, _| v.terminal_placement()),
        TerminalPlacement::Drawer
    );
    let session_id = view
        .read_with(cx, |v, cx| v.terminal_active_session_id(cx))
        .expect("initial session id");
    assert_eq!(log.handles.lock().unwrap().len(), 1);
    let handle = log.handles.lock().unwrap()[0].clone();
    handle.emit(b"NV13J-SENTINEL-ROW-1\r\nNV13J-SENTINEL-ROW-2\r\n");
    cx.run_until_parked();
    render(cx, window);
    assert!(
        view.read_with(cx, |v, cx| v.terminal_active_visible_text(cx))
            .contains("NV13J-SENTINEL-ROW-1")
    );

    // 1. Drawer -> Side via Ctrl+Shift+M
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);

    assert_eq!(
        view.read_with(cx, |v, _| v.terminal_placement()),
        TerminalPlacement::Side
    );
    assert_eq!(
        view.read_with(cx, |v, cx| v.terminal_active_session_id(cx)),
        Some(session_id),
        "moving to side panel must preserve the exact same session entity"
    );
    assert!(
        view.read_with(cx, |v, cx| v.terminal_active_visible_text(cx))
            .contains("NV13J-SENTINEL-ROW-2"),
        "rows must remain intact in side panel"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-side-split").is_some(),
            "Ctrl+Shift+M from drawer must dock terminal in the side panel"
        );
    })
    .unwrap();
    assert_eq!(
        log.handles.lock().unwrap().len(),
        1,
        "moving to side panel must not spawn a new backend"
    );

    // 2. Side -> Window via Ctrl+Shift+M
    cx.simulate_keystrokes(window, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);

    assert_eq!(
        view.read_with(cx, |v, _| v.terminal_placement()),
        TerminalPlacement::Window
    );
    let popout =
        popout_window(cx, window).expect("Ctrl+Shift+M from side must open pop-out window");
    cx.update_window(popout, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-popout-window").is_some(),
            "pop-out window must render terminal-popout-window"
        );
        assert!(
            window.try_find("terminal-dock-back").is_some(),
            "pop-out window must show Dock back action"
        );
    })
    .unwrap();
    assert_eq!(
        view.read_with(cx, |v, cx| v.terminal_active_session_id(cx)),
        Some(session_id),
        "moving to pop-out window must preserve the exact same session entity"
    );
    assert!(
        view.read_with(cx, |v, cx| v.terminal_active_visible_text(cx))
            .contains("NV13J-SENTINEL-ROW-1"),
        "rows must remain intact in pop-out window"
    );
    assert_eq!(
        log.handles.lock().unwrap().len(),
        1,
        "moving to pop-out window must not spawn a new backend"
    );

    // Typing in pop-out window reaches the EXACT same fake backend.
    cx.simulate_keystrokes(popout, "x");
    cx.run_until_parked();
    assert!(
        handle.written().contains(&b'x'),
        "keystrokes in pop-out window must reach the original fake backend"
    );

    // 3. Window -> Drawer via Ctrl+Shift+M
    cx.simulate_keystrokes(popout, "ctrl-shift-m");
    cx.run_until_parked();
    render(cx, window);

    assert_eq!(
        view.read_with(cx, |v, _| v.terminal_placement()),
        TerminalPlacement::Drawer
    );
    assert!(
        popout_window(cx, window).is_none(),
        "Ctrl+Shift+M from pop-out window must close pop-out and dock back"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-drawer-split").is_some(),
            "cycling back from pop-out must restore bottom drawer"
        );
    })
    .unwrap();
    assert_eq!(
        view.read_with(cx, |v, cx| v.terminal_active_session_id(cx)),
        Some(session_id),
        "cycling back to drawer must preserve the exact same session entity"
    );
    assert!(
        view.read_with(cx, |v, cx| v.terminal_active_visible_text(cx))
            .contains("NV13J-SENTINEL-ROW-2"),
        "rows must remain intact after cycling back to drawer"
    );
    assert_eq!(
        log.handles.lock().unwrap().len(),
        1,
        "cycling through all three placements must keep the exact same backend"
    );
    assert!(
        !handle.is_dropped(),
        "backend must remain alive across all moves"
    );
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
