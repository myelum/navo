//! Headless tests for P11: Settings -> Modules page (automotive & terminal toggles,
//! restart note for automotive only, keyboard/mouse parity, and terminal-off "Turn on…").

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Role, TestAppContext};
use navo_core::{AppState, Location, ProviderPath};
use navo_store::SettingsStore;
use tempfile::TempDir;

use super::{Change, FIELDS, Field, Section, Value, Values, stored_value};
use crate::window_view::{NavoWindow, SaveReport};

struct ModulesRig {
    _dir: TempDir,
    settings_path: std::path::PathBuf,
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
    saved: Arc<Mutex<Vec<Change>>>,
}

fn open_modules_rig(cx: &mut TestAppContext, initial: Values) -> ModulesRig {
    let dir = TempDir::new().expect("tempdir");
    let settings_path = dir.path().join("navo.toml");
    let (store, _) = SettingsStore::load(&settings_path);
    let store = Arc::new(Mutex::new(store));
    let saved: Arc<Mutex<Vec<Change>>> = Arc::default();
    let live_values = Arc::new(Mutex::new(initial.clone()));
    let saved_clone = Arc::clone(&saved);
    let store_clone = Arc::clone(&store);
    let live_clone = Arc::clone(&live_values);

    let fs = crate::window_view::tests::fake();
    let location = Location::local(ProviderPath::from_text(
        dir.path().to_string_lossy().as_ref(),
    ))
    .expect("local location");
    let mut options = crate::window_view::tests::options_for(fs, AppState::new(location));
    options.settings.values = initial;
    options.settings.save = Arc::new(move |changes| {
        saved_clone.lock().unwrap().extend_from_slice(changes);
        let mut store = store_clone.lock().unwrap();
        let mut values = live_clone.lock().unwrap();
        for change in changes {
            store
                .save_preserving_edits(change.key(), stored_value(change))
                .expect("save setting to toml");
            *values = values.with(change);
        }
        SaveReport::saved(values.clone())
    });

    let (window, view) = crate::window_view::tests::open_options(cx, options);
    crate::window_view::tests::settle(cx, &view);

    ModulesRig {
        _dir: dir,
        settings_path,
        window,
        view,
        saved,
    }
}

fn settings_window(cx: &TestAppContext, main: AnyWindowHandle) -> Option<AnyWindowHandle> {
    cx.windows().into_iter().find(|&window| window != main)
}

fn open_settings(cx: &mut TestAppContext, rig: &ModulesRig) -> AnyWindowHandle {
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        window.press("ctrl-,", cx);
    })
    .expect("navo window");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let settings = settings_window(cx, rig.window).expect("settings window must open");
    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("settings window");
    settings
}

fn modules_section_index(cx: &mut TestAppContext, settings: AnyWindowHandle) -> Option<usize> {
    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        (0..Section::ALL.len()).find(|&index| {
            window
                .try_find(("settings-section", index))
                .and_then(|found| found.label().map(str::to_owned))
                .as_deref()
                == Some("Modules")
        })
    })
    .expect("settings window")
}

fn row_index_by_key(key: &str) -> Option<usize> {
    FIELDS.iter().position(|spec| spec.key == key)
}

fn click_in(cx: &mut TestAppContext, window: AnyWindowHandle, id: impl Into<gpui_kit::ElementId>) {
    let id = id.into();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .expect("window");
    cx.run_until_parked();
}

