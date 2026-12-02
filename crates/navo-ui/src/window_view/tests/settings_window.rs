use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, TestAppContext, VisualTestContext,
    WindowBounds, WindowOptions, point, px, size,
};
use navo_core::AppState;

use super::super::find_window::test_raw_handle;
use super::super::{
    FindHooks, NavoWindow, OpenRequest, OpenSender, RawWindowHandle, ResidentHooks, SaveReport,
    WindowShown, open_requests,
};
use super::{close_in, fake, open_options, options_for, settle, two_panes};
use crate::settings::{Change, FIELDS, Field, Section, Value, Values};
use crate::tokens::Density;

type Saves = Arc<Mutex<Vec<Change>>>;
type OwnerCalls = Arc<Mutex<Vec<(String, String)>>>;
type ShownCalls = Arc<Mutex<Vec<(Option<String>, bool)>>>;

fn raw_tag(handle: RawWindowHandle) -> String {
    format!("{handle:?}")
}

struct TrayResident;

impl ResidentHooks for TrayResident {
    fn apply(&self, _: &Values) {}
    fn key_taken(&self) -> bool {
        false
    }
    fn clipboard_key_taken(&self) -> bool {
        false
    }
    fn has_tray(&self) -> bool {
        true
    }
}

struct Rig {
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
    saves: Saves,
    owner_calls: OwnerCalls,
    shown_calls: ShownCalls,
    sender: Option<OpenSender>,
}

fn rig_with(
    cx: &mut TestAppContext,
    owner_repaired: bool,
    shown_result: Option<bool>,
    keep_in_tray: bool,
) -> Rig {
    let fs = fake();
    let state = two_panes(&fs);
    let mut options = options_for(fs, state);
    let saves: Saves = Arc::default();
    let recorded = saves.clone();
    let base = options.settings.values.clone();
    options.settings.save = Arc::new(move |changes| {
        recorded.lock().expect("saves").extend_from_slice(changes);
        let values = changes.iter().fold(base.clone(), |all, one| all.with(one));
        SaveReport::saved(values)
    });
    if keep_in_tray {
        options.settings.values = options.settings.values.with(&Change {
            field: Field::KeepInTray,
            value: Value::Flag(true),
        });
        options.open.resident = Some(Rc::new(TrayResident));
    }
    let owner_calls: OwnerCalls = Arc::default();
    let recorded_owners = owner_calls.clone();
    options.search.find = FindHooks {
        ensure_owner: Arc::new(move |settings_raw, navo_raw| {
            recorded_owners
                .lock()
                .expect("owner calls")
                .push((raw_tag(settings_raw), raw_tag(navo_raw)));
            owner_repaired
        }),
        ..FindHooks::none()
    };
    let shown_calls: ShownCalls = Arc::default();
    if let Some(succeeds) = shown_result {
        let recorded_shown = shown_calls.clone();
        let hook: WindowShown = Arc::new(move |raw, shown| {
            recorded_shown
                .lock()
                .expect("shown calls")
                .push((raw.map(raw_tag), shown));
            succeeds
        });
        options.open.window_shown = Some(hook);
    }
    let sender = if keep_in_tray {
        let (sender, inbox) = open_requests();
        options.open.inbox = Some(inbox);
        Some(sender)
    } else {
        None
    };
    let (window, view) = open_options(cx, options);
    settle(cx, &view);
    Rig {
        window,
        view,
        saves,
        owner_calls,
        shown_calls,
        sender,
    }
}

fn rig(cx: &mut TestAppContext, owner_repaired: bool) -> Rig {
    rig_with(cx, owner_repaired, None, false)
}

fn open_settings(cx: &mut TestAppContext, rig: &Rig) {
    let view = rig.view.clone();
    cx.update_window(rig.window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings_window(window, cx));
    })
    .expect("navo window");
    cx.run_until_parked();
}

fn settings_window(rig: &Rig, cx: &TestAppContext) -> Option<AnyWindowHandle> {
    rig.view
        .read_with(cx, |view, _| view.settings.host.window_handle())
}

fn press_settings(cx: &mut TestAppContext, handle: AnyWindowHandle, key: &str) {
    press_without_parking(cx, handle, key);
    cx.run_until_parked();
}

fn press_without_parking(cx: &mut TestAppContext, handle: AnyWindowHandle, key: &str) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press(key, cx);
    })
    .expect("settings window");
}

#[gpui_kit::test]
fn opening_twice_keeps_one_window_and_focuses_the_existing(cx: &mut TestAppContext) {
    let rig = rig(cx, false);
    assert_eq!(cx.windows().len(), 1);

    open_settings(cx, &rig);
    assert_eq!(cx.windows().len(), 2);
    let first = settings_window(&rig, cx).expect("settings window handle");

    VisualTestContext::from_window(first, cx).deactivate_window();
    cx.run_until_parked();
    let active_before = cx
        .update_window(first, |_, window, _| window.is_window_active())
        .expect("settings window");
    assert!(!active_before);

    open_settings(cx, &rig);
    assert_eq!(cx.windows().len(), 2);
    assert_eq!(settings_window(&rig, cx), Some(first));
    let active_after = cx
        .update_window(first, |_, window, _| window.is_window_active())
        .expect("settings window");
    assert!(active_after);
}

fn row_of(field: Field) -> usize {
    FIELDS
        .iter()
        .position(|spec| spec.field == field)
        .expect("every field has a row")
}

fn go_to(cx: &mut TestAppContext, rig: &Rig, handle: AnyWindowHandle, field: Field) {
    for _ in 0..FIELDS.len() * 2 {
        if rig.view.read_with(cx, |view, _| view.settings_row()) == row_of(field) {
            return;
        }
        press_settings(cx, handle, "down");
    }
    panic!("{field:?} is not reachable with the down key");
}

#[gpui_kit::test]
fn down_moves_the_row_and_right_changes_a_value_navo_keeps(cx: &mut TestAppContext) {
    let rig = rig(cx, false);
    open_settings(cx, &rig);
    let handle = settings_window(&rig, cx).expect("settings window handle");
    let start = rig.view.read_with(cx, |view, _| view.settings_row());

    press_settings(cx, handle, "down");
    let moved = rig.view.read_with(cx, |view, _| view.settings_row());
    assert_ne!(start, moved, "the down key moves the focused row");

    go_to(cx, &rig, handle, Field::Density);
    let before = rig.view.read_with(cx, |view, _| view.values.density());
    press_settings(cx, handle, "right");
    let after = rig.view.read_with(cx, |view, _| view.values.density());
    assert_ne!(before, after);
    assert_eq!(after, Density::Comfortable);
    let saved = rig.saves.lock().expect("saves").clone();
    assert_eq!(saved.last(), Some(&Change::density(Density::Comfortable)));
}

