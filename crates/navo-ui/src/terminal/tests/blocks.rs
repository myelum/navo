//! Headless tests for NV13h: OSC 133 command blocks, 22 px gutter marks, block navigation
//! (`Ctrl+Up`/`Ctrl+Down`), `"Copy output"` (`Ctrl+Shift+O`), `"Copy command"`, 10 px scrollbar
//! ruler click-to-scroll, and empty gutter fallback when prompt marks are absent.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Pixels, Point, Role, SharedString,
    TestAppContext, WindowBounds, WindowOptions, px, size,
};
use navo_term::{
    FakeBackend, FakeHandle, Nonce, PromptSink, PtyWriter, Session, ShellKind, ShellSpec, Sink,
    Size,
};

use crate::terminal::{
    SessionSpawner, SpawnOptions, TerminalDrawer, TerminalDrawerConfig, TerminalPrefs,
    spawn_default_session,
};
use crate::tokens::{self, Mode};

const TEST_NONCE: &str = "0123456789abcdef0123456789abcdef";

pub(super) fn osc_prompt_ready() -> Vec<u8> {
    format!("\x1b]133;A;navo={TEST_NONCE}\x1b\\").into_bytes()
}

pub(super) fn osc_command_running(command: &str) -> Vec<u8> {
    format!("\x1b]133;C;{command}\x1b\\").into_bytes()
}

pub(super) fn osc_command_done(exit_code: i32) -> Vec<u8> {
    format!("\x1b]133;D;{exit_code}\x1b\\").into_bytes()
}

fn bash_shell() -> ShellSpec {
    ShellSpec {
        kind: ShellKind::Bash,
        program: PathBuf::from("/bin/bash"),
        args: Vec::new(),
        label: String::from("bash"),
    }
}

