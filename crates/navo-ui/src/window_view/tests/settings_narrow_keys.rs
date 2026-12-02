//! Tests for Settings narrow layout (SW11) and Tab stops / key precedence (SW12).

use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext as _, Bounds, ElementId, Pixels, TestAppContext, VisualTestContext, px, size,
};

use super::app_menu::{Rig, Target, rig};
use super::settings_sheet::{go_to, label, shows};
use crate::settings::{Field, Section};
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
