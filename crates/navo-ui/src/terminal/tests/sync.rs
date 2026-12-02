//! Headless tests for NV13f: Sync button, waiting reasons, In sync state, narrow width
//! adaptation (< 520 px), pane "Terminal syncs here" chip, and Insert selected path.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Pixels, Point, Role, SharedString,
    TestAppContext, WindowBounds, WindowOptions, px, size,
};
use navo_core::{AppState, Command, Direction, Location};
use navo_fs::LocalFs;
use navo_term::{
    FakeBackend, FakeHandle, Nonce, PromptSink, PtyWriter, Session, ShellKind, ShellSpec, Sink,
    Size,
};

use crate::settings::{Change, Field, Value, Values};
use crate::terminal::{
    SessionSpawner, SpawnOptions, TerminalDrawer, TerminalDrawerConfig, spawn_default_session,
};
use crate::tokens::{self, Mode};
use crate::window_view::{NavoWindow, StartOptions};

const TEST_NONCE: &str = "0123456789abcdef0123456789abcdef";

fn osc_prompt_ready() -> Vec<u8> {
    format!("\x1b]133;A;navo={TEST_NONCE}\x1b\\").into_bytes()
}

fn osc_command_running(command: &str) -> Vec<u8> {
    format!("\x1b]133;C;{command}\x1b\\").into_bytes()
}

fn osc_command_done(exit_code: i32) -> Vec<u8> {
    format!("\x1b]133;D;{exit_code}\x1b\\").into_bytes()
}

fn pwsh_shell() -> ShellSpec {
    ShellSpec {
        kind: ShellKind::Pwsh,
        program: PathBuf::from("pwsh"),
        args: Vec::new(),
        label: String::from("PowerShell"),
    }
}

fn bash_shell() -> ShellSpec {
    ShellSpec {
        kind: ShellKind::Bash,
        program: PathBuf::from("/bin/bash"),
        args: Vec::new(),
        label: String::from("bash"),
    }
}

fn integrated_spawner(handles: Arc<Mutex<Vec<FakeHandle>>>) -> SessionSpawner {
    Rc::new(move |spec, _cwd, _size, sink: Arc<dyn Sink>| {
        let (backend, handle) = FakeBackend::new(Arc::clone(&sink));
        let writer = Arc::new(PtyWriter::new(
            spec.kind,
            Some(Nonce::from_hex(TEST_NONCE)),
            Box::new(backend),
        ));
        let prompt_sink = Arc::new(PromptSink::for_writer(&writer, sink));
        let handle = handle.with_sink(prompt_sink);
        handles.lock().unwrap().push(handle);
        Ok(Session::with_writer(writer))
    })
}