fn press_in(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press(key, cx);
    })
    .expect("window");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn toggling_automotive_writes_modules_automotive_false_and_shows_restart_note(
    cx: &mut TestAppContext,
) {
    let rig = open_modules_rig(cx, Values::default());
    let settings = open_settings(cx, &rig);

    let modules_idx = modules_section_index(cx, settings)
        .expect("Modules must be a live section tab in Settings nav");
    let automotive_row =
        row_index_by_key("modules.automotive").expect("modules.automotive field must exist");
    let terminal_row =
        row_index_by_key("modules.terminal").expect("modules.terminal field must exist");

    click_in(cx, settings, ("settings-section", modules_idx));

    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("settings-section", modules_idx)).selected(),
            Some(true),
            "Modules tab must become selected on click"
        );
        let auto_item = window.find(("settings-row", automotive_row));
        assert_eq!(auto_item.label(), Some("Automotive and embedded viewers"));
        assert_eq!(auto_item.value(), Some("On"));
        assert!(
            window
                .try_find(("settings-module-desc", automotive_row))
                .is_some(),
            "Automotive row must show a 1-line description"
        );
        let term_item = window.find(("settings-row", terminal_row));
        assert_eq!(term_item.label(), Some("Terminal"));
        assert_eq!(term_item.value(), Some("Off"));
        assert!(
            window
                .try_find(("settings-module-desc", terminal_row))
                .is_some(),
            "Terminal row must show a 1-line description"
        );
        assert!(
            window
                .try_find("settings-module-automotive-restart")
                .is_none(),
            "Restart note must not show before changing automotive"
        );
    })
    .expect("settings window");

    // Keyboard parity: Down moves to Terminal, Up moves back to Automotive, Space toggles.
    press_in(cx, settings, "down");
    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("settings-row", terminal_row)).selected(),
            Some(true)
        );
    })
    .expect("settings window");
    press_in(cx, settings, "up");
    press_in(cx, settings, "space");

    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        let restart = window
            .try_find("settings-module-automotive-restart")
            .expect("Restart note must show after toggling automotive");
        assert_eq!(restart.role(), Some(Role::Status));
        assert_eq!(restart.label(), Some("Restart Navo to apply"));
        assert_eq!(
            window.find(("settings-row", automotive_row)).value(),
            Some("Off")
        );
    })
    .expect("settings window");

    let (reloaded, _) = SettingsStore::load(&rig.settings_path);
    assert!(
        !reloaded.current().modules.is_on("automotive"),
        "toggling automotive must write [modules] automotive = false"
    );
    let toml_text = std::fs::read_to_string(&rig.settings_path).expect("read navo.toml");
    assert!(
        toml_text.contains("[modules]") && toml_text.contains("automotive = false"),
        "navo.toml must contain [modules] automotive = false, got:\n{toml_text}"
    );
}

#[gpui_kit::test]
fn toggling_terminal_writes_modules_terminal_true_without_restart_note(cx: &mut TestAppContext) {
    let rig = open_modules_rig(cx, Values::default());
    let settings = open_settings(cx, &rig);

    let modules_idx = modules_section_index(cx, settings)
        .expect("Modules must be a live section tab in Settings nav");
    let terminal_row = Field::ModuleTerminal.index();

    click_in(cx, settings, ("settings-section", modules_idx));
    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        window
            .within(("settings-row", terminal_row))
            .click("settings-toggle", cx);
    })
    .expect("settings window");
    cx.run_until_parked();

    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("settings-row", terminal_row)).value(),
            Some("On"),
            "Terminal toggle must switch to On immediately"
        );
        assert!(
            window
                .try_find("settings-module-automotive-restart")
                .is_none(),
            "Toggling Terminal must NOT show a restart note"
        );
    })
    .expect("settings window");

    let (reloaded, _) = SettingsStore::load(&rig.settings_path);
    assert!(
        reloaded.current().modules.is_on("terminal"),
        "toggling terminal must write [modules] terminal = true"
    );
    assert!(
        rig.saved.lock().unwrap().iter().any(
            |change| change.field == Field::ModuleTerminal && change.value == Value::Flag(true)
        ),
        "expected Change for Field::ModuleTerminal = true"
    );
}

#[gpui_kit::test]
fn terminal_off_notice_turn_on_enables_and_persists_terminal_module(cx: &mut TestAppContext) {
    let rig = open_modules_rig(cx, Values::default());

    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("navo window");
    cx.simulate_keystrokes(rig.window, "ctrl-`");
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("terminal-off-notice").is_some(),
            "Ctrl+` with terminal off must show terminal-off-notice"
        );
        window
            .within("terminal-off-notice")
            .click("terminal-off-turn-on", cx);
        window.render_frame(cx);
    })
    .expect("navo window");
    cx.run_until_parked();

    assert!(
        rig.view.read_with(cx, |view, _| view.is_terminal_open()),
        "Turn on must enable the terminal module and open the drawer directly"
    );
    let (reloaded, _) = SettingsStore::load(&rig.settings_path);
    assert!(
        reloaded.current().modules.is_on("terminal"),
        "Turn on in the terminal-off notice must persist [modules] terminal = true"
    );
}

