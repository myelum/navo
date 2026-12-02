//! Tests for Settings narrow layout (SW11) and Tab stops / key precedence (SW12).

use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext as _, Bounds, ElementId, Pixels, TestAppContext, VisualTestContext, px, size,
};

use super::app_menu::{Rig, Target, rig};
use super::settings_sheet::{go_to, label, sheet_has_focus, shows};
use crate::settings::{Field, Section, fold_row};
use crate::tokens::ThemeChoice;

fn open_resized(cx: &mut TestAppContext, width: f32, height: f32) -> Rig {
    let rig = rig(cx, ThemeChoice::System);
    rig.press(cx, "ctrl-,");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let settings = rig.settings_window(cx).expect("settings window");
    VisualTestContext::from_window(settings, cx).simulate_resize(size(px(width), px(height)));
    cx.run_until_parked();
    cx.update_window(settings, |_, window, cx| window.render_frame(cx))
        .expect("settings window");
    rig
}

fn bounds(cx: &mut TestAppContext, rig: &Rig, id: impl Into<ElementId>) -> Bounds<Pixels> {
    let window = rig.settings_window(cx).expect("settings window");
    let id = id.into();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).bounds()
    })
    .expect("settings window")
}

#[gpui_kit::test]
fn narrow_window_replaces_nav_with_page_picker_wraps_rows_and_inlines_inspector(
    cx: &mut TestAppContext,
) {
    let rig = open_resized(cx, 390., 700.);
    assert!(
        !shows(cx, &rig, "settings-nav"),
        "nav sidebar must hide < 640px"
    );
    assert!(
        shows(cx, &rig, "settings-page-picker"),
        "page picker must show < 640px"
    );
    assert_eq!(
        label(cx, &rig, "settings-page-picker").as_deref(),
        Some("Appearance")
    );

    // Picker opens and lists all active pages in nav order (including Modules).
    rig.click_in(cx, Target::Settings, "settings-page-picker");
    assert!(shows(cx, &rig, "settings-page-picker-menu"));
    let expected_pages = [
        "Appearance",
        "Window",
        "Files",
        "Copy and delete",
        "Search",
        "Viewers",
        "Tools",
        "Tray and clipboard",
        "Keyboard",
        "About",
        "Modules",
    ];
    for (index, expected) in expected_pages.iter().enumerate() {
        assert_eq!(
            label(cx, &rig, ("settings-page-option", index)).as_deref(),
            Some(*expected),
            "page picker option {index}"
        );
    }
    // Pick Window (index 1) from the menu, then switch back to Appearance (index 0).
    rig.click_in(cx, Target::Settings, ("settings-page-option", 1usize));
    assert!(!shows(cx, &rig, "settings-page-picker-menu"));
    assert_eq!(
        label(cx, &rig, "settings-page-picker").as_deref(),
        Some("Window")
    );
    rig.click_in(cx, Target::Settings, "settings-page-picker");
    rig.click_in(cx, Target::Settings, ("settings-page-option", 0usize));

    // Focus Density (3-segment control): control bounds must lie strictly inside 390 px viewport.
    go_to(cx, &rig, Field::Density);
    let density_row = bounds(cx, &rig, ("settings-row", Field::Density.index()));
    let density_ctrl = bounds(cx, &rig, ("settings-control", Field::Density.index()));
    assert!(
        density_ctrl.left() >= px(0.) && density_ctrl.right() <= px(390.),
        "Density control must fit inside 390px viewport: {density_ctrl:?}"
    );
    assert!(
        density_ctrl.size.width > px(0.),
        "Density control must keep full positive width: {density_ctrl:?}"
    );

    // Inspector renders inline directly underneath the focused Density row (above Font size).
    let inspector = bounds(cx, &rig, "settings-inspector");
    let next_row = bounds(cx, &rig, ("settings-row", Field::FontSize.index()));
    assert!(
        inspector.top() >= density_row.bottom(),
        "inline inspector must sit below focused row: inspector={inspector:?} row={density_row:?}"
    );
    assert!(
        next_row.top() >= inspector.bottom(),
        "next row must sit below inline inspector: next={next_row:?} inspector={inspector:?}"
    );
    assert!(
        inspector.right() <= px(390.),
        "inline inspector must fit within 390px: {inspector:?}"
    );

    // Changing Density displays the page's changed count on the narrow page picker.
    assert_eq!(label(cx, &rig, "settings-page-picker-count"), None);
    rig.press_in(cx, Target::Settings, "left");
    assert_eq!(
        label(cx, &rig, "settings-page-picker-count").as_deref(),
        Some("1")
    );
}