#[gpui_kit::test]
fn a_save_settling_after_close_still_reaches_the_saver(cx: &mut TestAppContext) {
    let rig = rig(cx, false);
    open_settings(cx, &rig);
    let handle = settings_window(&rig, cx).expect("settings window handle");

    // Change a value, then close the Settings window before the save settles.
    press_without_parking(cx, handle, "right");
    let view = rig.view.clone();
    cx.update_window(rig.window, |_, window, cx| {
        view.update(cx, |view, cx| view.close_settings_window(window, cx));
    })
    .expect("navo window");
    cx.run_until_parked();

    assert_eq!(cx.windows().len(), 1);
    assert_eq!(settings_window(&rig, cx), None);
    let saved = rig.saves.lock().expect("saves").clone();
    assert!(!saved.is_empty(), "the save never reached the saver");
    // The settle ran on Navo's window: a spawn on the dead Settings window would stay busy.
    let (busy, theme) = rig.view.read_with(cx, |view, _| {
        (view.saver.is_busy(), view.values.get(Field::Theme).clone())
    });
    assert!(!busy);
    let saved_theme = saved
        .iter()
        .find(|change| change.field == Field::Theme)
        .map(|change| change.value.clone());
    assert_eq!(saved_theme, Some(theme));
}

#[gpui_kit::test]
fn ensure_owner_hook_is_called_once_on_open_with_settings_and_navo_handles(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx, true);
    open_settings(cx, &rig);
    let handle = settings_window(&rig, cx).expect("settings window handle");

    let calls = rig.owner_calls.lock().expect("owner calls").clone();
    assert_eq!(
        calls,
        vec![(
            raw_tag(test_raw_handle(handle)),
            raw_tag(test_raw_handle(rig.window))
        )]
    );
    assert_ne!(calls[0].0, calls[0].1);

    open_settings(cx, &rig);
    assert_eq!(rig.owner_calls.lock().expect("owner calls").len(), 1);
}

#[gpui_kit::test]
fn ctrl_k_inside_settings_opens_nothing(cx: &mut TestAppContext) {
    let rig = rig(cx, false);
    open_settings(cx, &rig);
    let handle = settings_window(&rig, cx).expect("settings window handle");

    press_settings(cx, handle, "ctrl-k");
    assert!(
        !rig.view
            .read_with(cx, |view, _| view.command_center.is_open())
    );
    assert_eq!(cx.windows().len(), 2);
    assert_eq!(settings_window(&rig, cx), Some(handle));
}

#[gpui_kit::test]
fn rapid_double_open_before_defer_keeps_one_settings_window(cx: &mut TestAppContext) {
    let rig = rig(cx, false);
    assert_eq!(cx.windows().len(), 1);

    let view = rig.view.clone();
    cx.update_window(rig.window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.open_settings_window(window, cx);
            view.open_settings_window(window, cx);
        });
    })
    .expect("navo window");
    cx.run_until_parked();

    assert_eq!(cx.windows().len(), 2);
    assert!(settings_window(&rig, cx).is_some());
}

#[gpui_kit::test]
fn ctrl_comma_inside_settings_closes_the_window_and_clears_host(cx: &mut TestAppContext) {
    let rig = rig(cx, false);
    open_settings(cx, &rig);
    let handle = settings_window(&rig, cx).expect("settings window handle");
    assert_eq!(cx.windows().len(), 2);

    press_settings(cx, handle, "ctrl-,");

    assert!(
        !rig.view
            .read_with(cx, |view, _| view.settings.host.is_open())
    );
    assert_eq!(cx.windows().len(), 1);
}

#[gpui_kit::test]
fn closing_settings_releases_its_view_and_navo_observer(cx: &mut TestAppContext) {
    let rig = rig(cx, false);
    open_settings(cx, &rig);
    let handle = settings_window(&rig, cx).expect("settings window handle");
    let content = cx
        .update_window(handle, |_, window, cx| {
            let root = window.root::<gpui_kit::base::Root>()??;
            Some(root.read(cx).view().clone().downgrade())
        })
        .expect("settings window")
        .expect("settings root view");

    press_settings(cx, handle, "ctrl-,");
    rig.view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();

    assert!(
        content.upgrade().is_none(),
        "the Settings view (and its Navo observer) must drop with its window"
    );
    assert!(
        !rig.view
            .read_with(cx, |view, _| view.settings.host.is_open())
    );
}

fn shows_in(cx: &mut TestAppContext, handle: AnyWindowHandle, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some_and(|found| found.visible())
    })
    .expect("settings window")
}

fn shows_row_in(cx: &mut TestAppContext, handle: AnyWindowHandle, field: Field) -> bool {
    shows_in(cx, handle, ("settings-row", row_of(field)))
}

fn click_settings(cx: &mut TestAppContext, handle: AnyWindowHandle, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .expect("settings window");
    cx.run_until_parked();
}

fn type_settings(cx: &mut TestAppContext, handle: AnyWindowHandle, text: &str) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input(text, cx);
    })
    .expect("settings window");
    cx.run_until_parked();
}

fn find_text_in(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.find("settings-find").value().map(str::to_owned)
    })
    .expect("settings window")
}

#[gpui_kit::test]
fn find_filters_rows_inside_settings_window_and_escape_clears_before_closing(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx, false);
    open_settings(cx, &rig);
    let handle = settings_window(&rig, cx).expect("settings window handle");
    assert!(shows_in(cx, handle, "settings-find"));

    press_settings(cx, handle, "ctrl-f");
    type_settings(cx, handle, "git");
    assert!(shows_row_in(cx, handle, Field::GitBadges));
    assert!(!shows_row_in(cx, handle, Field::TerminalProvider));
    assert!(!shows_row_in(cx, handle, Field::Theme));

    press_settings(cx, handle, "escape");
    assert_eq!(cx.windows().len(), 2);
    assert_eq!(settings_window(&rig, cx), Some(handle));
    assert_eq!(find_text_in(cx, handle).as_deref(), Some(""));
    assert!(shows_row_in(cx, handle, Field::TerminalProvider));

    press_settings(cx, handle, "escape");
    assert_eq!(cx.windows().len(), 1);
    assert_eq!(settings_window(&rig, cx), None);
}

#[gpui_kit::test]
fn enter_in_typed_edit_inside_settings_window_saves_and_updates_values(cx: &mut TestAppContext) {
    let rig = rig(cx, false);
    open_settings(cx, &rig);
    let handle = settings_window(&rig, cx).expect("settings window handle");

    go_to(cx, &rig, handle, Field::Font);
    press_settings(cx, handle, "enter");
    assert!(shows_in(cx, handle, "settings-input"));

    press_settings(cx, handle, "ctrl-a");
    type_settings(cx, handle, "Archivo");
    press_settings(cx, handle, "enter");

    assert!(!shows_in(cx, handle, "settings-input"));
    let saved = rig.saves.lock().expect("saves").clone();
    assert_eq!(saved.last(), Some(&Change::text(Field::Font, "Archivo")));
    let value = rig
        .view
        .read_with(cx, |view, _| view.values.get(Field::Font).clone());
    assert_eq!(value, Value::Text("Archivo".into()));
    assert!(!rig.view.read_with(cx, |view, _| view.saver.is_busy()));
}