fn open_drawer_for_sync(
    cx: &mut TestAppContext,
    width: Pixels,
    shell: ShellSpec,
    initial_cwd: PathBuf,
    pane_folder: PathBuf,
) -> (AnyWindowHandle, Entity<TerminalDrawer>, FakeHandle) {
    let handles: Arc<Mutex<Vec<FakeHandle>>> = Arc::new(Mutex::new(Vec::new()));
    let spawner = integrated_spawner(Arc::clone(&handles));
    let mut drawer_slot = None;

    let window = cx.update(|cx| {
        gpui_kit::init(cx);
        tokens::apply(Mode::Light, cx);
        crate::window_view::bind_app_keys(cx);
        let options = SpawnOptions {
            cwd: initial_cwd,
            size: Size { cols: 80, rows: 24 },
            scrollback: navo_term::grid::DEFAULT_SCROLLBACK,
            spawner: Rc::clone(&spawner),
        };
        let detected = vec![shell];
        let initial = spawn_default_session("", &detected, &options, cx);
        let window_opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(width, px(420.0)),
            })),
            ..Default::default()
        };
        cx.open_window(window_opts, |window, cx| {
            let target = pane_folder.clone();
            let config = TerminalDrawerConfig {
                initial_session: initial,
                detected_shells: detected,
                configured_shell: SharedString::default(),
                scrollback: navo_term::grid::DEFAULT_SCROLLBACK,
                spawner: Rc::clone(&spawner),
                cwd_provider: Rc::new(move |_| target.clone()),
                sync_target: Some(pane_folder),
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

fn local_location(path: &Path) -> Location {
    Location::new(path.display().to_string()).expect("valid local location")
}

struct WindowFixture {
    window: AnyWindowHandle,
    _view: Entity<NavoWindow>,
    handles: Arc<Mutex<Vec<FakeHandle>>>,
    left_id: u64,
    right_id: u64,
}

fn open_window_in_dir(
    cx: &mut TestAppContext,
    left_dir: &Path,
    right_dir: &Path,
    shell: ShellSpec,
) -> WindowFixture {
    let fs = Arc::new(LocalFs::new());
    let mut state = AppState::new(local_location(left_dir));
    let left_id = state.focused_pane().get();
    let _ = navo_core::apply(
        &mut state,
        &Command::LayoutSplit {
            direction: Direction::Right,
        },
    );
    let right_id = state.focused_pane().get();
    let _ = navo_core::apply(
        &mut state,
        &Command::PaneNavigate {
            location: local_location(right_dir),
        },
    );
    let _ = navo_core::apply(&mut state, &Command::LayoutFocusPane { n: 1 });

    let mut options = StartOptions {
        state,
        provider: fs,
        ..crate::window_view::tests::options_for(
            crate::window_view::tests::fake(),
            AppState::new(local_location(left_dir)),
        )
    };
    options.settings.values = Values::default().with(&Change {
        field: Field::ModuleTerminal,
        value: Value::Flag(true),
    });
    let (window, view) = crate::window_view::tests::open_options(cx, options);
    crate::window_view::tests::settle(cx, &view);

    let handles: Arc<Mutex<Vec<FakeHandle>>> = Arc::new(Mutex::new(Vec::new()));
    let spawner = integrated_spawner(Arc::clone(&handles));
    view.update(cx, |view, _| {
        view.set_terminal_detected_shells(vec![shell]);
        view.set_terminal_session_spawner(spawner);
    });
    WindowFixture {
        window,
        _view: view,
        handles,
        left_id,
        right_id,
    }
}

#[gpui_kit::test]
fn running_command_disables_sync_button_shows_reason_and_writes_nothing(cx: &mut TestAppContext) {
    let target = PathBuf::from("/workspace/crates");
    let (window, _drawer, handle) = open_drawer_for_sync(
        cx,
        px(900.0),
        pwsh_shell(),
        PathBuf::from("/workspace"),
        target,
    );

    // Move to trusted prompt, then start a running command ("cargo build").
    handle.emit(&osc_prompt_ready());
    handle.emit(&osc_command_running("cargo build"));
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let btn = window
            .try_find("terminal-sync-button")
            .expect("Sync button must be rendered");
        assert_eq!(
            btn.disabled(),
            Some(true),
            "Sync button must expose disabled semantics while a command is running"
        );
        let reason = window
            .try_find("terminal-sync-reason")
            .expect("waiting reason must be shown beside the Sync button");
        assert_eq!(reason.role(), Some(Role::Status));
        assert!(
            reason
                .label()
                .is_some_and(|text| text.contains("cargo build")),
            "waiting reason must name the running command, got {:?}",
            reason.label()
        );
        window.click("terminal-sync-button", cx);
        window.render_frame(cx);
    })
    .unwrap();

    assert!(
        handle.written().is_empty(),
        "clicking disabled Sync while running must write nothing, got {:?}",
        String::from_utf8_lossy(&handle.written())
    );
}

#[gpui_kit::test]
fn trusted_prompt_sync_writes_one_set_location_line_and_shows_in_sync_after_prompt(
    cx: &mut TestAppContext,
) {
    let target = PathBuf::from(r"C:\Projects\crates");
    let (window, _drawer, handle) = open_drawer_for_sync(
        cx,
        px(900.0),
        pwsh_shell(),
        PathBuf::from(r"C:\Projects"),
        target,
    );

    handle.emit(&osc_prompt_ready());
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let btn = window
            .try_find("terminal-sync-button")
            .expect("Sync button must be rendered");
        assert_ne!(
            btn.disabled(),
            Some(true),
            "ready Sync button must not be disabled"
        );
        assert!(
            btn.label().is_some_and(|label| label.contains("crates")),
            "Sync button must name the active folder, got {:?}",
            btn.label()
        );
        assert!(
            window.try_find("terminal-sync-kbd").is_some(),
            "wide header (>= 520 px) must show Sync key cap"
        );
        window.click("terminal-sync-button", cx);
        window.render_frame(cx);
    })
    .unwrap();

    assert_eq!(
        handle.written(),
        b"Set-Location -LiteralPath 'C:\\Projects\\crates'\r",
        "Sync at a trusted PowerShell prompt must write exactly one Set-Location line"
    );

    // Shell finishes Set-Location with exit 0 and returns to a trusted prompt -> In sync.
    handle.emit(&osc_command_done(0));
    handle.emit(&osc_prompt_ready());
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let btn = window
            .try_find("terminal-sync-button")
            .expect("In sync button must stay visible");
        assert!(
            btn.label().is_some_and(|label| label.contains("In sync")),
            "synced prompt must show In sync, got {:?}",
            btn.label()
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn narrow_width_below_520px_drops_key_caps_and_long_waiting_reason(cx: &mut TestAppContext) {
    let target = PathBuf::from("/workspace/crates");
    let (window, _drawer, handle) = open_drawer_for_sync(
        cx,
        px(460.0),
        pwsh_shell(),
        PathBuf::from("/workspace"),
        target,
    );

    handle.emit(&osc_prompt_ready());
    cx.run_until_parked();

    // Two frames so width_tracker's deferred narrow layout settles.
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-sync-button").is_some(),
            "Sync button stays rendered below 520 px"
        );
        assert!(
            window.try_find("terminal-sync-kbd").is_none(),
            "key cap must drop below 520 px"
        );
    })
    .unwrap();

    // Now enter Running("cargo build") and verify long prefix drops while command stays visible.
    handle.emit(&osc_command_running("cargo build"));
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let reason = window
            .try_find("terminal-sync-reason")
            .expect("compact waiting reason must still appear");
        let label = reason.label().unwrap_or_default();
        assert!(
            label.contains("cargo build"),
            "narrow reason must keep the running command name, got {label:?}"
        );
        assert!(
            !label.contains("Waits for the prompt"),
            "narrow reason (< 520 px) must drop long prefix, got: {label:?}"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn insert_selected_path_quotes_two_files_without_newline_from_list_and_terminal(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let left = dir.path().join("left");
    let right = dir.path().join("right");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::create_dir_all(&right).unwrap();
    let file_a = left.join("hello world.txt");
    let file_b = left.join("it's a note.txt");
    std::fs::write(&file_a, b"a").unwrap();
    std::fs::write(&file_b, b"b").unwrap();

    let WindowFixture {
        window,
        handles,
        left_id,
        ..
    } = open_window_in_dir(cx, &left, &right, bash_shell());

    // Select all files in the active left pane (select_all skips "..").
    cx.simulate_keystrokes(window, "ctrl-a");
    cx.run_until_parked();

    // Open terminal drawer via Ctrl+`.
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.simulate_keystrokes(window, "ctrl-`");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();

    let handle = handles.lock().unwrap()[0].clone();
    handle.emit(&osc_prompt_ready());
    cx.run_until_parked();

    // 1. Trigger Ctrl+Shift+Enter while focused inside the terminal.
    cx.simulate_keystrokes(window, "ctrl-shift-enter");
    cx.run_until_parked();

    let expected = [&file_a, &file_b]
        .iter()
        .map(|p| format!("'{}'", p.display().to_string().replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join(" ");
    let written = String::from_utf8(handle.written()).expect("utf8");
    assert_eq!(
        written, expected,
        "Insert selected path from terminal must write both quoted paths separated by space"
    );
    assert!(
        !written.contains('\r') && !written.contains('\n'),
        "Insert selected path must NEVER send Enter"
    );

    // 2. Click back into the active file pane while drawer stays open and trigger Ctrl+Shift+Enter.
    cx.update_window(window, |_, window, cx| {
        window.within(("pane", left_id)).click(("row", 1usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.simulate_keystrokes(window, "ctrl-shift-enter");
    cx.run_until_parked();

    let after_second = String::from_utf8(handle.written()).expect("utf8");
    assert_eq!(
        after_second,
        format!("{expected}{expected}"),
        "Insert selected path must also work when triggered from the file list"
    );
    assert!(
        !after_second.contains('\r') && !after_second.contains('\n'),
        "Insert selected path from file list must NEVER send Enter"
    );
}

#[gpui_kit::test]
fn active_pane_path_bar_shows_terminal_syncs_here_chip_only_when_open(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("tempdir");
    let left = dir.path().join("left");
    let right = dir.path().join("right");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::create_dir_all(&right).unwrap();

    let WindowFixture {
        window,
        left_id,
        right_id,
        ..
    } = open_window_in_dir(cx, &left, &right, bash_shell());

    // Terminal closed: chip must NOT be present on either pane.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-syncs-here").is_none(),
            "chip must stay hidden while terminal drawer is closed"
        );
    })
    .unwrap();

    // Open terminal: active (left) pane path bar shows chip; inactive (right) pane does not.
    cx.simulate_keystrokes(window, "ctrl-`");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let chip = window
            .within(("path", left_id))
            .try_find("terminal-syncs-here")
            .expect("active pane path bar must show Terminal syncs here chip when open");
        assert_eq!(chip.label(), Some("Terminal syncs here"));
        assert!(
            window
                .within(("path", right_id))
                .try_find("terminal-syncs-here")
                .is_none(),
            "inactive pane path bar must not show Terminal syncs here chip"
        );
    })
    .unwrap();

    // Hide terminal: chip disappears again.
    cx.simulate_keystrokes(window, "ctrl-`");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-syncs-here").is_none(),
            "chip must disappear when terminal drawer is hidden"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn ctrl_shift_h_syncs_when_ready_and_writes_nothing_while_running(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("tempdir");
    let left = dir.path().join("left");
    let right = dir.path().join("right");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::create_dir_all(&right).unwrap();

    let WindowFixture {
        window, handles, ..
    } = open_window_in_dir(cx, &left, &right, pwsh_shell());

    cx.simulate_keystrokes(window, "ctrl-`");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();

    let handle = handles.lock().unwrap()[0].clone();
    handle.emit(&osc_prompt_ready());
    handle.emit(&osc_command_running("cargo build"));
    cx.run_until_parked();

    // Ctrl+Shift+H while a command is running follows the same policy as the disabled Sync button:
    // it writes nothing and does not silently queue a sync for the next prompt.
    cx.simulate_keystrokes(window, "ctrl-shift-h");
    cx.run_until_parked();
    assert!(
        handle.written().is_empty(),
        "Ctrl+Shift+H while running must write nothing"
    );

    // Returning to a clean trusted prompt must still have written nothing.
    handle.emit(&osc_command_done(0));
    handle.emit(&osc_prompt_ready());
    cx.run_until_parked();
    assert!(
        handle.written().is_empty(),
        "Ctrl+Shift+H while waiting must not silently queue a delayed sync"
    );

    // Once ready at a trusted prompt, Ctrl+Shift+H writes the sync command immediately.
    cx.simulate_keystrokes(window, "ctrl-shift-h");
    cx.run_until_parked();
    let expected = format!(
        "Set-Location -LiteralPath '{}'\r",
        left.display().to_string().replace('\'', "''")
    );
    assert_eq!(
        String::from_utf8(handle.written()).expect("utf8"),
        expected,
        "Ctrl+Shift+H at a ready trusted prompt must sync immediately"
    );
}

#[gpui_kit::test]
fn in_sync_button_stays_clickable_to_resync(cx: &mut TestAppContext) {
    let target = PathBuf::from(r"C:\Projects\crates");
    let (window, _drawer, handle) = open_drawer_for_sync(
        cx,
        px(900.0),
        pwsh_shell(),
        PathBuf::from(r"C:\Projects"),
        target,
    );

    handle.emit(&osc_prompt_ready());
    cx.run_until_parked();

    // First sync -> complete -> In sync.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("terminal-sync-button", cx);
        window.render_frame(cx);
    })
    .unwrap();
    handle.emit(&osc_command_done(0));
    handle.emit(&osc_prompt_ready());
    cx.run_until_parked();

    // Clicking the In sync button must still re-sync (mouse parity with Ctrl+Shift+H).
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let btn = window.find("terminal-sync-button");
        assert!(btn.label().is_some_and(|l| l.contains("In sync")));
        assert_ne!(
            btn.disabled(),
            Some(true),
            "In sync button must stay clickable for mouse parity"
        );
        window.click("terminal-sync-button", cx);
        window.render_frame(cx);
    })
    .unwrap();

    let expected = "Set-Location -LiteralPath 'C:\\Projects\\crates'\r";
    assert_eq!(
        String::from_utf8(handle.written()).expect("utf8"),
        format!("{expected}{expected}"),
        "clicking In sync must re-send the sync command"
    );
}