#[gpui_kit::test]
fn medium_window_at_800px_stacks_inspector_under_the_list_with_nav_visible(
    cx: &mut TestAppContext,
) {
    let rig = open_resized(cx, 800., 700.);
    assert!(shows(cx, &rig, "settings-nav"));
    assert!(!shows(cx, &rig, "settings-page-picker"));
    let rows = bounds(cx, &rig, "settings-rows");
    let inspector = bounds(cx, &rig, "settings-inspector");
    assert!(
        inspector.top() >= rows.bottom(),
        "inspector must stack under list at 800px: inspector={inspector:?} rows={rows:?}"
    );
    assert_eq!(inspector.left(), rows.left());
    let _ = Section::Appearance;
}

fn is_focused(cx: &mut TestAppContext, rig: &Rig, id: impl Into<ElementId>) -> bool {
    let Some(window) = rig.settings_window(cx) else {
        return false;
    };
    let id = id.into();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).and_then(|found| found.focused()) == Some(true)
    })
    .expect("settings window")
}

fn is_open(cx: &mut TestAppContext, rig: &Rig) -> bool {
    rig.view.read_with(cx, |view, _| view.settings.is_open())
}

fn current_row(cx: &mut TestAppContext, rig: &Rig) -> usize {
    rig.view.read_with(cx, |view, _| view.settings_row())
}

#[gpui_kit::test]
fn tab_walks_fold_inspector_items_activates_with_enter_and_advances_to_next_page(
    cx: &mut TestAppContext,
) {
    let rig = open_resized(cx, 1040., 760.);
    rig.press_in(cx, Target::Settings, "ctrl-2");
    let fold = fold_row(Field::WindowExtWidth).expect("columns fold");
    for _ in 0..30 {
        if current_row(cx, &rig) == fold {
            break;
        }
        rig.press_in(cx, Target::Settings, "down");
    }
    assert_eq!(current_row(cx, &rig), fold);

    let ext = ("settings-stop-fold", Field::WindowExtWidth.index());
    let size_w = ("settings-stop-fold", Field::WindowSizeWidth.index());
    let date_w = ("settings-stop-fold", Field::WindowDateWidth.index());

    // Tab on fold row focuses its first inspector entry with a focus ring.
    rig.press_in(cx, Target::Settings, "tab");
    assert!(is_focused(cx, &rig, ext), "Tab must focus first fold entry");
    let ring = bounds(cx, &rig, ext);
    let inner = bounds(
        cx,
        &rig,
        ("settings-inspector-advanced", Field::WindowExtWidth.index()),
    );
    assert!(
        ring.size.width > inner.size.width && ring.size.height > inner.size.height,
        "focus ring must frame the fold entry: ring={ring:?} inner={inner:?}"
    );

    // Shift+Tab walks back to the row.
    rig.press_in(cx, Target::Settings, "shift-tab");
    assert!(sheet_has_focus(cx, &rig), "Shift+Tab must return to row");

    // Esc on an inspector item returns to the row without closing Settings.
    rig.press_in(cx, Target::Settings, "tab");
    assert!(is_focused(cx, &rig, ext));
    rig.press_in(cx, Target::Settings, "escape");
    assert!(sheet_has_focus(cx, &rig), "Esc on item must return to row");
    assert!(is_open(cx, &rig));

    // Tab walks all three fold items and then advances to the next page's row.
    rig.press_in(cx, Target::Settings, "tab");
    assert!(is_focused(cx, &rig, ext));
    rig.press_in(cx, Target::Settings, "tab");
    assert!(is_focused(cx, &rig, size_w));
    rig.press_in(cx, Target::Settings, "tab");
    assert!(is_focused(cx, &rig, date_w));
    rig.press_in(cx, Target::Settings, "tab");
    assert_eq!(
        crate::settings::section_of(current_row(cx, &rig)),
        Section::Files,
        "Tab past last inspector item must advance to next page"
    );
    assert!(sheet_has_focus(cx, &rig));

    // Shift+Tab on a list row goes to the previous page.
    rig.press_in(cx, Target::Settings, "shift-tab");
    assert_eq!(
        crate::settings::section_of(current_row(cx, &rig)),
        Section::Window,
        "Shift+Tab on list row must go to previous page"
    );

    // Return to fold, Tab to first entry, Enter opens fold at that setting.
    for _ in 0..30 {
        if current_row(cx, &rig) == fold {
            break;
        }
        rig.press_in(cx, Target::Settings, "down");
    }
    rig.press_in(cx, Target::Settings, "tab");
    assert!(is_focused(cx, &rig, ext));
    rig.press_in(cx, Target::Settings, "enter");
    assert_eq!(current_row(cx, &rig), Field::WindowExtWidth.index());
    assert!(shows(
        cx,
        &rig,
        ("settings-row", Field::WindowExtWidth.index())
    ));
}