#[gpui_kit::test]
fn keybinding_recording_inside_settings_window_stops_propagation_and_saves_combo(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx, false);
    open_settings(cx, &rig);
    let handle = settings_window(&rig, cx).expect("settings window handle");

    // Field::SummonKey is Windows-only in Filter, so start recording directly as in settings_status.
    let view = rig.view.clone();
    cx.update_window(rig.window, |_, window, cx| {
        view.update(cx, |view, cx| view.start_edit(Field::SummonKey, window, cx));
    })
    .expect("navo window");
    cx.run_until_parked();
    assert!(shows_in(cx, handle, "settings-record"));

    // Unmodified key is captured by on_key_down (with synchronous stop_propagation) and refused.
    press_settings(cx, handle, "k");
    assert_eq!(cx.windows().len(), 2);
    assert!(shows_in(cx, handle, "settings-edit-error"));
    assert!(shows_in(cx, handle, "settings-record"));

    press_settings(cx, handle, "ctrl-alt-k");
    assert!(!shows_in(cx, handle, "settings-record"));
    let saved = rig.saves.lock().expect("saves").clone();
    assert_eq!(
        saved.last(),
        Some(&Change::text(Field::SummonKey, "Ctrl+Alt+K"))
    );
    let value = rig
        .view
        .read_with(cx, |view, _| view.values.get(Field::SummonKey).clone());
    assert_eq!(value, Value::Text("Ctrl+Alt+K".into()));

    // CancelEdit action on SettingsField cancels recording without closing SettingsWindow.
    cx.update_window(rig.window, |_, window, cx| {
        view.update(cx, |view, cx| view.start_edit(Field::SummonKey, window, cx));
    })
    .expect("navo window");
    cx.run_until_parked();
    assert!(shows_in(cx, handle, "settings-record"));
    press_settings(cx, handle, "escape");
    assert!(!shows_in(cx, handle, "settings-record"));
    assert_eq!(cx.windows().len(), 2);
    assert_eq!(settings_window(&rig, cx), Some(handle));
}

#[gpui_kit::test]
fn closing_and_reopening_settings_window_recreates_find_bound_to_new_window(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx, false);
    open_settings(cx, &rig);
    let first = settings_window(&rig, cx).expect("first settings window");

    press_settings(cx, first, "ctrl-f");
    type_settings(cx, first, "git");
    assert!(shows_row_in(cx, first, Field::GitBadges));
    assert!(!shows_row_in(cx, first, Field::TerminalProvider));

    press_settings(cx, first, "ctrl-,");
    assert_eq!(cx.windows().len(), 1);
    assert_eq!(settings_window(&rig, cx), None);

    open_settings(cx, &rig);
    let second = settings_window(&rig, cx).expect("reopened settings window");
    assert_ne!(second, first);
    assert_eq!(find_text_in(cx, second).as_deref(), Some(""));
    assert!(shows_row_in(cx, second, Field::TerminalProvider));

    press_settings(cx, second, "ctrl-f");
    type_settings(cx, second, "appearance.density");
    assert!(shows_row_in(cx, second, Field::Density));
    assert!(!shows_row_in(cx, second, Field::GitBadges));
}

#[gpui_kit::test]
fn shortcuts_page_inside_settings_window_records_with_enter_and_cancels_with_escape(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx, false);
    open_settings(cx, &rig);
    let handle = settings_window(&rig, cx).expect("settings window handle");

    let keyboard = Section::ALL
        .iter()
        .position(|page| *page == Section::Keyboard)
        .expect("Keyboard section");
    click_settings(cx, handle, ("settings-section", keyboard));
    click_settings(cx, handle, "settings-keyboard-shortcuts");

    assert!(
        rig.view
            .read_with(cx, |view, _| view.is_showing_shortcuts())
    );
    assert!(shows_in(cx, handle, "shortcuts-page"));
    let page = rig
        .view
        .read_with(cx, |view, _| view.shortcuts_page())
        .expect("shortcuts page");

    press_settings(cx, handle, "enter");
    assert!(page.read_with(cx, |page, _| page.is_recording()));

    press_settings(cx, handle, "escape");
    assert!(!page.read_with(cx, |page, _| page.is_recording()));
    assert_eq!(cx.windows().len(), 2);
    assert_eq!(settings_window(&rig, cx), Some(handle));

    press_settings(cx, handle, "escape");
    assert_eq!(cx.windows().len(), 1);
    assert_eq!(settings_window(&rig, cx), None);
}

#[gpui_kit::test]
fn ctrl_comma_twice_in_navo_keeps_one_focused_settings_window(cx: &mut TestAppContext) {
    let rig = rig(cx, false);
    assert_eq!(cx.windows().len(), 1);

    super::press(cx, rig.window, &rig.view, "ctrl-,");
    assert_eq!(cx.windows().len(), 2);
    let first = settings_window(&rig, cx).expect("ctrl-, opens a Settings window");
    assert!(rig.view.read_with(cx, |view, _| view.settings.is_open()));

    VisualTestContext::from_window(first, cx).deactivate_window();
    cx.run_until_parked();
    let active_before = cx
        .update_window(first, |_, window, _| window.is_window_active())
        .expect("settings window");
    assert!(!active_before);

    super::press(cx, rig.window, &rig.view, "ctrl-,");
    assert_eq!(cx.windows().len(), 2);
    assert_eq!(settings_window(&rig, cx), Some(first));
    assert!(rig.view.read_with(cx, |view, _| view.settings.is_open()));
    let active_after = cx
        .update_window(first, |_, window, _| window.is_window_active())
        .expect("settings window");
    assert!(active_after, "second Ctrl+, in Navo focuses Settings");
}

#[gpui_kit::test]
fn preview_stays_open_across_opening_and_closing_settings(cx: &mut TestAppContext) {
    let rig = rig(cx, false);
    super::press(cx, rig.window, &rig.view, "f3");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert!(rig.view.read_with(cx, |view, _| view.preview.is_open()));
    assert!(shows_in(cx, rig.window, "preview-sheet"));

    super::press(cx, rig.window, &rig.view, "ctrl-,");
    let handle = settings_window(&rig, cx).expect("ctrl-, opens a Settings window");
    assert!(
        rig.view.read_with(cx, |view, _| view.preview.is_open()),
        "opening Settings leaves preview open"
    );
    assert!(
        shows_in(cx, rig.window, "preview-sheet"),
        "preview stays drawn in Navo"
    );

    press_settings(cx, handle, "escape");
    assert_eq!(settings_window(&rig, cx), None);
    assert!(
        rig.view.read_with(cx, |view, _| view.preview.is_open()),
        "closing Settings leaves preview open"
    );
    assert!(shows_in(cx, rig.window, "preview-sheet"));
}

#[gpui_kit::test]
fn closing_settings_over_a_compare_file_diff_focuses_the_diff(cx: &mut TestAppContext) {
    let _shown = crate::compare_visible::show_compare();
    let rig = super::compare_screen::rig(cx);
    rig.press(cx, "enter");
    let file_focused = |cx: &mut TestAppContext| {
        super::screen_access::screen_update_in(&rig.view, rig.window, cx, |view, window, _| {
            view.file_screen_focused(window)
        })
    };
    assert!(file_focused(cx), "file diff starts focused");

    rig.press(cx, "ctrl-,");
    let handle = rig
        .view
        .read_with(cx, |view, _| view.settings.host.window_handle())
        .expect("ctrl-, opens a Settings window");
    // Move focus away from the diff in Navo so closing Settings must actively refocus it.
    let view = rig.view.clone();
    cx.update_window(rig.window, |_, window, cx| {
        view.update(cx, |view, cx| view.focus_core_pane(window, cx));
    })
    .expect("navo window");
    assert!(!file_focused(cx), "diff focus was moved away before close");

    press_settings(cx, handle, "escape");
    assert!(
        !rig.view.read_with(cx, |view, _| view.settings.is_open()),
        "Settings closed"
    );
    assert_eq!(
        rig.view
            .read_with(cx, |view, _| view.settings.host.window_handle()),
        None
    );
    assert!(
        file_focused(cx),
        "closing Settings returns focus to the compare file diff"
    );
}

