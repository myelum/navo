//! Headless tests for NV13g: mouse selection (drag, double-click word, triple-click line),
//! Ctrl+C smart copy vs interrupt, Ctrl+Shift+C/V, copy-on-select setting, right-click context
//! menu (Copy, Paste, Select all, Clear), and non-flashing tab bell.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, ClipboardItem, Entity, Modifiers, MouseButton,
    MouseDownEvent, Pixels, Point, TestAppContext, VisualTestContext, WindowBounds, WindowOptions,
    point, px, size,
};
use navo_store::TerminalBell;
use navo_term::{FakeBackend, FakeHandle, Session, ShellKind, ShellSpec, Size};

use crate::terminal::{
    GridStyle, SessionSpawner, SpawnOptions, TerminalDrawer, TerminalDrawerConfig, TerminalPrefs,
    TerminalSession, measure_cell, spawn_default_session,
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

struct DrawerRig {
    window: AnyWindowHandle,
    drawer: Entity<TerminalDrawer>,
    handles: Arc<Mutex<Vec<FakeHandle>>>,
}

fn open_drawer(cx: &mut TestAppContext) -> DrawerRig {
    let handles: Arc<Mutex<Vec<FakeHandle>>> = Arc::new(Mutex::new(Vec::new()));
    let capture = Arc::clone(&handles);
    let spawner: SessionSpawner = Rc::new(move |_spec, _cwd, _size, sink| {
        let (backend, handle) = FakeBackend::new(sink);
        capture.lock().unwrap().push(handle);
        Ok(Session::with_backend(Box::new(backend)))
    });
    let mut drawer_slot = None;
    let detected = vec![bash_shell()];
    let cwd = PathBuf::from("/workspace");

    let window = cx.update(|cx| {
        gpui_kit::init(cx);
        tokens::apply(Mode::Light, cx);
        crate::window_view::bind_app_keys(cx);
        let options = SpawnOptions {
            cwd: cwd.clone(),
            size: Size { cols: 80, rows: 24 },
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
                configured_shell: gpui_kit::SharedString::default(),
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
    DrawerRig {
        window: window.into(),
        drawer: drawer_slot.expect("drawer"),
        handles,
    }
}

/// Computes the window pixel point inside cell `(row, col)` (left or right edge offset by `x_frac`).
fn cell_point(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    row: usize,
    col: usize,
    x_frac: f32,
) -> Point<Pixels> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let drawer_bounds = window.find("terminal-drawer").bounds();
        let header_bounds = window.find("terminal-drawer-header").bounds();
        let t = tokens::current(cx);
        let style = GridStyle::default();
        let metrics = measure_cell(
            window,
            &t.typography.mono_font,
            style.font_size,
            style.line_height,
        );
        let origin_x = drawer_bounds.origin.x + px(1.0) + style.padding;
        let origin_y = header_bounds.bottom() + style.padding;
        point(
            origin_x + metrics.width * (col as f32 + x_frac),
            origin_y + metrics.height * (row as f32 + 0.5),
        )
    })
    .unwrap()
}

fn drag_cells(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    (start_row, start_col): (usize, usize),
    (end_row, end_col): (usize, usize),
) {
    let from = cell_point(cx, window, start_row, start_col, 0.15);
    let to = cell_point(cx, window, end_row, end_col, 0.85);
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

fn clipboard_text(cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn snapshot_lines(session: &Entity<TerminalSession>, cx: &mut TestAppContext) -> Vec<String> {
    session.read_with(cx, |s, _| {
        s.snapshot()
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|c| c.c)
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect()
    })
}

#[gpui_kit::test]
fn ctrl_c_copies_with_selection_and_sends_0x03_without_selection(cx: &mut TestAppContext) {
    let DrawerRig {
        window, handles, ..
    } = open_drawer(cx);
    let handle = handles.lock().unwrap()[0].clone();
    handle.emit(b"hello world\r\n");
    cx.run_until_parked();

    // Drag over "hello" (cols 0..=4 on row 0).
    drag_cells(cx, window, (0, 0), (0, 4));

    // Ctrl+C with a selection (ctrl_c_copies = true default) copies and sends nothing to PTY.
    cx.simulate_keystrokes(window, "ctrl-c");
    cx.run_until_parked();
    assert_eq!(clipboard_text(cx).as_deref(), Some("hello"));
    assert!(
        handle.written().is_empty(),
        "Ctrl+C with active selection must not send 0x03 to backend, got {:?}",
        handle.written()
    );

    // Second Ctrl+C (selection is now cleared) sends 0x03 interrupt to PTY.
    cx.simulate_keystrokes(window, "ctrl-c");
    cx.run_until_parked();
    assert_eq!(
        handle.written(),
        b"\x03",
        "Ctrl+C without a selection must send 0x03"
    );
}

#[gpui_kit::test]
fn copy_on_select_off_by_default_leaves_clipboard_unchanged(cx: &mut TestAppContext) {
    let DrawerRig {
        window,
        drawer,
        handles,
    } = open_drawer(cx);
    let handle = handles.lock().unwrap()[0].clone();
    handle.emit(b"alpha beta\r\n");
    cx.run_until_parked();

    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".to_owned())));
    drag_cells(cx, window, (0, 0), (0, 4));

    assert_eq!(
        clipboard_text(cx).as_deref(),
        Some("sentinel"),
        "with copy-on-select off, dragging a selection must leave the clipboard unchanged"
    );

    // Ctrl+Shift+C always copies the active selection without sending anything to PTY.
    cx.simulate_keystrokes(window, "ctrl-shift-c");
    cx.run_until_parked();
    assert_eq!(clipboard_text(cx).as_deref(), Some("alpha"));
    assert!(handle.written().is_empty());

    // Turning copy-on-select ON causes drag release to copy automatically.
    drawer.update(cx, |drawer, cx| {
        drawer.set_prefs(
            TerminalPrefs {
                copy_on_select: true,
                ..TerminalPrefs::default()
            },
            cx,
        );
    });
    drag_cells(cx, window, (0, 6), (0, 9));
    assert_eq!(
        clipboard_text(cx).as_deref(),
        Some("beta"),
        "with copy-on-select on, releasing a drag selection must copy automatically"
    );
}

#[gpui_kit::test]
fn double_click_selects_word_triple_click_selects_line_and_ctrl_shift_v_pastes(
    cx: &mut TestAppContext,
) {
    let DrawerRig {
        window, handles, ..
    } = open_drawer(cx);
    let handle = handles.lock().unwrap()[0].clone();
    handle.emit(b"first second third\r\n");
    cx.run_until_parked();

    // Double-click inside "second" (col 8).
    let pos = cell_point(cx, window, 0, 8, 0.5);
    {
        let mut visual = VisualTestContext::from_window(window, cx);
        visual.simulate_event(MouseDownEvent {
            position: pos,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        visual.simulate_mouse_up(pos, MouseButton::Left, Modifiers::default());
    }
    cx.run_until_parked();
    cx.simulate_keystrokes(window, "ctrl-shift-c");
    cx.run_until_parked();
    assert_eq!(
        clipboard_text(cx).as_deref(),
        Some("second"),
        "double-click must select the word under the pointer"
    );

    // Triple-click on row 0 selects the full line.
    {
        let mut visual = VisualTestContext::from_window(window, cx);
        visual.simulate_event(MouseDownEvent {
            position: pos,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 3,
            first_mouse: false,
        });
        visual.simulate_mouse_up(pos, MouseButton::Left, Modifiers::default());
    }
    cx.run_until_parked();
    cx.simulate_keystrokes(window, "ctrl-shift-c");
    cx.run_until_parked();
    assert!(
        clipboard_text(cx)
            .as_deref()
            .is_some_and(|text| text.trim() == "first second third"),
        "triple-click must select the full line, got {:?}",
        clipboard_text(cx)
    );

    // Enable bracketed paste and verify Ctrl+Shift+V frames pasted text.
    handle.emit(b"\x1b[?2004h");
    cx.run_until_parked();
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("pasted".to_owned())));
    cx.simulate_keystrokes(window, "ctrl-shift-v");
    cx.run_until_parked();
    assert_eq!(handle.written(), b"\x1b[200~pasted\x1b[201~");
}

fn right_click(cx: &mut TestAppContext, window: AnyWindowHandle, pos: Point<Pixels>) {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_mouse_down(pos, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(pos, MouseButton::Right, Modifiers::default());
    drop(visual);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn context_menu_copy_paste_select_all_and_clear_work(cx: &mut TestAppContext) {
    let DrawerRig {
        window,
        drawer,
        handles,
    } = open_drawer(cx);
    let handle = handles.lock().unwrap()[0].clone();
    handle.emit(b"line one\r\nline two\r\n");
    cx.run_until_parked();

    let pos = cell_point(cx, window, 0, 2, 0.5);
    right_click(cx, window, pos);

    // Copy must be disabled with no selection; click Select all.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let mut menu = window.within("terminal-context-menu");
        assert_eq!(menu.find("terminal-ctx-copy").disabled(), Some(true));
        menu.click("terminal-ctx-select-all", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Right-click again: Copy is now enabled and copies both lines.
    right_click(cx, window, pos);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let mut menu = window.within("terminal-context-menu");
        assert_ne!(menu.find("terminal-ctx-copy").disabled(), Some(true));
        menu.click("terminal-ctx-copy", cx);
        window.render_frame(cx);
    })
    .unwrap();
    let copied = clipboard_text(cx).unwrap_or_default();
    assert!(
        copied.contains("line one") && copied.contains("line two"),
        "Select all + Copy must copy visible lines, got {copied:?}"
    );

    // Paste from context menu writes clipboard text to PTY.
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("from-menu".to_owned())));
    right_click(cx, window, pos);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("terminal-context-menu")
            .click("terminal-ctx-paste", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(handle.written(), b"from-menu");

    // Clear from context menu empties grid rows.
    right_click(cx, window, pos);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("terminal-context-menu")
            .click("terminal-ctx-clear", cx);
        window.render_frame(cx);
    })
    .unwrap();
    let session = drawer.read_with(cx, |d, _| d.active_session().expect("session"));
    let lines = snapshot_lines(&session, cx);
    assert!(
        lines.iter().all(String::is_empty),
        "Clear must empty the terminal grid, got {lines:?}"
    );
}