fn is_changed_only(cx: &mut TestAppContext, rig: &Rig) -> bool {
    let Some(window) = rig.settings_window(cx) else {
        return false;
    };
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find("settings-changed-chip")
            .and_then(|found| found.selected())
            == Some(true)
    })
    .expect("settings window")
}

fn find_text(cx: &mut TestAppContext, rig: &Rig) -> String {
    let Some(window) = rig.settings_window(cx) else {
        return String::new();
    };
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find("settings-find")
            .and_then(|found| found.value().map(str::to_owned))
            .unwrap_or_default()
    })
    .expect("settings window")
}

#[gpui_kit::test]
fn tab_order_from_find_walks_changed_chip_picker_row_and_inspector_buttons(
    cx: &mut TestAppContext,
) {
    let rig = open_resized(cx, 390., 700.);
    go_to(cx, &rig, Field::Density);
    rig.press_in(cx, Target::Settings, "left");

    // Focus Find; Shift+Tab in Find does nothing.
    rig.press_in(cx, Target::Settings, "ctrl-f");
    assert!(is_focused(cx, &rig, "settings-find"));
    rig.press_in(cx, Target::Settings, "shift-tab");
    assert!(
        is_focused(cx, &rig, "settings-find"),
        "Shift+Tab in Find must do nothing"
    );

    // Forward Tab: Find -> changed chip -> page picker -> list row -> Reset -> Open line.
    rig.press_in(cx, Target::Settings, "tab");
    assert!(is_focused(cx, &rig, "settings-changed-chip"));
    // Space toggles changed filter on; Enter toggles it back off.
    rig.press_in(cx, Target::Settings, "space");
    assert!(is_changed_only(cx, &rig));
    rig.press_in(cx, Target::Settings, "enter");
    assert!(!is_changed_only(cx, &rig));

    rig.press_in(cx, Target::Settings, "tab");
    assert!(is_focused(cx, &rig, "settings-page-picker"));
    // Enter on page picker opens the picker popup; Esc closes it.
    rig.press_in(cx, Target::Settings, "enter");
    assert!(shows(cx, &rig, "settings-page-picker-menu"));
    rig.press_in(cx, Target::Settings, "escape");
    assert!(!shows(cx, &rig, "settings-page-picker-menu"));

    rig.press_in(cx, Target::Settings, "tab");
    assert!(sheet_has_focus(cx, &rig));

    rig.press_in(cx, Target::Settings, "tab");
    assert!(is_focused(cx, &rig, "settings-stop-reset"));
    let reset_ring = bounds(cx, &rig, "settings-stop-reset");
    let reset_btn = bounds(cx, &rig, ("settings-reset", Field::Density.index()));
    assert!(reset_ring.size.width > reset_btn.size.width);

    rig.press_in(cx, Target::Settings, "tab");
    assert!(is_focused(cx, &rig, "settings-stop-locate"));

    // Shift+Tab walks back: Locate -> Reset -> Row.
    rig.press_in(cx, Target::Settings, "shift-tab");
    assert!(is_focused(cx, &rig, "settings-stop-reset"));
    rig.press_in(cx, Target::Settings, "shift-tab");
    assert!(sheet_has_focus(cx, &rig));
}