#[gpui_kit::test]
fn clicking_value_box_opens_inline_editor_and_saves_value(cx: &mut TestAppContext) {
    let rig = rig(cx, false);
    open_settings(cx, &rig);
    let handle = settings_window(&rig, cx).expect("settings window handle");

    // Navigate to Tools section leaving TerminalProvider selected (EditorPath is unselected).
    go_to(cx, &rig, handle, Field::TerminalProvider);

    let editor_box =
        ElementId::NamedInteger("settings-value".into(), Field::EditorPath.row() as u64);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(editor_box, cx);
    })
    .expect("click Editor value box");
    cx.run_until_parked();

    assert_eq!(
        rig.view.read_with(cx, |view, _| view.settings_row()),
        Field::EditorPath.row(),
        "clicking a value box must also select its row"
    );
    assert!(
        rig.view.read_with(cx, |view, _| view.settings.is_editing()),
        "clicking Not set value box must open the inline text editor"
    );
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("nvim", cx);
        window.press("enter", cx);
    })
    .expect("type editor path and commit");
    cx.run_until_parked();

    assert_eq!(
        rig.view
            .read_with(cx, |view, _| view.values.get(Field::EditorPath).clone()),
        Value::Text("nvim".into())
    );
}

fn is_active(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
    cx.update_window(handle, |_, window, _| window.is_window_active())
        .expect("window active")
}

#[gpui_kit::test]
fn minimise_button_hides_settings_activates_navo_and_ctrl_comma_restores_it(
    cx: &mut TestAppContext,
) {
    let rig = rig_with(cx, false, Some(true), false);
    super::press(cx, rig.window, &rig.view, "ctrl-,");
    let handle = settings_window(&rig, cx).expect("settings window handle");
    let tag = Some(raw_tag(test_raw_handle(handle)));

    press_settings(cx, handle, "ctrl-f");
    type_settings(cx, handle, "git");
    assert_eq!(find_text_in(cx, handle).as_deref(), Some("git"));

    VisualTestContext::from_window(rig.window, cx).deactivate_window();
    cx.run_until_parked();
    assert!(!is_active(cx, rig.window));

    click_settings(cx, handle, "title-bar-minimize");

    assert_eq!(
        rig.shown_calls.lock().expect("shown calls").clone(),
        vec![(tag.clone(), false)]
    );
    assert!(rig.view.read_with(cx, |view, _| view.settings.is_open()));
    assert!(
        rig.view
            .read_with(cx, |view, _| view.settings.host.is_hidden())
    );
    assert_eq!(cx.windows().len(), 2);
    assert!(
        is_active(cx, rig.window),
        "minimising Settings must activate Navo"
    );

    VisualTestContext::from_window(handle, cx).deactivate_window();
    cx.run_until_parked();
    super::press(cx, rig.window, &rig.view, "ctrl-,");

    assert_eq!(
        rig.shown_calls.lock().expect("shown calls").clone(),
        vec![(tag.clone(), false), (tag, true)]
    );
    assert_eq!(settings_window(&rig, cx), Some(handle));
    assert!(
        !rig.view
            .read_with(cx, |view, _| view.settings.host.is_hidden())
    );
    assert!(
        is_active(cx, handle),
        "Ctrl+, must activate the restored Settings window"
    );
    assert_eq!(
        find_text_in(cx, handle).as_deref(),
        Some("git"),
        "hiding Settings must keep the Find query"
    );
}

#[gpui_kit::test]
fn failed_minimise_hook_takes_fallback_marks_user_hidden_and_activates_navo(
    cx: &mut TestAppContext,
) {
    let rig = rig_with(cx, false, Some(false), false);
    super::press(cx, rig.window, &rig.view, "ctrl-,");
    let handle = settings_window(&rig, cx).expect("settings window handle");
    let tag = Some(raw_tag(test_raw_handle(handle)));

    VisualTestContext::from_window(rig.window, cx).deactivate_window();
    cx.run_until_parked();

    click_settings(cx, handle, "title-bar-minimize");

    assert_eq!(
        rig.shown_calls.lock().expect("shown calls").clone(),
        vec![(tag, false)]
    );
    assert_eq!(
        rig.view
            .read_with(cx, |view, _| view.settings.host.fallback_minimized()),
        1,
        "failed hide hook must invoke the minimise fallback"
    );
    assert!(
        rig.view
            .read_with(cx, |view, _| view.settings.host.is_hidden()),
        "fallback minimise must still set user_hidden"
    );
    assert!(is_active(cx, rig.window));
    assert_eq!(cx.windows().len(), 2);
}

#[gpui_kit::test]
fn tray_hide_and_show_follow_settings_before_navo(cx: &mut TestAppContext) {
    let rig = rig_with(cx, false, Some(true), true);
    super::press(cx, rig.window, &rig.view, "ctrl-,");
    let handle = settings_window(&rig, cx).expect("settings window handle");
    let tag = Some(raw_tag(test_raw_handle(handle)));

    let closed = VisualTestContext::from_window(rig.window, cx).simulate_close();
    cx.run_until_parked();
    assert!(!closed, "keep-in-tray hides instead of closing");
    assert_eq!(
        rig.shown_calls.lock().expect("shown calls").clone(),
        vec![(tag.clone(), false), (None, false)]
    );
    assert!(
        rig.view
            .read_with(cx, |view, _| view.settings.host.follow_hidden())
    );
    assert!(
        !rig.view
            .read_with(cx, |view, _| view.settings.host.is_hidden())
    );

    assert!(
        rig.sender
            .as_ref()
            .expect("inbox sender")
            .send(OpenRequest::default())
    );
    settle(cx, &rig.view);
    assert_eq!(
        rig.shown_calls.lock().expect("shown calls").clone(),
        vec![
            (tag.clone(), false),
            (None, false),
            (tag, true),
            (None, true)
        ]
    );
    assert!(
        !rig.view
            .read_with(cx, |view, _| view.settings.host.follow_hidden())
    );
}

#[gpui_kit::test]
fn tray_round_trip_keeps_user_hidden_settings_hidden(cx: &mut TestAppContext) {
    let rig = rig_with(cx, false, Some(true), true);
    super::press(cx, rig.window, &rig.view, "ctrl-,");
    let handle = settings_window(&rig, cx).expect("settings window handle");
    let tag = Some(raw_tag(test_raw_handle(handle)));

    click_settings(cx, handle, "title-bar-minimize");
    assert!(
        rig.view
            .read_with(cx, |view, _| view.settings.host.is_hidden())
    );

    let closed = VisualTestContext::from_window(rig.window, cx).simulate_close();
    cx.run_until_parked();
    assert!(!closed);

    assert!(
        rig.sender
            .as_ref()
            .expect("inbox sender")
            .send(OpenRequest::default())
    );
    settle(cx, &rig.view);

    assert_eq!(
        rig.shown_calls.lock().expect("shown calls").clone(),
        vec![(tag, false), (None, false), (None, true)]
    );
    assert!(
        rig.view
            .read_with(cx, |view, _| view.settings.host.is_hidden()),
        "user_hidden must survive the tray round trip"
    );
    assert!(
        !rig.view
            .read_with(cx, |view, _| view.settings.host.follow_hidden())
    );
}