#[gpui_kit::test]
fn opening_settings_at_module_terminal_selects_terminal_switch_on_modules_page(
    cx: &mut TestAppContext,
) {
    let rig = open_modules_rig(cx, Values::default());

    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        rig.view.update(cx, |view, cx| {
            view.open_settings_at(Field::ModuleTerminal, window, cx);
        });
        window.render_frame(cx);
    })
    .expect("navo window");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();

    let settings = settings_window(cx, rig.window).expect("open_settings_at must open Settings");
    let modules_idx = modules_section_index(cx, settings)
        .expect("Modules must be a live section tab in Settings nav");
    let terminal_row = Field::ModuleTerminal.index();

    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("settings-section", modules_idx)).selected(),
            Some(true),
            "open_settings_at(ModuleTerminal) must open Settings directly on the Modules page"
        );
        let row = window.find(("settings-row", terminal_row));
        assert_eq!(
            row.selected(),
            Some(true),
            "Terminal row must be selected when opened at ModuleTerminal"
        );
        let switch = window
            .within(("settings-row", terminal_row))
            .find("settings-toggle");
        assert!(switch.visible(), "Terminal toggle switch must be visible");
        assert_eq!(switch.role(), Some(Role::Switch));
        window.press("space", cx);
        window.render_frame(cx);
    })
    .expect("settings window");
    cx.run_until_parked();

    let (reloaded, _) = SettingsStore::load(&rig.settings_path);
    assert!(
        reloaded.current().modules.is_on("terminal"),
        "pressing Space on the Terminal switch must enable [modules] terminal = true"
    );
}

fn section_index_by_label(
    cx: &mut TestAppContext,
    settings: AnyWindowHandle,
    target: &str,
) -> Option<usize> {
    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        (0..Section::ALL.len()).find(|&index| {
            window
                .try_find(("settings-section", index))
                .and_then(|found| found.label().map(str::to_owned))
                .as_deref()
                == Some(target)
        })
    })
    .expect("settings window")
}

#[gpui_kit::test]
fn terminal_settings_page_hidden_when_off_and_appears_immediately_when_turned_on(
    cx: &mut TestAppContext,
) {
    let rig = open_modules_rig(cx, Values::default());
    let settings = open_settings(cx, &rig);

    assert!(
        section_index_by_label(cx, settings, "Terminal").is_none(),
        "Terminal settings page must be absent from nav while module is off"
    );

    let modules_idx = modules_section_index(cx, settings)
        .expect("Modules must be a live section tab in Settings nav");
    let terminal_row = Field::ModuleTerminal.index();
    click_in(cx, settings, ("settings-section", modules_idx));

    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        window
            .within(("settings-row", terminal_row))
            .click("settings-toggle", cx);
    })
    .expect("settings window");
    cx.run_until_parked();

    let terminal_idx = section_index_by_label(cx, settings, "Terminal")
        .expect("Terminal settings page must appear immediately without restart");
    click_in(cx, settings, ("settings-section", terminal_idx));

    let shell_row = row_index_by_key("terminal.shell").expect("terminal.shell must exist");
    let scheme_row = row_index_by_key("terminal.scheme").expect("terminal.scheme must exist");
    let scrollback_row =
        row_index_by_key("terminal.scrollback").expect("terminal.scrollback must exist");

    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(("settings-row", shell_row)).is_some(),
            "Terminal page must list shell setting"
        );
        assert!(
            window.try_find(("settings-row", scrollback_row)).is_some(),
            "Terminal page must list scrollback setting"
        );
    })
    .expect("settings window");

    click_in(cx, settings, ("settings-row", scheme_row));
    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("settings-terminal-preview").is_some(),
            "focusing terminal.scheme must render live terminal preview in inspector"
        );
    })
    .expect("settings window");
}

fn click_terminal_module_toggle(cx: &mut TestAppContext, settings: AnyWindowHandle) {
    let terminal_row = Field::ModuleTerminal.index();
    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        window
            .within(("settings-row", terminal_row))
            .click("settings-toggle", cx);
    })
    .expect("settings window");
    cx.run_until_parked();
}

fn open_running_terminal_rig(cx: &mut TestAppContext) -> (ModulesRig, navo_term::FakeHandle) {
    let initial = Values::default().with(&Change {
        field: Field::ModuleTerminal,
        value: Value::Flag(true),
    });
    let rig = open_modules_rig(cx, initial);
    let handle_slot: Arc<Mutex<Option<navo_term::FakeHandle>>> = Arc::new(Mutex::new(None));
    let capture = Arc::clone(&handle_slot);
    rig.view.update(cx, |view, _| {
        view.set_terminal_spawner(std::rc::Rc::new(move |size, cx| {
            let (session, handle) = crate::terminal::TerminalSession::with_fake(size, cx);
            *capture.lock().unwrap() = Some(handle);
            session
        }));
    });
    cx.update_window(rig.window, |_, window, cx| window.render_frame(cx))
        .expect("navo window");
    cx.simulate_keystrokes(rig.window, "ctrl-`");
    cx.update_window(rig.window, |_, window, cx| window.render_frame(cx))
        .expect("navo window");
    let fake_handle = handle_slot
        .lock()
        .unwrap()
        .clone()
        .expect("fake terminal backend must be running");
    (rig, fake_handle)
}