#[gpui_kit::test]
fn escape_chain_unwinds_innermost_first_one_step_per_press(cx: &mut TestAppContext) {
    let rig = open_resized(cx, 390., 700.);
    go_to(cx, &rig, Field::FontSize);
    rig.press_in(cx, Target::Settings, "right");

    // Activate changed filter + Find query "font" + typed editor + open picker popup.
    rig.click_in(cx, Target::Settings, "settings-changed-chip");
    assert!(is_changed_only(cx, &rig));
    rig.press_in(cx, Target::Settings, "ctrl-f");
    rig.input_in(cx, Target::Settings, "font");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(find_text(cx, &rig), "font");
    rig.press_in(cx, Target::Settings, "enter");
    assert!(sheet_has_focus(cx, &rig));

    // Open typed editor on FontSize, then open page picker popup on top.
    rig.press_in(cx, Target::Settings, "enter");
    assert!(rig.view.read_with(cx, |v, _| v.settings.is_editing()));
    rig.click_in(cx, Target::Settings, "settings-page-picker");
    assert!(shows(cx, &rig, "settings-page-picker-menu"));

    // 1. Esc closes picker popup; editor stays open.
    rig.press_in(cx, Target::Settings, "escape");
    assert!(!shows(cx, &rig, "settings-page-picker-menu"));
    assert!(rig.view.read_with(cx, |v, _| v.settings.is_editing()));

    // 2. Esc cancels editor; Find query and changed filter stay on.
    rig.press_in(cx, Target::Settings, "escape");
    assert!(!rig.view.read_with(cx, |v, _| v.settings.is_editing()));
    assert_eq!(find_text(cx, &rig), "font");
    assert!(is_changed_only(cx, &rig));

    // 3. Focus inspector item -> Esc returns to row; Find query and changed filter stay on.
    rig.press_in(cx, Target::Settings, "tab");
    assert!(is_focused(cx, &rig, "settings-stop-reset"));
    rig.press_in(cx, Target::Settings, "escape");
    assert!(sheet_has_focus(cx, &rig));
    assert_eq!(find_text(cx, &rig), "font");
    assert!(is_changed_only(cx, &rig));

    // 4. Esc clears Find words; changed filter stays on.
    rig.press_in(cx, Target::Settings, "escape");
    assert_eq!(find_text(cx, &rig), "");
    assert!(is_changed_only(cx, &rig));
    assert!(is_open(cx, &rig));

    // 5. Esc turns off changed filter; Settings stays open.
    rig.press_in(cx, Target::Settings, "escape");
    assert!(!is_changed_only(cx, &rig));
    assert!(is_open(cx, &rig));

    // 6. Esc closes Settings.
    rig.press_in(cx, Target::Settings, "escape");
    assert!(!is_open(cx, &rig));
}