#[gpui_kit::test]
fn native_close_resets_settings_panel_and_activates_navo(cx: &mut TestAppContext) {
    let rig = rig_with(cx, false, Some(true), false);
    super::press(cx, rig.window, &rig.view, "ctrl-,");
    let handle = settings_window(&rig, cx).expect("settings window handle");

    press_settings(cx, handle, "ctrl-f");
    type_settings(cx, handle, "git");
    assert_eq!(find_text_in(cx, handle).as_deref(), Some("git"));

    VisualTestContext::from_window(rig.window, cx).deactivate_window();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, _| window.activate_window())
        .expect("activate settings");

    let closed = VisualTestContext::from_window(handle, cx).simulate_close();
    cx.run_until_parked();
    assert!(closed);
    // TestPlatform::simulate_close only invokes on_window_should_close; complete OS teardown.
    let _ = cx.update_window(handle, |_, window, _| window.remove_window());
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    assert!(!rig.view.read_with(cx, |view, _| view.settings.is_open()));
    assert!(
        !rig.view
            .read_with(cx, |view, _| view.settings.host.is_open())
    );
    assert!(is_active(cx, rig.window));

    super::press(cx, rig.window, &rig.view, "ctrl-,");
    let reopened = settings_window(&rig, cx).expect("reopened settings");
    assert_eq!(
        find_text_in(cx, reopened).as_deref(),
        Some(""),
        "native close must reset the panel"
    );
}

#[gpui_kit::test]
fn navo_close_closes_settings_window_first(cx: &mut TestAppContext) {
    let rig = rig_with(cx, false, Some(true), false);
    super::press(cx, rig.window, &rig.view, "ctrl-,");
    assert!(settings_window(&rig, cx).is_some());
    assert_eq!(cx.windows().len(), 2);

    assert!(close_in(cx, rig.window, &rig.view));
    cx.run_until_parked();

    assert_eq!(cx.windows().len(), 1);
    assert!(!rig.view.read_with(cx, |view, _| view.settings.is_open()));
    assert!(
        !rig.view
            .read_with(cx, |view, _| view.settings.host.is_open())
    );
}

type OnSave = Rc<dyn Fn(&AppState)>;

fn open_navo_at(
    cx: &mut TestAppContext,
    state: AppState,
    bounds: Bounds<gpui_kit::Pixels>,
    on_save: Option<OnSave>,
) -> (AnyWindowHandle, Entity<NavoWindow>) {
    let fs = fake();
    let mut options = options_for(fs, state);
    if let Some(on_save) = on_save {
        options.on_save = on_save;
    }
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        crate::tokens::apply(crate::tokens::Mode::Light, cx);
        super::super::bind_app_keys(cx);
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..WindowOptions::default()
        };
        gpui_kit::open_window(window_options, cx, |window, cx| {
            cx.new(|cx| NavoWindow::new(options, window, cx))
        })
        .expect("open navo window")
    });
    settle(cx, &view);
    (window, view)
}

#[gpui_kit::test]
fn settings_with_no_saved_placement_opens_centred_on_navo(cx: &mut TestAppContext) {
    let fs = fake();
    let navo_bounds = Bounds {
        origin: point(px(400.), px(140.)),
        size: size(px(1000.), px(760.)),
    };
    let (window, view) = open_navo_at(cx, two_panes(&fs), navo_bounds, None);

    super::press(cx, window, &view, "ctrl-,");
    let handle = view
        .read_with(cx, |view, _| view.settings.host.window_handle())
        .expect("settings window handle");
    let bounds = cx
        .update_window(handle, |_, window, _| window.bounds())
        .expect("settings bounds");

    // On TEST_DISPLAY (1920x1080), first_place picks 1040x800 centred on Navo (400..1400, 140..900).
    let expected = Bounds {
        origin: point(px(380.), px(120.)),
        size: size(px(1040.), px(800.)),
    };
    assert_eq!(bounds, expected);
}

#[gpui_kit::test]
fn closing_and_reopening_settings_keeps_bounds_and_requests_save(cx: &mut TestAppContext) {
    let rig = rig(cx, false);
    super::press(cx, rig.window, &rig.view, "ctrl-,");
    let first = settings_window(&rig, cx).expect("first settings window");

    cx.simulate_window_resize(first, size(px(620.), px(520.)));
    cx.run_until_parked();
    let expected = cx
        .update_window(first, |_, window, _| window.bounds())
        .expect("resized settings bounds");
    assert_eq!(expected.size, size(px(620.), px(520.)));

    let (saved_len, save_requested) = rig.view.update(cx, |view, _| {
        (
            view.browser.state().settings_placement().len(),
            view.browser.take_save_request(),
        )
    });
    assert_eq!(saved_len, 1, "observe_window_bounds must record placement");
    assert!(
        save_requested,
        "remember_settings_placement must request a session save"
    );

    press_settings(cx, first, "escape");
    assert_eq!(settings_window(&rig, cx), None);

    super::press(cx, rig.window, &rig.view, "ctrl-,");
    let second = settings_window(&rig, cx).expect("reopened settings window");
    let restored = cx
        .update_window(second, |_, window, _| window.bounds())
        .expect("reopened settings bounds");
    assert_eq!(restored, expected);
}

#[gpui_kit::test]
fn saving_loading_session_and_reopening_settings_restores_the_place(cx: &mut TestAppContext) {
    let fs = fake();
    let saved: Rc<RefCell<Option<AppState>>> = Rc::default();
    let sink = saved.clone();
    let navo_bounds = Bounds {
        origin: point(px(200.), px(100.)),
        size: size(px(1000.), px(640.)),
    };
    let (window, view) = open_navo_at(
        cx,
        two_panes(&fs),
        navo_bounds,
        Some(Rc::new(move |state: &AppState| {
            *sink.borrow_mut() = Some(state.clone());
        })),
    );

    super::press(cx, window, &view, "ctrl-,");
    let first = view
        .read_with(cx, |view, _| view.settings.host.window_handle())
        .expect("settings window");
    cx.simulate_window_resize(first, size(px(700.), px(540.)));
    cx.run_until_parked();
    let expected = cx
        .update_window(first, |_, window, _| window.bounds())
        .expect("resized bounds");

    assert!(close_in(cx, window, &view));
    cx.run_until_parked();
    let persisted = saved.borrow_mut().take().expect("saved session state");
    let session = persisted.to_session(0);
    assert_eq!(session.settings_window.len(), 1);

    let reloaded = AppState::from_session(&session).expect("reloaded state");
    let (window2, view2) = open_navo_at(cx, reloaded, navo_bounds, None);
    super::press(cx, window2, &view2, "ctrl-,");
    let reopened = view2
        .read_with(cx, |view, _| view.settings.host.window_handle())
        .expect("reopened settings window");
    let restored = cx
        .update_window(reopened, |_, window, _| window.bounds())
        .expect("restored bounds");
    assert_eq!(restored, expected);
}