#[gpui_kit::test]
fn bell_in_tab_mode_marks_inactive_tab_and_clears_when_activated(cx: &mut TestAppContext) {
    let DrawerRig {
        window,
        drawer,
        handles,
    } = open_drawer(cx);
    let sound_calls = Arc::new(AtomicUsize::new(0));
    let sound_counter = Arc::clone(&sound_calls);
    drawer.update(cx, |drawer, _| {
        drawer.set_bell_sound_hook(Rc::new(move || {
            sound_counter.fetch_add(1, Ordering::AcqRel);
        }));
    });

    // Spawn a second session (active becomes 1), then switch back to session 0.
    cx.simulate_keystrokes(window, "ctrl-shift-t");
    cx.run_until_parked();
    cx.simulate_keystrokes(window, "ctrl-shift-tab");
    cx.run_until_parked();

    // Emit BEL on the inactive second session (index 1).
    let second = handles.lock().unwrap()[1].clone();
    second.emit(b"\x07");
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let status = window
            .within("terminal-tabs")
            .try_find(("tab-status", 1usize))
            .expect("BEL on an inactive tab in Tab mode must show the bell dot");
        assert_eq!(status.label(), Some("Bell"));
    })
    .unwrap();
    assert_eq!(sound_calls.load(Ordering::Acquire), 0);

    // Visiting tab 1 clears the bell dot.
    cx.simulate_keystrokes(window, "ctrl-tab");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .within("terminal-tabs")
                .try_find(("tab-status", 1usize))
                .is_none(),
            "visiting the tab must clear its unread bell dot"
        );
    })
    .unwrap();

    drawer.update(cx, |drawer, cx| {
        drawer.set_prefs(
            TerminalPrefs {
                bell: TerminalBell::Off,
                ..TerminalPrefs::default()
            },
            cx,
        );
    });
    let first = handles.lock().unwrap()[0].clone();
    first.emit(b"\x07");
    cx.run_until_parked();
    assert_eq!(sound_calls.load(Ordering::Acquire), 0);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .within("terminal-tabs")
                .try_find(("tab-status", 0usize))
                .is_none()
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn bell_sound_mode_triggers_hook_and_coalesces_rapid_bursts(cx: &mut TestAppContext) {
    let DrawerRig {
        drawer, handles, ..
    } = open_drawer(cx);
    let sound_calls = Arc::new(AtomicUsize::new(0));
    let sound_counter = Arc::clone(&sound_calls);
    drawer.update(cx, |drawer, cx| {
        drawer.set_bell_sound_hook(Rc::new(move || {
            sound_counter.fetch_add(1, Ordering::AcqRel);
        }));
        drawer.set_prefs(
            TerminalPrefs {
                bell: TerminalBell::Sound,
                ..TerminalPrefs::default()
            },
            cx,
        );
    });

    let first = handles.lock().unwrap()[0].clone();
    first.emit(b"\x07");
    cx.run_until_parked();
    assert_eq!(sound_calls.load(Ordering::Acquire), 1);

    // Rapid second bell within cooldown must be coalesced (rate-limited).
    first.emit(b"\x07");
    cx.run_until_parked();
    assert_eq!(
        sound_calls.load(Ordering::Acquire),
        1,
        "rapid sound bells within cooldown must coalesce to one beep"
    );
}