#[gpui_kit::test]
fn disabling_terminal_module_with_running_session_confirms_before_closing(cx: &mut TestAppContext) {
    let (rig, fake_handle) = open_running_terminal_rig(cx);
    assert!(!fake_handle.is_dropped());

    let settings = open_settings(cx, &rig);
    let modules_idx = modules_section_index(cx, settings).expect("Modules tab");
    let terminal_row = Field::ModuleTerminal.index();
    click_in(cx, settings, ("settings-section", modules_idx));
    click_terminal_module_toggle(cx, settings);

    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find("settings-module-terminal-confirm")
                .is_some()
        );
        assert_eq!(
            window.find(("settings-row", terminal_row)).value(),
            Some("On")
        );
    })
    .expect("settings window");
    assert!(!fake_handle.is_dropped());

    click_in(cx, settings, "settings-module-terminal-confirm-cancel");
    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find("settings-module-terminal-confirm")
                .is_none()
        );
        assert_eq!(
            window.find(("settings-row", terminal_row)).value(),
            Some("On")
        );
    })
    .expect("settings window");
    assert!(!fake_handle.is_dropped());

    click_terminal_module_toggle(cx, settings);
    click_in(cx, settings, "settings-module-terminal-confirm-yes");
    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find("settings-module-terminal-confirm")
                .is_none()
        );
        assert_eq!(
            window.find(("settings-row", terminal_row)).value(),
            Some("Off")
        );
    })
    .expect("settings window");
    assert!(fake_handle.is_dropped());
    assert!(section_index_by_label(cx, settings, "Terminal").is_none());
}

#[gpui_kit::test]
fn confirming_disable_terminal_via_keyboard_enter_closes_session(cx: &mut TestAppContext) {
    let (rig, fake_handle) = open_running_terminal_rig(cx);
    let settings = open_settings(cx, &rig);
    let modules_idx = modules_section_index(cx, settings).expect("Modules tab");
    let terminal_row = Field::ModuleTerminal.index();
    click_in(cx, settings, ("settings-section", modules_idx));
    click_terminal_module_toggle(cx, settings);

    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find("settings-module-terminal-confirm")
                .is_some()
        );
    })
    .expect("settings window");

    press_in(cx, settings, "enter");

    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find("settings-module-terminal-confirm")
                .is_none(),
            "Enter while confirming must confirm and dismiss the prompt"
        );
        assert_eq!(
            window.find(("settings-row", terminal_row)).value(),
            Some("Off"),
            "Enter must disable the terminal module"
        );
    })
    .expect("settings window");
    assert!(
        fake_handle.is_dropped(),
        "Enter confirm must shut down the running terminal session"
    );
}

#[gpui_kit::test]
fn undoing_terminal_enable_with_running_session_and_confirming_leaves_no_duplicate_undo(
    cx: &mut TestAppContext,
) {
    let rig = open_modules_rig(cx, Values::default());
    let handle_slot: Arc<Mutex<Option<navo_term::FakeHandle>>> = Arc::new(Mutex::new(None));
    let capture = Arc::clone(&handle_slot);
    rig.view.update(cx, |view, _| {
        view.set_terminal_spawner(std::rc::Rc::new(move |size, cx| {
            let (session, handle) = crate::terminal::TerminalSession::with_fake(size, cx);
            *capture.lock().unwrap() = Some(handle);
            session
        }));
    });

    // Enable Terminal inside Settings so undo stack has [Flag(false)].
    let settings = open_settings(cx, &rig);
    let modules_idx = modules_section_index(cx, settings).expect("Modules tab");
    let terminal_row = Field::ModuleTerminal.index();
    click_in(cx, settings, ("settings-section", modules_idx));
    click_terminal_module_toggle(cx, settings);

    // Start a live session in the main window.
    cx.update_window(rig.window, |_, window, cx| window.render_frame(cx))
        .expect("navo window");
    cx.simulate_keystrokes(rig.window, "ctrl-`");
    cx.update_window(rig.window, |_, window, cx| window.render_frame(cx))
        .expect("navo window");
    let fake_handle = handle_slot
        .lock()
        .unwrap()
        .clone()
        .expect("fake terminal must start");

    // Undo in Settings triggers confirmation; confirming must consume the undo entry cleanly.
    press_in(cx, settings, "ctrl-z");
    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find("settings-module-terminal-confirm")
                .is_some()
        );
    })
    .expect("settings window");

    click_in(cx, settings, "settings-module-terminal-confirm-yes");
    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(("settings-row", terminal_row)).value(), Some("Off"));
        assert!(
            window.try_find("settings-status-undo").is_none(),
            "confirming an undo-triggered disable must consume the undo entry rather than pushing a duplicate"
        );
    })
    .expect("settings window");
    assert!(fake_handle.is_dropped());
}