#[gpui_kit::test]
fn showing_hidden_settings_while_offscreen_closes_and_reopens_on_screen(cx: &mut TestAppContext) {
    let rig = rig_with(cx, false, Some(true), false);
    // Seed an off-screen hidden Settings window to simulate a removed monitor while hidden.
    let offscreen_bounds = Bounds {
        origin: point(px(3000.), px(2000.)),
        size: size(px(600.), px(500.)),
    };
    let offscreen: AnyWindowHandle = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(offscreen_bounds)),
            ..WindowOptions::default()
        };
        gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| gpui_kit::Empty))
            .expect("offscreen window")
            .0
    });
    let view = rig.view.clone();
    cx.update_window(rig.window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.settings.host.open(offscreen, None);
            view.hide_settings_window(window, cx);
        });
    })
    .expect("seed hidden offscreen settings");
    cx.run_until_parked();
    assert!(
        rig.view
            .read_with(cx, |view, _| view.settings.host.is_hidden())
    );

    super::press(cx, rig.window, &rig.view, "ctrl-,");
    let reopened = settings_window(&rig, cx).expect("reopened on-screen settings");
    assert_ne!(
        reopened, offscreen,
        "off-screen hidden Settings window must be closed and reopened"
    );
    assert!(
        !rig.view
            .read_with(cx, |view, _| view.settings.host.is_hidden())
    );
    let bounds = cx
        .update_window(reopened, |_, window, _| window.bounds())
        .expect("reopened bounds");
    assert!(
        bounds.origin.x < px(1920.) && bounds.origin.y < px(1080.),
        "reopened window must be on-screen, got {bounds:?}"
    );
}

#[gpui_kit::test]
fn floating_settings_open_and_minimise_keep_main_window_f_key_bar(cx: &mut TestAppContext) {
    let rig = rig_with(cx, false, Some(true), false);
    // Enable the main window F-key bar.
    rig.view.update(cx, |view, cx| {
        view.values = super::with_fkey_bar(view.values.clone());
        cx.notify();
    });
    cx.run_until_parked();

    let (base, _) = super::fkeys::key_labels(cx, rig.window);
    assert_eq!(base[1], "F2 Rename");
    assert_eq!(base[4], "F5 Copy");

    super::press(cx, rig.window, &rig.view, "ctrl-,");
    let handle = settings_window(&rig, cx).expect("settings window handle");
    assert_eq!(
        super::fkeys::key_labels(cx, rig.window).0,
        base,
        "opening floating Settings must keep file-list F-keys in the main window"
    );

    click_settings(cx, handle, "title-bar-minimize");
    assert_eq!(super::fkeys::key_labels(cx, rig.window).0, base);

    // Restoring Settings via Ctrl+, also keeps file-list F-keys in the main window.
    super::press(cx, rig.window, &rig.view, "ctrl-,");
    assert_eq!(super::fkeys::key_labels(cx, rig.window).0, base);
}

#[gpui_kit::test]
fn floating_settings_keeps_main_window_f_key_bar_hidden_when_setting_is_off(
    cx: &mut TestAppContext,
) {
    let rig = rig_with(cx, false, Some(true), false);
    rig.view.update(cx, |view, cx| {
        view.values = view.values.with(&Change {
            field: Field::WindowFkeyBar,
            value: Value::Flag(false),
        });
        cx.notify();
    });
    cx.run_until_parked();
    let has_fkeys = |cx: &mut TestAppContext| {
        cx.update_window(rig.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("fkeys").is_some()
        })
        .expect("window")
    };
    assert!(!has_fkeys(cx));

    super::press(cx, rig.window, &rig.view, "ctrl-,");
    let handle = settings_window(&rig, cx).expect("settings window handle");
    assert!(
        !has_fkeys(cx),
        "opening floating Settings must not force a temporary F-key bar when fkey-bar is off"
    );

    click_settings(cx, handle, "title-bar-minimize");
    assert!(!has_fkeys(cx));
}

fn open_workspace_rig(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<NavoWindow>) {
    let fs = fake();
    let mut state = two_panes(&fs);
    navo_core::apply(&mut state, &navo_core::Command::WorkspaceSave).expect("save layout");
    navo_core::apply(&mut state, &navo_core::Command::WorkspaceNew { name: None })
        .expect("new workspace");
    navo_core::apply(&mut state, &navo_core::Command::WorkspaceSwitch { n: 1 })
        .expect("first workspace");
    let mut options = options_for(fs, state);
    options.settings.values = super::with_fkey_bar(options.settings.values)
        .with(&Change::modifier_hints(
            crate::modifier_hints::HintsMode::All,
        ))
        .with(&Change {
            field: Field::WindowButtonBar,
            value: Value::Flag(true),
        });
    let (window, view) = open_options(cx, options);
    settle(cx, &view);
    (window, view)
}

#[gpui_kit::test]
fn navo_keys_fkeys_hints_and_workspaces_work_while_settings_window_is_open(
    cx: &mut TestAppContext,
) {
    let (window, view) = open_workspace_rig(cx);
    super::press(cx, window, &view, "ctrl-,");
    let handle = view
        .read_with(cx, |view, _| view.settings.host.window_handle())
        .expect("settings window open");
    assert!(!view.read_with(cx, |view, _| view.settings.host.is_hidden()));
    assert!(cx.update_window(handle, |_, _, _| ()).is_ok());

    // 1. Main F-key bar stays on file-list keys and button bar stays visible.
    let (labels, _) = super::fkeys::key_labels(cx, window);
    assert_eq!(labels[1], "F2 Rename");
    assert_eq!(labels[2], "F3 View");
    assert_eq!(labels[4], "F5 Copy");
    assert!(
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.try_find("button-bar").is_some()
        })
        .expect("navo window")
    );

    // 2. Pinned modifier card shows in Navo while floating Settings is open.
    view.update(cx, |view, cx| {
        view.pin_hints(crate::fkey_bar::KeyLayer::Shift, cx);
    });
    cx.run_until_parked();
    assert!(
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.try_find("modifier-hints").is_some()
        })
        .expect("navo window")
    );
    super::press(cx, window, &view, "escape");

    // 3. Down in Navo moves the file-list cursor while Settings is open.
    let before = view.read_with(cx, |view, _| {
        view.browser.state().active_tab().view().cursor
    });
    super::press(cx, window, &view, "down");
    let after = view.read_with(cx, |view, _| {
        view.browser.state().active_tab().view().cursor
    });
    assert_eq!(after, before + 1);

    // 4. Workspace pin and Alt+2 switch work in Navo while Settings is open.
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |view, cx| view.pin_workspaces(w, cx));
    })
    .expect("navo window");
    cx.run_until_parked();
    assert!(view.read_with(cx, |view, _| view.workspace_keys.pinned));
    super::fkeys::hold(
        cx,
        window,
        gpui_kit::Modifiers {
            alt: true,
            ..gpui_kit::Modifiers::default()
        },
    );
    super::press(cx, window, &view, "alt-2");
    super::fkeys::hold(cx, window, gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let active_ws = view.read_with(cx, |view, _| {
        let state = view.browser.state();
        state
            .window(state.focused_window())
            .expect("core window")
            .active_workspace()
    });
    assert_eq!(active_ws, 1);
}

struct TestDropPlatform {
    fs: Arc<navo_fs::FakeFs>,
}

impl super::super::DropPlatform for TestDropPlatform {
    fn keys(&self, _: Option<isize>) -> Option<navo_core::DropKeys> {
        Some(navo_core::DropKeys {
            ctrl: true,
            ..navo_core::DropKeys::default()
        })
    }
    fn right_button(&self, _: Option<isize>) -> bool {
        false
    }
    fn allows(&self, _: Option<isize>, _: navo_core::DropOp) -> bool {
        true
    }
    fn set_effect(&self, _: Option<isize>, _: Option<navo_core::DropOp>) {}
    fn locations(&self, paths: &[std::path::PathBuf]) -> Result<Vec<navo_core::Location>, String> {
        Ok(paths
            .iter()
            .map(|path| self.fs.location(&path.to_string_lossy()))
            .collect())
    }
    fn paths(&self, _: &[(navo_core::Location, bool)]) -> Option<Vec<(std::path::PathBuf, bool)>> {
        None
    }
}