pub(super) fn integrated_spawner(handles: Arc<Mutex<Vec<FakeHandle>>>) -> SessionSpawner {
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

pub(super) fn plain_spawner(handles: Arc<Mutex<Vec<FakeHandle>>>) -> SessionSpawner {
    Rc::new(move |_spec, _cwd, _size, sink: Arc<dyn Sink>| {
        let (backend, handle) = FakeBackend::new(sink);
        handles.lock().unwrap().push(handle);
        Ok(Session::with_backend(Box::new(backend)))
    })
}

pub(super) fn open_drawer(
    cx: &mut TestAppContext,
    width: Pixels,
    integrated: bool,
) -> (AnyWindowHandle, Entity<TerminalDrawer>, FakeHandle) {
    let scrollback = navo_term::grid::DEFAULT_SCROLLBACK;
    open_drawer_with(cx, width, integrated, scrollback)
}

pub(super) fn open_drawer_with(
    cx: &mut TestAppContext,
    width: Pixels,
    integrated: bool,
    scrollback: usize,
) -> (AnyWindowHandle, Entity<TerminalDrawer>, FakeHandle) {
    let handles: Arc<Mutex<Vec<FakeHandle>>> = Arc::new(Mutex::new(Vec::new()));
    let spawner = if integrated {
        integrated_spawner(Arc::clone(&handles))
    } else {
        plain_spawner(Arc::clone(&handles))
    };
    let mut drawer_slot = None;
    let cwd = PathBuf::from("/workspace");
    let detected = vec![bash_shell()];

    let window = cx.update(|cx| {
        gpui_kit::init(cx);
        tokens::apply(Mode::Light, cx);
        crate::window_view::bind_app_keys(cx);
        let options = SpawnOptions {
            cwd: cwd.clone(),
            size: Size { cols: 80, rows: 12 },
            scrollback,
            spawner: Rc::clone(&spawner),
        };
        let initial = spawn_default_session("", &detected, &options, cx);
        let window_opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(width, px(360.0)),
            })),
            ..Default::default()
        };
        cx.open_window(window_opts, |window, cx| {
            let cwd_for_new = cwd.clone();
            let config = TerminalDrawerConfig {
                initial_session: initial,
                detected_shells: detected,
                configured_shell: SharedString::default(),
                scrollback,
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

pub(super) fn clipboard_text(cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn emit_two_blocks(handle: &FakeHandle) {
    // Block 1 (id 1): ok
    handle.emit(&osc_prompt_ready());
    handle.emit(b"$ echo first\r\n");
    handle.emit(&osc_command_running("echo first"));
    handle.emit(b"first output line\r\n");
    handle.emit(&osc_command_done(0));

    // Block 2 (id 2): failed with exit code 101
    handle.emit(&osc_prompt_ready());
    handle.emit(b"$ cargo test\r\n");
    handle.emit(&osc_command_running("cargo test"));
    handle.emit(b"test alpha ... FAILED\r\nerror: test failed\r\n");
    handle.emit(&osc_command_done(101));

    // Idle prompt (id 3)
    handle.emit(&osc_prompt_ready());
    handle.emit(b"$ ");
}

fn assert_two_blocks_rendered(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-gutter").is_some(),
            "22 px terminal gutter must be rendered"
        );
        assert!(window.try_find(("terminal-gutter-mark", 1u64)).is_some());
        assert!(window.try_find(("terminal-gutter-mark", 2u64)).is_some());
        let badge = window
            .try_find(("terminal-block-exit", 2u64))
            .expect("failed block must show exit 101 badge");
        assert!(badge.label().is_some_and(|l| l.contains("101")));
    })
    .unwrap();
}

#[gpui_kit::test]
fn ctrl_up_selects_failed_block_and_copy_output_and_command_work(cx: &mut TestAppContext) {
    let (window, _drawer, handle) = open_drawer(cx, px(900.0), true);
    emit_two_blocks(&handle);
    cx.run_until_parked();
    assert_two_blocks_rendered(cx, window);

    // Ctrl+Up selects the most recent command block (block 2, failed with 101).
    cx.simulate_keystrokes(window, "ctrl-up");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find(("terminal-block-copy-output", 2u64))
                .is_some()
        );
        assert!(
            window
                .try_find(("terminal-block-copy-command", 2u64))
                .is_some()
        );
    })
    .unwrap();

    // Ctrl+Shift+O copies ONLY block 2's output rows and shows a calm status toast.
    cx.simulate_keystrokes(window, "ctrl-shift-o");
    cx.run_until_parked();
    assert_eq!(
        clipboard_text(cx).as_deref(),
        Some("test alpha ... FAILED\nerror: test failed")
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let toast = window
            .try_find("terminal-toast")
            .expect("Copy output must show a calm toast");
        assert_eq!(toast.role(), Some(Role::Status));
    })
    .unwrap();

    // Clicking "Copy command" copies ONLY block 2's command text.
    cx.update_window(window, |_, window, cx| {
        window.click(("terminal-block-copy-command", 2u64), cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(clipboard_text(cx).as_deref(), Some("cargo test"));

    // Second Ctrl+Up selects block 1; Ctrl+Down steps back to block 2.
    cx.simulate_keystrokes(window, "ctrl-up");
    cx.run_until_parked();
    cx.simulate_keystrokes(window, "ctrl-shift-o");
    cx.run_until_parked();
    assert_eq!(clipboard_text(cx).as_deref(), Some("first output line"));

    cx.simulate_keystrokes(window, "ctrl-down");
    cx.run_until_parked();
    cx.simulate_keystrokes(window, "ctrl-shift-o");
    cx.run_until_parked();
    assert_eq!(
        clipboard_text(cx).as_deref(),
        Some("test alpha ... FAILED\nerror: test failed")
    );
}

#[gpui_kit::test]
fn ruler_click_scrolls_viewport_to_failed_mark_in_scrollback(cx: &mut TestAppContext) {
    let (window, drawer, handle) = open_drawer(cx, px(900.0), true);

    // Block 1 (failed) at the very top of scrollback.
    handle.emit(&osc_prompt_ready());
    handle.emit(b"$ cargo check\r\n");
    handle.emit(&osc_command_running("cargo check"));
    handle.emit(b"error[E0308]: mismatched types\r\n");
    handle.emit(&osc_command_done(101));

    // Block 2 prints 60 lines so block 1 scrolls well into history.
    handle.emit(&osc_prompt_ready());
    handle.emit(b"$ seq 1 60\r\n");
    handle.emit(&osc_command_running("seq 1 60"));
    for i in 1..=60 {
        handle.emit(format!("line {i}\r\n").as_bytes());
    }
    handle.emit(&osc_command_done(0));
    handle.emit(&osc_prompt_ready());
    handle.emit(b"$ ");
    cx.run_until_parked();

    let session = drawer.read_with(cx, |d, _| d.active_session().expect("session"));
    assert_eq!(
        session.read_with(cx, |s, _| s.snapshot().display_offset),
        0,
        "viewport starts pinned to bottom"
    );

    // Render and click the first ruler tick (for failed block 1 at the top).
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-ruler").is_some(),
            "10 px scrollbar ruler must be rendered"
        );
        window.click(("terminal-ruler-tick", 0usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    let offset_after = session.read_with(cx, |s, _| s.snapshot().display_offset);
    assert!(
        offset_after > 0,
        "clicking a scrollback mark tick on the ruler must scroll up to that mark (offset={offset_after})"
    );
}

#[gpui_kit::test]
fn session_without_prompt_marks_renders_clean_empty_gutter(cx: &mut TestAppContext) {
    let (window, _drawer, handle) = open_drawer(cx, px(900.0), false);
    handle.emit(b"plain output line 1\r\nplain output line 2\r\n");
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let gutter = window
            .try_find("terminal-gutter")
            .expect("empty gutter must still render cleanly");
        assert!(
            gutter.bounds().size.width > px(0.0),
            "gutter keeps its 22 px layout slot cleanly"
        );
        assert!(
            window.try_find(("terminal-gutter-mark", 1u64)).is_none(),
            "unintegrated session must draw zero gutter marks"
        );
        assert!(
            window.try_find(("terminal-block-exit", 1u64)).is_none(),
            "unintegrated session must draw zero exit chips"
        );
    })
    .unwrap();

    // Typing still works normally.
    cx.simulate_keystrokes(window, "a");
    cx.run_until_parked();
    assert_eq!(handle.written(), b"a");
}

#[gpui_kit::test]
fn prompt_marks_disabled_pref_keeps_gutter_and_overlays_cleanly_empty(cx: &mut TestAppContext) {
    let (window, drawer, handle) = open_drawer(cx, px(900.0), true);
    drawer.update(cx, |drawer, cx| {
        drawer.set_prefs(
            TerminalPrefs {
                prompt_marks: false,
                ..TerminalPrefs::default()
            },
            cx,
        );
    });
    emit_two_blocks(&handle);
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("terminal-gutter").is_some());
        assert!(
            window.try_find(("terminal-gutter-mark", 1u64)).is_none(),
            "prompt_marks = false must suppress gutter marks"
        );
        assert!(
            window.try_find(("terminal-block-exit", 2u64)).is_none(),
            "prompt_marks = false must suppress exit chips"
        );
    })
    .unwrap();
}