#[gpui_kit::test]
fn non_local_pane_hides_terminal_syncs_here_chip(cx: &mut TestAppContext) {
    let fs = crate::window_view::tests::fake();
    let state = crate::window_view::tests::two_panes(&fs);
    let mut options = crate::window_view::tests::options_for(fs, state);
    options.settings.values = Values::default().with(&Change {
        field: Field::ModuleTerminal,
        value: Value::Flag(true),
    });
    let (window, view) = crate::window_view::tests::open_options(cx, options);
    crate::window_view::tests::settle(cx, &view);

    cx.simulate_keystrokes(window, "ctrl-`");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-syncs-here").is_none(),
            "non-local panes must never show the Terminal syncs here chip"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn long_running_command_waiting_reason_preserves_session_tab_visibility(cx: &mut TestAppContext) {
    let long_cmd = "1..15000 | ForEach-Object { \"BURST_$_ 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\" }";
    for width in [800.0_f32, 960.0_f32] {
        let (window, _drawer, handle) = open_drawer_for_sync(
            cx,
            px(width),
            pwsh_shell(),
            PathBuf::from("/navo-test/rootA"),
            PathBuf::from("/navo-test/rootB"),
        );

        handle.emit(&osc_prompt_ready());
        handle.emit(&osc_command_running(long_cmd));
        cx.run_until_parked();

        // Two frames so measured width and Tabs Fit settle.
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let header = window.find("terminal-drawer-header").bounds();
            let tab = window.within("terminal-tabs").find(0usize);
            let reason = window.find("terminal-sync-reason");
            let tools = window.find("terminal-header-tools");

            assert!(tab.visible(), "session tab must stay visible at {width}px");
            assert!(
                tab.bounds().size.width >= px(80.0),
                "session tab was squeezed too narrow at {width}px: tab={:?} header={:?}",
                tab.bounds(),
                header
            );
            assert!(
                tab.bounds().left() >= header.left() && tab.bounds().right() <= header.right(),
                "session tab must stay inside header at {width}px: tab={:?} header={:?}",
                tab.bounds(),
                header
            );
            assert!(
                reason.bounds().right() <= tools.bounds().left(),
                "waiting reason must stay left of tools at {width}px: reason={:?} tools={:?}",
                reason.bounds(),
                tools.bounds()
            );
            assert!(
                tools.bounds().right() <= header.right(),
                "header tools must stay inside header at {width}px: tools={:?} header={:?}",
                tools.bounds(),
                header
            );
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn sync_completion_updates_session_tab_folder_label(cx: &mut TestAppContext) {
    let target = PathBuf::from("/navo-test/rootB");
    let (window, _drawer, handle) = open_drawer_for_sync(
        cx,
        px(900.0),
        pwsh_shell(),
        PathBuf::from("/navo-test/rootA"),
        target,
    );

    handle.emit(&osc_prompt_ready());
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let tab = window.within("terminal-tabs").find(0usize);
        assert_eq!(tab.label(), Some("PowerShell · rootA"));
        window.click("terminal-sync-button", cx);
        window.render_frame(cx);
    })
    .unwrap();

    handle.emit(&osc_command_done(0));
    handle.emit(&osc_prompt_ready());
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let tab = window.within("terminal-tabs").find(0usize);
        assert_eq!(
            tab.label(),
            Some("PowerShell · rootB"),
            "tab label must reflect the synced folder after Sync completes"
        );
    })
    .unwrap();

    // Running a subsequent regular command must not revert the tab label back to rootA.
    handle.emit(&osc_command_running("echo ok"));
    handle.emit(b"ok\r\n");
    handle.emit(&osc_command_done(0));
    handle.emit(&osc_prompt_ready());
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let tab = window.within("terminal-tabs").find(0usize);
        assert_eq!(
            tab.label(),
            Some("PowerShell · rootB"),
            "tab label must keep the last synced folder across subsequent commands"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn popout_width_typed_waiting_reason_uses_compact_copy_and_preserves_long_tab_width(
    cx: &mut TestAppContext,
) {
    let windows_powershell = ShellSpec {
        kind: ShellKind::Pwsh,
        program: PathBuf::from("powershell.exe"),
        args: Vec::new(),
        label: String::from("Windows PowerShell"),
    };
    let (window, _drawer, handle) = open_drawer_for_sync(
        cx,
        px(820.0),
        windows_powershell,
        PathBuf::from("/navo-test/qa-money/multi"),
        PathBuf::from("/navo-test/qa-money/batch"),
    );

    handle.emit(&osc_prompt_ready());
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    // Type at the prompt so Sync enters SyncWait::Typed.
    cx.simulate_keystrokes(window, "d i r");
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let header = window.find("terminal-drawer-header").bounds();
        let tab = window.within("terminal-tabs").find(0usize);
        let reason = window.find("terminal-sync-reason");
        let tools = window.find("terminal-header-tools");

        let label = reason.label().unwrap_or_default();
        assert_eq!(
            label,
            navo_l10n::tr("terminal-sync-wait-typed-short"),
            "at 820 px single-row width the typed waiting readout must use concise copy instead of truncating, got {label:?}"
        );
        assert!(
            tab.bounds().size.width >= px(200.0),
            "long shell tab must keep ample width at 820 px instead of squeezing: tab={:?} header={:?}",
            tab.bounds(),
            header
        );
        assert!(
            reason.bounds().right() <= tools.bounds().left(),
            "waiting reason must stay cleanly left of tools: reason={:?} tools={:?}",
            reason.bounds(),
            tools.bounds()
        );
    })
    .unwrap();
}