struct TestClipHooks;

impl crate::clip_palette::ClipboardHooks for TestClipHooks {
    fn counts(&self) -> Option<crate::clip_palette::ClipCounts> {
        Some(crate::clip_palette::ClipCounts {
            history: 1,
            saved: 0,
            notes: 0,
        })
    }
    fn modes(&self) -> Vec<crate::clip_palette::ClipMode> {
        vec![crate::clip_palette::ClipMode::All]
    }
    fn search(
        &self,
        q: &str,
        m: crate::clip_palette::ClipMode,
        f: Option<&navo_core::Location>,
    ) -> crate::clip_palette::ClipResults {
        crate::clip_palette::NoClipboard.search(q, m, f)
    }
    fn copy(
        &self,
        id: crate::clip_palette::ClipId,
        h: crate::clip_palette::How,
    ) -> Result<(), String> {
        crate::clip_palette::NoClipboard.copy(id, h)
    }
    fn delete(&self, id: crate::clip_palette::ClipId) -> Result<(), String> {
        crate::clip_palette::NoClipboard.delete(id)
    }
    fn clear_history(&self) -> Result<(), String> {
        crate::clip_palette::NoClipboard.clear_history()
    }
    fn delete_all(&self) -> Result<(), String> {
        crate::clip_palette::NoClipboard.delete_all()
    }
    fn set_recording(&self, on: bool) -> Result<(), String> {
        crate::clip_palette::NoClipboard.set_recording(on)
    }
    fn subscribe(&self, f: Box<dyn Fn() + Send + Sync>) {
        crate::clip_palette::NoClipboard.subscribe(f)
    }
    fn save_from_history(
        &self,
        id: crate::clip_palette::ClipId,
    ) -> Result<crate::clip_palette::ClipId, String> {
        crate::clip_palette::NoClipboard.save_from_history(id)
    }
    fn save(
        &self,
        d: crate::clip_palette::SavedDraft,
    ) -> Result<crate::clip_palette::ClipId, String> {
        crate::clip_palette::NoClipboard.save(d)
    }
    fn saved_for_edit(
        &self,
        id: crate::clip_palette::ClipId,
    ) -> Result<crate::clip_palette::SavedEdit, String> {
        crate::clip_palette::NoClipboard.saved_for_edit(id)
    }
    fn update_saved(
        &self,
        id: crate::clip_palette::ClipId,
        d: crate::clip_palette::SavedDraft,
    ) -> Result<(), String> {
        crate::clip_palette::NoClipboard.update_saved(id, d)
    }
    fn rename_note(
        &self,
        from: crate::clip_palette::Scope,
        to: crate::clip_palette::Scope,
    ) -> Result<(), String> {
        crate::clip_palette::NoClipboard.rename_note(from, to)
    }
    fn note_for(&self, folder: &navo_core::Location) -> Option<String> {
        crate::clip_palette::NoClipboard.note_for(folder)
    }
    fn global_note(&self) -> Option<String> {
        crate::clip_palette::NoClipboard.global_note()
    }
    fn set_note(&self, scope: crate::clip_palette::Scope, text: String) -> Result<(), String> {
        crate::clip_palette::NoClipboard.set_note(scope, text)
    }
    fn reveal(
        &self,
        id: crate::clip_palette::ClipId,
    ) -> Result<crate::clip_palette::SecretText, String> {
        crate::clip_palette::NoClipboard.reveal(id)
    }
    fn copy_user(&self, id: crate::clip_palette::ClipId) -> Result<(), String> {
        crate::clip_palette::NoClipboard.copy_user(id)
    }
}

fn drop_external_file(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<NavoWindow>,
    path: &str,
) {
    use gpui_kit::{ExternalPaths, FileDropEvent, InputEvent as _};

    let pane = view.read_with(cx, |view, _| view.browser.state().focused_pane());
    let drop_at = cx
        .update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let bounds = w.find(("list", pane.get())).bounds();
            point(bounds.center().x, bounds.bottom() - px(24.))
        })
        .expect("navo window");
    crate::test_pointer::dispatch(
        cx,
        window,
        crate::test_pointer::moved(None, drop_at, gpui_kit::Modifiers::default()),
    );
    crate::test_pointer::dispatch(
        cx,
        window,
        FileDropEvent::Entered {
            position: drop_at,
            paths: ExternalPaths([std::path::PathBuf::from(path)].into_iter().collect()),
        }
        .to_platform_input(),
    );
    crate::test_pointer::dispatch(
        cx,
        window,
        FileDropEvent::Pending { position: drop_at }.to_platform_input(),
    );
    crate::test_pointer::dispatch(
        cx,
        window,
        FileDropEvent::Submit { position: drop_at }.to_platform_input(),
    );
    settle(cx, view);
}

#[gpui_kit::test]
fn recent_sheet_clipboard_palette_classic_find_and_external_drop_work_while_settings_is_open(
    cx: &mut TestAppContext,
) {
    use navo_fs::Provider as _;

    let fs = fake();
    fs.add_folder("outside");
    fs.add_file("outside/dropped.txt", 5);
    let mut options = options_for(fs.clone(), two_panes(&fs));
    options.clipboard = Some(Arc::new(TestClipHooks));
    let (window, view) = open_options(cx, options);
    settle(cx, &view);
    view.update(cx, |view, _| {
        view.drag.platform = Some(Rc::new(TestDropPlatform { fs: fs.clone() }));
    });

    super::press(cx, window, &view, "ctrl-,");
    assert!(view.read_with(cx, |view, _| view.settings.is_open()));

    // 1. Recent sheet opens while Settings is open.
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |view, cx| view.open_recently_deleted(w, cx));
    })
    .expect("navo window");
    cx.run_until_parked();
    assert!(view.read_with(cx, |view, _| view.recent.is_open()));
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |view, cx| view.close_recently_deleted(w, cx));
    })
    .expect("navo window");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(250));
    cx.run_until_parked();

    // 2. Clipboard palette opens while Settings is open.
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |view, cx| view.open_clipboard(w, cx));
    })
    .expect("navo window");
    cx.run_until_parked();
    assert!(view.read_with(cx, |view, _| view.clip.is_open()));
    super::press(cx, window, &view, "escape");
    assert!(!view.read_with(cx, |view, _| view.clip.is_open()));

    // 3. Classic Find opens while Settings is open.
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |view, cx| view.open_classic_find(w, cx));
    })
    .expect("navo window");
    cx.run_until_parked();
    assert!(view.read_with(cx, |view, _| view.is_classic_find_open()));
    super::press(cx, window, &view, "escape");
    assert!(!view.read_with(cx, |view, _| view.is_classic_find_open()));

    // 4. External file drop lands in the active pane while Settings is open.
    assert!(!view.read_with(cx, |view, _| view.drops_blocked()));
    drop_external_file(cx, window, &view, "outside/dropped.txt");
    assert!(fs.metadata(&fs.location("home/dropped.txt")).is_ok());
    assert!(view.read_with(cx, |view, _| view.settings.is_open()));
}