#[gpui_kit::test]
fn ctrl_comma_closes_from_find_typed_editor_and_shortcuts_but_recorded_key_captures_it(
    cx: &mut TestAppContext,
) {
    // 1. Ctrl+, closes Settings from Find.
    let rig = open_resized(cx, 1040., 760.);
    rig.press_in(cx, Target::Settings, "ctrl-f");
    assert!(is_focused(cx, &rig, "settings-find"));
    rig.press_in(cx, Target::Settings, "ctrl-,");
    assert!(!is_open(cx, &rig), "Ctrl+, must close Settings from Find");

    // 2. Typed editor keeps Tab (no stop walk), and Ctrl+, closes Settings from typed editor.
    rig.press_in(cx, Target::Navo, "ctrl-,");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    go_to(cx, &rig, Field::FontSize);
    rig.press_in(cx, Target::Settings, "enter");
    assert!(rig.view.read_with(cx, |v, _| v.settings.is_editing()));
    rig.press_in(cx, Target::Settings, "tab");
    assert!(
        rig.view.read_with(cx, |v, _| v.settings.is_editing()),
        "Tab must stay in typed editor"
    );
    assert_eq!(
        crate::settings::section_of(current_row(cx, &rig)),
        Section::Appearance
    );
    rig.press_in(cx, Target::Settings, "ctrl-,");
    assert!(
        !is_open(cx, &rig),
        "Ctrl+, must close Settings from typed editor"
    );

    // 3. Ctrl+, closes Settings from Shortcuts.
    rig.press_in(cx, Target::Navo, "ctrl-,");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    rig.press_in(cx, Target::Settings, "ctrl-9");
    rig.press_in(cx, Target::Settings, "down");
    rig.press_in(cx, Target::Settings, "down");
    assert!(rig.view.read_with(cx, |v, _| v.is_showing_shortcuts()));
    rig.press_in(cx, Target::Settings, "ctrl-,");
    assert!(
        !is_open(cx, &rig),
        "Ctrl+, must close Settings from Shortcuts"
    );

    // 4. Recorded-key entry captures Ctrl+, (does not close Settings), Delete clears, Esc cancels.
    rig.press_in(cx, Target::Navo, "ctrl-,");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let view = rig.view.clone();
    cx.update_window(rig.window, |_, window, cx| {
        view.update(cx, |view, cx| view.start_edit(Field::SummonKey, window, cx));
    })
    .expect("navo window");
    cx.run_until_parked();
    assert!(shows(cx, &rig, "settings-record"));
    rig.press_in(cx, Target::Settings, "ctrl-,");
    assert!(
        is_open(cx, &rig),
        "recorded-key entry must capture Ctrl+, without closing Settings"
    );
    assert!(shows(cx, &rig, "settings-record"));
    rig.press_in(cx, Target::Settings, "escape");
    assert!(!shows(cx, &rig, "settings-record"));
    assert!(is_open(cx, &rig));
}