#[gpui_kit::test]
fn reopening_settings_after_external_terminal_disable_clamps_stale_terminal_row(
    cx: &mut TestAppContext,
) {
    let initial = Values::default().with(&Change {
        field: Field::ModuleTerminal,
        value: Value::Flag(true),
    });
    let rig = open_modules_rig(cx, initial);
    let settings = open_settings(cx, &rig);

    let terminal_idx =
        section_index_by_label(cx, settings, "Terminal").expect("Terminal tab must exist");
    click_in(cx, settings, ("settings-section", terminal_idx));
    let scheme_row = row_index_by_key("terminal.scheme").expect("terminal.scheme");
    click_in(cx, settings, ("settings-row", scheme_row));
    assert_eq!(
        super::section_of(rig.view.read_with(cx, |v, _| v.settings_row())),
        Section::Terminal
    );

    // Close Settings, then externally disable modules.terminal (simulating navo.toml edit).
    press_in(cx, settings, "escape");
    cx.run_until_parked();
    cx.update_window(rig.window, |_, window, cx| {
        rig.view.update(cx, |v, cx| {
            v.replace_test_values(Values::default(), window, cx);
        });
    })
    .expect("navo window");

    // Reopen Settings: stale Section::Terminal row must be clamped off the hidden section.
    let reopened = open_settings(cx, &rig);
    let row = rig.view.read_with(cx, |v, _| v.settings_row());
    assert_ne!(
        super::section_of(row),
        Section::Terminal,
        "reopening Settings after external terminal disable must clamp stale Section::Terminal row"
    );
    let _ = reopened;
}

#[gpui_kit::test]
fn module_toggle_switches_vertically_center_and_align_horizontally(cx: &mut TestAppContext) {
    use gpui_kit::px;

    let rig = open_modules_rig(cx, Values::default());
    let settings = open_settings(cx, &rig);
    let modules_idx = modules_section_index(cx, settings)
        .expect("Modules must be a live section tab in Settings nav");
    let automotive_row = Field::ModuleAutomotive.index();
    let terminal_row = Field::ModuleTerminal.index();
    click_in(cx, settings, ("settings-section", modules_idx));

    cx.update_window(settings, |_, window, cx| {
        window.render_frame(cx);
        let auto_row = window.find(("settings-row", automotive_row)).bounds();
        let auto_ctrl = window.find(("settings-control", automotive_row)).bounds();
        let auto_switch = window
            .within(("settings-row", automotive_row))
            .find("settings-toggle")
            .bounds();
        let term_row = window.find(("settings-row", terminal_row)).bounds();
        let term_ctrl = window.find(("settings-control", terminal_row)).bounds();
        let term_switch = window
            .within(("settings-row", terminal_row))
            .find("settings-toggle")
            .bounds();

        let auto_dy = (auto_ctrl.center().y - auto_row.center().y).abs();
        assert!(
            auto_dy <= px(1.),
            "Automotive control must be vertically centered in its two-line row: ctrl={auto_ctrl:?} row={auto_row:?} dy={auto_dy:?}"
        );
        let term_dy = (term_ctrl.center().y - term_row.center().y).abs();
        assert!(
            term_dy <= px(1.),
            "Terminal control must be vertically centered in its two-line row: ctrl={term_ctrl:?} row={term_row:?} dy={term_dy:?}"
        );
        let top_gap = auto_switch.top() - auto_row.top();
        let bottom_gap = auto_row.bottom() - auto_switch.bottom();
        assert!(
            (top_gap - bottom_gap).abs() <= px(1.),
            "Automotive switch vertical margins must be symmetric: top={top_gap:?} bottom={bottom_gap:?}"
        );
        assert!(
            (auto_switch.right() - term_switch.right()).abs() <= px(0.5)
                && (auto_switch.left() - term_switch.left()).abs() <= px(0.5),
            "Focused On switch and unfocused Off switch must align horizontally: auto={auto_switch:?} term={term_switch:?}"
        );
    })
    .expect("settings window");
}