#[gpui_kit::test]
fn ctrl_c_with_ctrl_c_copies_disabled_sends_etx_even_with_selection(cx: &mut TestAppContext) {
    let DrawerRig {
        window,
        drawer,
        handles,
    } = open_drawer(cx);
    drawer.update(cx, |drawer, cx| {
        drawer.set_prefs(
            TerminalPrefs {
                ctrl_c_copies: false,
                ..TerminalPrefs::default()
            },
            cx,
        );
    });
    let handle = handles.lock().unwrap()[0].clone();
    handle.emit(b"hello world\r\n");
    cx.run_until_parked();
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".to_owned())));

    drag_cells(cx, window, (0, 0), (0, 4));
    cx.simulate_keystrokes(window, "ctrl-c");
    cx.run_until_parked();

    assert_eq!(
        handle.written(),
        b"\x03",
        "Ctrl+C must send 0x03 when ctrl_c_copies is false, even with a selection"
    );
    assert_eq!(clipboard_text(cx).as_deref(), Some("sentinel"));
}

#[gpui_kit::test]
fn bell_on_active_tab_in_tab_mode_does_not_mark_tab(cx: &mut TestAppContext) {
    let DrawerRig {
        window,
        drawer,
        handles,
    } = open_drawer(cx);
    let sound_calls = Arc::new(AtomicUsize::new(0));
    let sound_counter = Arc::clone(&sound_calls);
    drawer.update(cx, |drawer, _| {
        drawer.set_bell_sound_hook(Rc::new(move || {
            sound_counter.fetch_add(1, Ordering::AcqRel);
        }));
    });

    let active = handles.lock().unwrap()[0].clone();
    active.emit(b"\x07");
    cx.run_until_parked();

    assert_eq!(sound_calls.load(Ordering::Acquire), 0);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .within("terminal-tabs")
                .try_find(("tab-status", 0usize))
                .is_none(),
            "BEL on the active tab in Tab mode must not mark a bell dot"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn drag_released_outside_grid_ends_selection_and_copies_when_enabled(cx: &mut TestAppContext) {
    let DrawerRig {
        window,
        drawer,
        handles,
    } = open_drawer(cx);
    drawer.update(cx, |drawer, cx| {
        drawer.set_prefs(
            TerminalPrefs {
                copy_on_select: true,
                ..TerminalPrefs::default()
            },
            cx,
        );
    });
    let handle = handles.lock().unwrap()[0].clone();
    handle.emit(b"hello world\r\n");
    cx.run_until_parked();
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("before".to_owned())));

    let start = cell_point(cx, window, 0, 0, 0.15);
    let end = cell_point(cx, window, 0, 4, 0.85);
    let outside = point(px(2.0), px(2.0));
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(outside, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();

    assert_eq!(
        clipboard_text(cx).as_deref(),
        Some("hello"),
        "releasing a drag outside the grid must finish the drag and honour copy_on_select"
    );
}