#[gpui_kit::test]
fn f3_in_settings_activates_navo_and_closing_viewer_focuses_navo_pane(cx: &mut TestAppContext) {
    let fs = fake();
    let toml = b"# mine\n[appearance]\nmode = \"dark\"\n";
    let mut options = options_for(fs.clone(), two_panes(&fs));
    options.files = super::super::FileHooks {
        head: Arc::new(move |_| {
            Ok(super::super::viewer::Head {
                bytes: toml.to_vec(),
                len: toml.len() as u64,
            })
        }),
        read: Arc::new(move |_| {
            Ok(super::super::FileText::plain(
                String::from_utf8_lossy(toml).into_owned(),
            ))
        }),
        ..super::super::FileHooks::none()
    };
    options.settings.file = Some(fs.location("home/navo.toml"));
    options.settings.line_of = Arc::new(|_| {
        Some(super::super::KeyLine {
            line: 3,
            is_missing: false,
        })
    });
    let (window, view) = open_options(cx, options);
    settle(cx, &view);

    super::press(cx, window, &view, "ctrl-,");
    let settings = view
        .read_with(cx, |view, _| view.settings.host.window_handle())
        .expect("settings window");
    assert!(
        cx.update_window(settings, |_, w, _| w.is_window_active())
            .expect("settings window"),
        "Settings must start active"
    );

    press_settings(cx, settings, "f3");
    for _ in 0..50 {
        cx.run_until_parked();
        settle(cx, &view);
        if view.read_with(cx, |view, _| view.viewer.is_some()) {
            break;
        }
    }
    assert!(view.read_with(cx, |view, _| view.viewer.is_some()));
    assert!(
        cx.update_window(window, |_, w, _| w.is_window_active())
            .expect("navo window"),
        "F3 in Settings must activate Navo"
    );
    let viewer_focused = cx
        .update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.focused(cx).is_some()
        })
        .expect("navo window");
    assert!(viewer_focused, "viewer must be focused in Navo");

    // Closing the viewer must focus Navo's pane (not steal focus back to Settings).
    super::press(cx, window, &view, "escape");
    assert!(view.read_with(cx, |view, _| view.viewer.is_none()));
    assert!(view.read_with(cx, |view, _| view.settings.is_open()));
    let (navo_active, pane_focused) = cx
        .update_window(window, |_, w, cx| {
            w.render_frame(cx);
            (
                w.is_window_active(),
                view.read_with(cx, |view, _| view.pane_has_focus(w)),
            )
        })
        .expect("navo window");
    assert!(
        navo_active,
        "closing viewer must keep Navo active, not jump to Settings"
    );
    assert!(
        pane_focused,
        "closing viewer must focus Navo's pane, not Settings"
    );
}

#[gpui_kit::test]
fn closing_command_center_focuses_navo_pane_while_settings_stays_open(cx: &mut TestAppContext) {
    let rig = rig(cx, false);
    super::press(cx, rig.window, &rig.view, "ctrl-,");
    assert!(rig.view.read_with(cx, |view, _| view.settings.is_open()));

    cx.update_window(rig.window, |_, w, _| w.activate_window())
        .expect("navo window");
    super::press(cx, rig.window, &rig.view, "ctrl-k");
    assert!(
        rig.view
            .read_with(cx, |view, _| view.command_center.is_open())
    );

    super::press(cx, rig.window, &rig.view, "escape");
    assert!(
        !rig.view
            .read_with(cx, |view, _| view.command_center.is_open())
    );
    assert!(rig.view.read_with(cx, |view, _| view.settings.is_open()));
    let (navo_active, pane_focused) = cx
        .update_window(rig.window, |_, w, cx| {
            w.render_frame(cx);
            (
                w.is_window_active(),
                rig.view.read_with(cx, |view, _| view.pane_has_focus(w)),
            )
        })
        .expect("navo window");
    assert!(
        navo_active,
        "closing Command Center must keep Navo active, not jump to Settings"
    );
    assert!(
        pane_focused,
        "closing Command Center must focus Navo's pane"
    );
}

fn push_running_job(cx: &mut TestAppContext, view: &Entity<NavoWindow>) {
    view.update(cx, |view, cx| {
        let source_tab = view.browser.state().active_tab().id();
        view.browser.jobs_mut().push(crate::browser::JobView {
            id: 1,
            kind: navo_core::OpKind::Copy,
            from: None,
            target: None,
            sources: 1,
            progress: navo_fs::Progress {
                bytes_done: 0,
                bytes_total: 0,
                files_done: 0,
                files_total: 1,
                current: None,
                paused: false,
            },
            status: crate::browser::JobStatus::Running,
            is_waiting: false,
            cancel: navo_fs::CancelToken::new(),
            source_tab,
            undo: false,
            report: crate::browser::RenameReport::default(),
            first_new: None,
            refused: Vec::new(),
        });
        cx.notify();
    });
}

#[gpui_kit::test]
fn restart_dialog_activates_navo_and_restart_failure_shows_hidden_settings(
    cx: &mut TestAppContext,
) {
    use super::super::{UpdateFailure, UpdateHooks, UpdateView};

    let fs = fake();
    let mut options = options_for(fs.clone(), two_panes(&fs));
    options.app_menu.identity.install = crate::app_menu::Install::Installed;
    let shown_calls: ShownCalls = Arc::default();
    let recorded_shown = shown_calls.clone();
    options.open.window_shown = Some(Arc::new(move |raw, shown| {
        recorded_shown
            .lock()
            .expect("shown calls")
            .push((raw.map(raw_tag), shown));
        true
    }));
    options.settings.updates = UpdateHooks {
        state: Arc::new(|| UpdateView::Ready {
            version: "1.0.0".into(),
        }),
        restart: Arc::new(|| Err(UpdateFailure::Busy)),
        ..UpdateHooks::none()
    };
    let (window, view) = open_options(cx, options);
    settle(cx, &view);

    super::press(cx, window, &view, "ctrl-,");
    let settings = view
        .read_with(cx, |view, _| view.settings.host.window_handle())
        .expect("settings window");
    assert!(
        cx.update_window(settings, |_, w, _| w.is_window_active())
            .expect("settings window")
    );

    // Active job + restart: Navo activates for the restart dialog.
    push_running_job(cx, &view);
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |view, cx| view.request_restart(w, cx));
    })
    .expect("navo window");
    cx.run_until_parked();
    assert!(
        cx.update_window(window, |_, w, _| w.is_window_active())
            .expect("navo window")
    );

    // Cancel, hide Settings, finish job, then trigger failing restart:
    // failure shows and focuses the hidden Settings window.
    view.update(cx, |view, cx| {
        view.cancel_restart(cx);
        view.browser.jobs_mut()[0].status = crate::browser::JobStatus::Done;
        cx.notify();
    });
    click_settings(cx, settings, "title-bar-minimize");
    assert!(view.read_with(cx, |view, _| view.settings.host.is_hidden()));
    shown_calls.lock().expect("shown calls").clear();

    cx.update_window(window, |_, w, cx| {
        view.update(cx, |view, cx| view.request_restart(w, cx));
    })
    .expect("navo window");
    cx.run_until_parked();

    assert!(!view.read_with(cx, |view, _| view.settings.host.is_hidden()));
    assert!(
        shown_calls
            .lock()
            .expect("shown calls")
            .iter()
            .any(|(_, shown)| *shown)
    );
    assert!(
        cx.update_window(settings, |_, w, _| w.is_window_active())
            .expect("settings window")
    );
}