#[gpui_kit::test]
fn narrow_page_picker_tab_and_shift_tab_close_picker_without_switching_page(
    cx: &mut TestAppContext,
) {
    let rig = open_resized(cx, 390., 640.);
    assert_eq!(
        crate::settings::section_of(current_row(cx, &rig)),
        Section::Appearance
    );

    // Mouse-opened picker + Tab: closes picker, stays on Appearance, advances focus to list row.
    rig.click_in(cx, Target::Settings, "settings-page-picker");
    assert!(shows(cx, &rig, "settings-page-picker-menu"));
    rig.press_in(cx, Target::Settings, "tab");
    assert!(
        !shows(cx, &rig, "settings-page-picker-menu"),
        "Tab must close the narrow page picker"
    );
    assert_eq!(
        crate::settings::section_of(current_row(cx, &rig)),
        Section::Appearance,
        "Tab with open page picker must not switch pages"
    );
    assert!(
        sheet_has_focus(cx, &rig),
        "Tab from open page picker must move focus to the list row"
    );

    // Mouse-opened picker + Shift+Tab: closes picker, stays on Appearance, moves to previous stop.
    rig.click_in(cx, Target::Settings, "settings-page-picker");
    assert!(shows(cx, &rig, "settings-page-picker-menu"));
    rig.press_in(cx, Target::Settings, "shift-tab");
    assert!(
        !shows(cx, &rig, "settings-page-picker-menu"),
        "Shift+Tab must close the narrow page picker"
    );
    assert_eq!(
        crate::settings::section_of(current_row(cx, &rig)),
        Section::Appearance,
        "Shift+Tab with open page picker must not switch pages"
    );
    assert!(
        is_focused(cx, &rig, "settings-find"),
        "Shift+Tab from open page picker must move focus to Find"
    );

    // Keyboard-opened picker (Find -> Tab -> Enter) + Tab: closes picker, stays on Appearance.
    rig.press_in(cx, Target::Settings, "tab");
    assert!(is_focused(cx, &rig, "settings-page-picker"));
    rig.press_in(cx, Target::Settings, "enter");
    assert!(shows(cx, &rig, "settings-page-picker-menu"));
    rig.press_in(cx, Target::Settings, "tab");
    assert!(!shows(cx, &rig, "settings-page-picker-menu"));
    assert_eq!(
        crate::settings::section_of(current_row(cx, &rig)),
        Section::Appearance
    );
    assert!(sheet_has_focus(cx, &rig));
}

#[gpui_kit::test]
fn inline_value_editor_aligns_save_and_cancel_with_input_row(cx: &mut TestAppContext) {
    let rig = open_resized(cx, 1040., 760.);
    go_to(cx, &rig, Field::FontSize);
    rig.press_in(cx, Target::Settings, "enter");
    assert!(shows(cx, &rig, "settings-input"));

    let input = bounds(cx, &rig, "settings-input");
    let save = bounds(cx, &rig, "settings-edit-save");
    let cancel = bounds(cx, &rig, "settings-edit-cancel");
    let save_cancel_dy = (save.center().y - cancel.center().y).abs();
    let save_input_dy = (save.center().y - input.center().y).abs();
    assert!(
        save_cancel_dy <= px(1.),
        "Cancel must align vertically with Save: save={save:?} cancel={cancel:?}"
    );
    assert!(
        save_input_dy <= px(1.),
        "Save must align vertically with input: save={save:?} input={input:?}"
    );
}

#[gpui_kit::test]
fn narrow_footer_hints_fit_within_390px_without_clipping(cx: &mut TestAppContext) {
    let rig = open_resized(cx, 390., 640.);
    go_to(cx, &rig, Field::Density);
    // Change Density so the maximum set of hints (including F8 Reset) is rendered.
    rig.press_in(cx, Target::Settings, "left");

    let window = rig.settings_window(cx).expect("settings window");
    let (container_right, chips) = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let container = window
                .try_find("settings-hints")
                .map(|found| found.bounds().right())
                .unwrap_or(px(390.));
            let chips: Vec<(usize, String, Bounds<Pixels>)> = (0..10usize)
                .filter_map(|index| {
                    let found = window.try_find(("settings-hint", index))?;
                    Some((
                        index,
                        found.label().unwrap_or_default().to_owned(),
                        found.bounds(),
                    ))
                })
                .collect();
            (container, chips)
        })
        .expect("settings window");

    assert!(!chips.is_empty(), "narrow footer must show shortcut hints");
    assert!(
        container_right <= px(390.),
        "footer container must fit inside 390px: right={container_right:?}"
    );
    for (index, text, chip) in chips {
        assert!(
            chip.left() >= px(0.) && chip.right() <= container_right && chip.right() <= px(390.),
            "footer hint #{index} ({text:?}) clips outside 390px: chip={chip:?} container_right={container_right:?}"
        );
        assert!(
            chip.size.width > px(0.) && chip.size.height > px(0.),
            "footer hint #{index} ({text:?}) must keep positive size: {chip:?}"
        );
    }
}
