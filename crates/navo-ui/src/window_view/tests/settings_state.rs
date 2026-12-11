use std::time::Duration;

use gpui_kit::component::theme::Theme as KitTheme;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Hsla, TestAppContext, VisualTestContext, px, size,
};

use super::app_menu::{Rig, Target, rig};
use super::settings_sheet::go_to;
use crate::chrome_texture::{ChromeSurface, reset_stats, stats};
use crate::settings::{Change, FIELDS, Field, Values};
use crate::tokens::{self, ColorTheme, Density, SyntaxTheme, ThemeChoice};
use crate::window_view::SettingsNews;

fn settle_motion(cx: &mut TestAppContext, rig: &Rig) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.update_window(rig.window, |_, window, cx| window.render_frame(cx))
        .expect("window");
    if let Some(settings) = rig.settings_window(cx) {
        let _ = cx.update_window(settings, |_, window, cx| window.render_frame(cx));
    }
}

fn open(cx: &mut TestAppContext, rig: &Rig) {
    rig.press(cx, "ctrl-,");
    settle_motion(cx, rig);
}

fn row_of(field: Field) -> usize {
    FIELDS
        .iter()
        .position(|spec| spec.field == field)
        .expect("every field has a row")
}

fn label(cx: &mut TestAppContext, rig: &Rig, id: impl Into<ElementId>) -> Option<String> {
    let window = rig.settings_window(cx)?;
    let id = id.into();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(id)
            .filter(|found| found.visible())
            .and_then(|found| found.label().map(str::to_owned))
    })
    .expect("settings window")
}

fn state(cx: &mut TestAppContext, rig: &Rig, field: Field) -> Option<String> {
    label(cx, rig, ("settings-state", row_of(field)))
}

fn shows(cx: &mut TestAppContext, rig: &Rig, id: impl Into<ElementId>) -> bool {
    let Some(window) = rig.settings_window(cx) else {
        return false;
    };
    let id = id.into();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some_and(|found| found.visible())
    })
    .expect("settings window")
}

fn is_disabled(cx: &mut TestAppContext, rig: &Rig, id: impl Into<ElementId>) -> Option<bool> {
    let window = rig.settings_window(cx)?;
    let id = id.into();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).and_then(|found| found.disabled())
    })
    .expect("settings window")
}

fn footer(cx: &mut TestAppContext, rig: &Rig) -> Option<String> {
    label(cx, rig, "settings-footer")
}

fn footer_for(count: usize) -> Option<String> {
    Some(format!(
        "Applied live · Saved to navo.toml · {count} changed"
    ))
}

fn height_of_row(cx: &mut TestAppContext, rig: &Rig, row: usize) -> gpui_kit::Pixels {
    let window = rig.settings_window(cx).expect("settings window");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find(("settings-row", row)).bounds().size.height
    })
    .expect("settings window")
}

fn send(cx: &mut TestAppContext, rig: &Rig, values: Values, generation: u64) {
    assert!(rig.news.send(SettingsNews::Applied { values, generation }));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn every_row_starts_at_default_with_a_live_chip(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    open(cx, &rig);
    assert_eq!(state(cx, &rig, Field::Theme).as_deref(), Some("Default"));
    go_to(cx, &rig, Field::Density);
    assert_eq!(state(cx, &rig, Field::Density).as_deref(), Some("Default"));
    assert_eq!(
        is_disabled(cx, &rig, ("settings-reset", row_of(Field::Density))),
        Some(true)
    );
    assert_eq!(label(cx, &rig, "settings-live").as_deref(), Some("Live"));
    assert_eq!(footer(cx, &rig), footer_for(0));
}

#[gpui_kit::test]
fn a_change_in_the_sheet_marks_its_row_changed_with_a_dot_and_reset(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    open(cx, &rig);
    go_to(cx, &rig, Field::Density);
    rig.press_in(cx, Target::Settings, "left");
    let row = row_of(Field::Density);
    assert_eq!(state(cx, &rig, Field::Density).as_deref(), Some("Changed"));
    assert!(shows(cx, &rig, ("settings-dot", row)));
    assert!(shows(cx, &rig, ("settings-reset", row)));
    rig.press_in(cx, Target::Settings, "up");
    assert_eq!(
        state(cx, &rig, Field::ColorTheme).as_deref(),
        Some("Default")
    );
    assert_eq!(footer(cx, &rig), footer_for(1));
}

#[gpui_kit::test]
fn a_hand_edit_marks_its_row_changed(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    open(cx, &rig);
    go_to(cx, &rig, Field::Density);
    let edited = Values::default().with(&Change::density(Density::Compact));
    send(cx, &rig, edited, 1);
    assert_eq!(state(cx, &rig, Field::Density).as_deref(), Some("Changed"));
    assert_eq!(footer(cx, &rig), footer_for(1));
}

#[gpui_kit::test]
fn a_value_the_ledger_follows_stays_default_off_the_built_in_default(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    open(cx, &rig);
    go_to(cx, &rig, Field::Density);
    let following = Values::default()
        .with(&Change::density(Density::Compact))
        .marked(|_| false);
    send(cx, &rig, following, 1);
    assert_eq!(cx.read(|cx| tokens::current(cx).density), Density::Compact);
    assert_eq!(state(cx, &rig, Field::Density).as_deref(), Some("Default"));
    assert_eq!(footer(cx, &rig), footer_for(0));
}

#[gpui_kit::test]
fn reset_returns_the_row_to_default_and_the_count_drops(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    open(cx, &rig);
    go_to(cx, &rig, Field::Density);
    rig.press_in(cx, Target::Settings, "left");
    rig.click_in(
        cx,
        Target::Settings,
        ("settings-reset", row_of(Field::Density)),
    );
    let last = rig.store.changes.lock().expect("changes").last().cloned();
    assert_eq!(last, Some(Change::reset(Field::Density)));
    assert_eq!(cx.read(|cx| tokens::current(cx).density), Density::Normal);
    assert_eq!(state(cx, &rig, Field::Density).as_deref(), Some("Default"));
    assert_eq!(
        is_disabled(cx, &rig, ("settings-reset", row_of(Field::Density))),
        Some(true)
    );
    assert_eq!(footer(cx, &rig), footer_for(0));
}

#[gpui_kit::test]
fn rows_keep_their_height_when_the_key_line_appears(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    open(cx, &rig);
    let row = row_of(Field::Font);
    let away = height_of_row(cx, &rig, row);
    go_to(cx, &rig, Field::Font);
    assert!(shows(cx, &rig, "settings-key"));
    assert_eq!(height_of_row(cx, &rig, row), away);
}

fn last_change(rig: &Rig) -> Option<Change> {
    rig.store.changes.lock().expect("changes").last().cloned()
}

fn hint_labels(cx: &mut TestAppContext, rig: &Rig) -> Vec<String> {
    (0..8usize)
        .filter_map(|index| label(cx, rig, ("settings-hint", index)))
        .collect()
}

#[gpui_kit::test]
fn ctrl_z_after_reset_brings_the_old_value_back_as_changed(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    open(cx, &rig);
    go_to(cx, &rig, Field::Density);
    rig.press_in(cx, Target::Settings, "left");
    rig.click_in(
        cx,
        Target::Settings,
        ("settings-reset", row_of(Field::Density)),
    );
    rig.press_in(cx, Target::Settings, "ctrl-z");
    assert_eq!(last_change(&rig), Some(Change::density(Density::Compact)));
    assert_eq!(cx.read(|cx| tokens::current(cx).density), Density::Compact);
    assert_eq!(state(cx, &rig, Field::Density).as_deref(), Some("Changed"));
}

#[gpui_kit::test]
fn ctrl_z_after_reset_of_a_key_without_a_default_writes_it_back(cx: &mut TestAppContext) {
    let values = Values::default().with(&Change::text(Field::EditorPath, "code"));
    let rig = super::app_menu::rig_on(cx, values, None);
    rig.store
        .present
        .lock()
        .expect("present")
        .push(Field::EditorPath);
    open(cx, &rig);
    go_to(cx, &rig, Field::EditorPath);
    rig.press_in(cx, Target::Settings, "f8");
    assert_eq!(last_change(&rig), Some(Change::reset(Field::EditorPath)));
    assert_eq!(
        state(cx, &rig, Field::EditorPath).as_deref(),
        Some("Default")
    );
    rig.press_in(cx, Target::Settings, "ctrl-z");
    assert_eq!(
        last_change(&rig),
        Some(Change::text(Field::EditorPath, "code"))
    );
    assert_eq!(
        state(cx, &rig, Field::EditorPath).as_deref(),
        Some("Changed")
    );
}

#[gpui_kit::test]
fn f8_resets_a_changed_row_and_its_hint_shows_only_there(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    open(cx, &rig);
    go_to(cx, &rig, Field::Density);
    assert!(!hint_labels(cx, &rig).contains(&"Reset".to_owned()));
    let before = rig.store.changes.lock().expect("changes").len();
    rig.press_in(cx, Target::Settings, "f8");
    assert_eq!(rig.store.changes.lock().expect("changes").len(), before);
    rig.press_in(cx, Target::Settings, "left");
    assert!(hint_labels(cx, &rig).contains(&"Reset".to_owned()));
    rig.press_in(cx, Target::Settings, "f8");
    assert_eq!(last_change(&rig), Some(Change::reset(Field::Density)));
    assert_eq!(state(cx, &rig, Field::Density).as_deref(), Some("Default"));
    assert!(!hint_labels(cx, &rig).contains(&"Reset".to_owned()));
}

fn keyword_colour(cx: &mut TestAppContext) -> Option<Hsla> {
    cx.read(|cx| {
        let theme = &KitTheme::global(cx).highlight_theme;
        theme.style("keyword").and_then(|style| style.color)
    })
}

#[gpui_kit::test]
fn a_syntax_theme_pick_in_the_sheet_recolours_the_highlight_theme_live(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::Light);
    open(cx, &rig);
    go_to(cx, &rig, Field::TextSyntaxTheme);
    let iron = keyword_colour(cx);
    assert!(iron.is_some());
    rig.press_in(cx, Target::Settings, "right");
    let mocha = Change::syntax_theme(SyntaxTheme::Mocha);
    assert_eq!(last_change(&rig), Some(mocha));
    assert_eq!(cx.read(|cx| tokens::current(cx).syntax), SyntaxTheme::Mocha);
    assert_ne!(keyword_colour(cx), iron);
    rig.press_in(cx, Target::Settings, "left");
    assert_eq!(
        cx.read(|cx| tokens::current(cx).syntax),
        SyntaxTheme::OxidisedIron
    );
    assert_eq!(keyword_colour(cx), iron);
}

#[gpui_kit::test]
fn a_hand_edited_syntax_theme_applies_live(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::Light);
    let iron = keyword_colour(cx);
    let edited = Values::default().with(&Change::syntax_theme(SyntaxTheme::Mocha));
    send(cx, &rig, edited, 1);
    assert_eq!(cx.read(|cx| tokens::current(cx).syntax), SyntaxTheme::Mocha);
    assert_ne!(keyword_colour(cx), iron);
}

#[gpui_kit::test]
fn a_colour_theme_pick_in_the_sheet_recolours_the_app_live(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::Light);
    open(cx, &rig);
    go_to(cx, &rig, Field::ColorTheme);
    let sea = cx.read(|cx| tokens::current(cx).colors);
    rig.press_in(cx, Target::Settings, "right");
    let red_bill = Change::color_theme(ColorTheme::RedBill);
    assert_eq!(last_change(&rig), Some(red_bill));
    assert_eq!(
        cx.read(|cx| tokens::current(cx).color_theme),
        ColorTheme::RedBill
    );
    assert_ne!(cx.read(|cx| tokens::current(cx).colors.accent), sea.accent);
    rig.press_in(cx, Target::Settings, "left");
    assert_eq!(cx.read(|cx| tokens::current(cx).colors), sea);
}

#[gpui_kit::test]
fn a_hand_edited_colour_theme_applies_live(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::Dark);
    let edited = Values::default()
        .with(&Change::theme(ThemeChoice::Dark))
        .with(&Change::color_theme(ColorTheme::Grain));
    send(cx, &rig, edited, 1);
    let theme = cx.read(|cx| tokens::current(cx).clone());
    assert_eq!(theme.color_theme, ColorTheme::Grain);
    assert_eq!(theme.mode, tokens::Mode::Dark);
}

#[gpui_kit::test]
fn new_palette_and_rich_texture_survive_mode_change_and_reopen(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::Light);
    open(cx, &rig);
    let pelagic_index = ColorTheme::ALL
        .iter()
        .position(|theme| *theme == ColorTheme::PelagicTide)
        .expect("PelagicTide in catalog");
    go_to(cx, &rig, Field::ColorTheme);
    rig.click_in(
        cx,
        Target::Settings,
        ("settings-color-theme", pelagic_index),
    );
    go_to(cx, &rig, Field::ChromeTexture);
    rig.press_in(cx, Target::Settings, "right");
    assert_eq!(
        last_change(&rig),
        Some(Change::chrome_texture(navo_store::ChromeTexture::Rich))
    );
    rig.press_in(cx, Target::Settings, "up");
    rig.press_in(cx, Target::Settings, "up");
    rig.press_in(cx, Target::Settings, "right");
    assert_eq!(last_change(&rig), Some(Change::theme(ThemeChoice::Dark)));

    rig.press_in(cx, Target::Settings, "escape");
    settle_motion(cx, &rig);
    open(cx, &rig);

    let live = cx.read(|cx| tokens::current(cx).clone());
    assert_eq!(live.color_theme, ColorTheme::PelagicTide);
    assert_eq!(live.mode, tokens::Mode::Dark);
    assert_eq!(
        state(cx, &rig, Field::ColorTheme).as_deref(),
        Some("Changed")
    );
    assert_eq!(
        state(cx, &rig, Field::ChromeTexture).as_deref(),
        Some("Changed")
    );
    let changes = rig.store.changes.lock().expect("changes").clone();
    assert!(changes.contains(&Change::color_theme(ColorTheme::PelagicTide)));
    assert!(changes.contains(&Change::chrome_texture(navo_store::ChromeTexture::Rich)));
}

fn high_contrast_fixture() -> tokens::SystemPalette {
    tokens::SystemPalette {
        window: gpui_kit::black(),
        window_text: gpui_kit::white(),
        highlight: gpui_kit::white(),
        highlight_text: gpui_kit::black(),
        button_face: gpui_kit::white(),
        button_text: gpui_kit::black(),
        gray_text: gpui_kit::rgb(0x767676).into(),
        hot_light: gpui_kit::white(),
    }
}

fn reactivate(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle) {
    gpui_kit::VisualTestContext::from_window(window, cx).deactivate_window();
    cx.update_window(window, |_, window, _| window.activate_window())
        .expect("activate window");
    cx.run_until_parked();
}

fn set_policy(
    cx: &mut TestAppContext,
    reduce_motion: bool,
    system_palette: tokens::SystemPaletteRead,
    transparency_effects: Option<bool>,
) {
    cx.update(|cx| {
        cx.set_reduce_motion(reduce_motion);
        cx.set_global(tokens::SystemPolicyOverride {
            system_palette: Some(system_palette),
            transparency_effects: Some(transparency_effects),
            animations_enabled: Some(Some(true)),
        });
    });
}

fn assert_forced_off(
    cx: &mut TestAppContext,
    rig: &Rig,
    reason: tokens::TextureOverrideReason,
    is_contrast: bool,
    writes_before: usize,
) {
    let live = cx.read(|cx| tokens::current(cx).clone());
    assert_eq!(live.is_contrast, is_contrast);
    assert_eq!(
        live.chrome_texture,
        tokens::EffectiveTexture {
            strength: tokens::ChromeTexture::Off,
            forced_off_reason: Some(reason),
        }
    );
    assert!(label(cx, rig, "settings-chrome-texture-override").is_some());
    assert_eq!(
        state(cx, rig, Field::ChromeTexture).as_deref(),
        Some("Changed")
    );
    assert_eq!(
        rig.store.changes.lock().expect("changes").len(),
        writes_before
    );
}

#[gpui_kit::test]
fn chrome_texture_off_and_subtle_follow_saved_choice_without_override_note(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx, ThemeChoice::Light);
    open(cx, &rig);

    // (b) Subtle default + normal OS state -> Subtle, no override note.
    assert_eq!(
        cx.read(|cx| tokens::current(cx).chrome_texture),
        tokens::EffectiveTexture {
            strength: tokens::ChromeTexture::Subtle,
            forced_off_reason: None,
        }
    );
    assert!(!shows(cx, &rig, "settings-chrome-texture-override"));

    // (a) Off + normal OS state -> Off, no override note.
    go_to(cx, &rig, Field::ChromeTexture);
    rig.press_in(cx, Target::Settings, "left");
    assert_eq!(
        cx.read(|cx| tokens::current(cx).chrome_texture),
        tokens::EffectiveTexture::OFF
    );
    assert!(!shows(cx, &rig, "settings-chrome-texture-override"));
}

fn stage_os_policy(
    cx: &mut TestAppContext,
    system_palette: tokens::SystemPaletteRead,
    animations_enabled: Option<bool>,
    transparency_effects: Option<bool>,
) {
    cx.update(|cx| {
        cx.set_global(tokens::SystemPolicyOverride {
            system_palette: Some(system_palette),
            transparency_effects: Some(transparency_effects),
            animations_enabled: Some(animations_enabled),
        });
    });
    cx.run_until_parked();
}

fn deliver_appearance_change(cx: &mut TestAppContext, rig: &Rig) {
    cx.update_window(rig.window, |_, window, cx| {
        rig.view.update(cx, |view, cx| {
            view.appearance_changed(window, cx);
        });
    })
    .expect("deliver appearance callback");
    cx.run_until_parked();
}

fn assert_idle_forced_off(
    cx: &TestAppContext,
    rig: &Rig,
    reason: tokens::TextureOverrideReason,
    is_contrast: bool,
    writes_before: usize,
) {
    let live = cx.read(|cx| tokens::current(cx).clone());
    assert_eq!(live.is_contrast, is_contrast);
    assert_eq!(
        live.chrome_texture,
        tokens::EffectiveTexture {
            strength: tokens::ChromeTexture::Off,
            forced_off_reason: Some(reason),
        }
    );
    assert_eq!(cx.read(stats).live_tiles, 0, "tile must evict immediately");
    assert_eq!(
        rig.store.changes.lock().expect("changes").len(),
        writes_before
    );
}

fn assert_idle_rich(cx: &TestAppContext, rig: &Rig, writes_before: usize) {
    let live = cx.read(|cx| tokens::current(cx).clone());
    assert!(!live.is_contrast);
    assert_eq!(
        live.chrome_texture,
        tokens::EffectiveTexture {
            strength: tokens::ChromeTexture::Rich,
            forced_off_reason: None,
        }
    );
    assert_eq!(cx.read(stats).live_tiles, 1, "Rich tile must be live");
    assert_eq!(
        rig.store.changes.lock().expect("changes").len(),
        writes_before
    );
}

fn assert_rich_restored(cx: &mut TestAppContext, rig: &Rig, writes_before: usize) {
    assert_eq!(
        cx.read(|cx| tokens::current(cx).chrome_texture),
        tokens::EffectiveTexture {
            strength: tokens::ChromeTexture::Rich,
            forced_off_reason: None,
        }
    );
    assert!(!shows(cx, rig, "settings-chrome-texture-override"));
    assert_eq!(
        state(cx, rig, Field::ChromeTexture).as_deref(),
        Some("Changed")
    );
    assert_eq!(
        rig.store.changes.lock().expect("changes").len(),
        writes_before
    );
}

#[gpui_kit::test]
fn chrome_texture_accessibility_overrides_keep_saved_choice_without_disk_writes(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx, ThemeChoice::Light);
    open(cx, &rig);
    let settings_win = rig.settings_window(cx).expect("settings window");

    go_to(cx, &rig, Field::ChromeTexture);
    rig.press_in(cx, Target::Settings, "right");
    assert_eq!(
        last_change(&rig),
        Some(Change::chrome_texture(navo_store::ChromeTexture::Rich))
    );
    let writes_before = rig.store.changes.lock().expect("changes").len();

    let cases = [
        (
            true,
            tokens::SystemPaletteRead::Inactive,
            Some(true),
            settings_win,
            tokens::TextureOverrideReason::ReducedEffects,
            false,
        ),
        (
            false,
            tokens::SystemPaletteRead::Inactive,
            Some(false),
            settings_win,
            tokens::TextureOverrideReason::ReducedEffects,
            false,
        ),
        (
            false,
            tokens::SystemPaletteRead::Inactive,
            None,
            rig.window,
            tokens::TextureOverrideReason::ReducedEffects,
            false,
        ),
        (
            false,
            tokens::SystemPaletteRead::QueryFailed,
            Some(true),
            settings_win,
            tokens::TextureOverrideReason::SystemPolicyUnavailable,
            false,
        ),
        (
            false,
            tokens::SystemPaletteRead::Active(high_contrast_fixture()),
            Some(false),
            settings_win,
            tokens::TextureOverrideReason::Both,
            true,
        ),
        (
            false,
            tokens::SystemPaletteRead::Inactive,
            Some(false),
            settings_win,
            tokens::TextureOverrideReason::ReducedEffects,
            false,
        ),
    ];
    for (reduce_motion, palette, transparency, target, reason, is_contrast) in cases {
        set_policy(cx, reduce_motion, palette, transparency);
        reactivate(cx, target);
        assert_forced_off(cx, &rig, reason, is_contrast, writes_before);
    }

    set_policy(cx, false, tokens::SystemPaletteRead::Inactive, Some(true));
    reactivate(cx, settings_win);
    assert_rich_restored(cx, &rig, writes_before);
}

fn settle_settings_frames(cx: &mut TestAppContext, window: AnyWindowHandle) {
    for _ in 0..4 {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.simulate_next_frame(cx);
        })
        .expect("render and pump settings frame");
        cx.run_until_parked();
    }
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .expect("settled settings render");
}

fn repaint_settings(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.render_frame(cx);
    })
    .expect("repaint settings");
}

fn open_rich_settings(cx: &mut TestAppContext) -> (Rig, AnyWindowHandle) {
    let rig = rig(cx, ThemeChoice::Dark);
    set_policy(cx, false, tokens::SystemPaletteRead::Inactive, Some(true));
    open(cx, &rig);
    let settings_win = rig.settings_window(cx).expect("settings window");
    go_to(cx, &rig, Field::ChromeTexture);
    rig.press_in(cx, Target::Settings, "right");
    settle_settings_frames(cx, settings_win);
    (rig, settings_win)
}

#[gpui_kit::test]
fn settings_appearance_hero_draws_on_desktop_and_narrow_and_zero_on_other_pages(
    cx: &mut TestAppContext,
) {
    let (rig, settings_win) = open_rich_settings(cx);

    // Desktop width: Appearance hero draws SettingsHero; Settings title bar stays flat.
    VisualTestContext::from_window(settings_win, cx).simulate_resize(size(px(960.), px(640.)));
    settle_settings_frames(cx, settings_win);
    cx.update(reset_stats);
    repaint_settings(cx, settings_win);
    assert!(
        shows(cx, &rig, "settings-appearance-hero"),
        "Appearance page must show local hero"
    );
    let desktop = cx.read(stats);
    assert!(
        desktop.draws_for(ChromeSurface::SettingsHero) >= 1,
        "Appearance hero must draw SettingsHero texture"
    );
    assert_eq!(
        desktop.draws_for(ChromeSurface::TitleBar),
        0,
        "Settings window title bar must stay flat"
    );

    // Narrow 390 px width: hero stays visible, fits within 390 px, and draws texture.
    VisualTestContext::from_window(settings_win, cx).simulate_resize(size(px(390.), px(640.)));
    settle_settings_frames(cx, settings_win);
    cx.update(reset_stats);
    repaint_settings(cx, settings_win);
    cx.update_window(settings_win, |_, window, _| {
        let hero = window.find("settings-appearance-hero");
        assert!(hero.visible());
        let width = hero.bounds().size.width;
        assert!(width > px(0.) && width <= px(390.), "hero width {width:?}");
    })
    .expect("narrow hero bounds");
    assert!(
        cx.read(stats).draws_for(ChromeSurface::SettingsHero) >= 1,
        "narrow Appearance hero must draw SettingsHero texture"
    );

    // Other Settings pages draw 0 SettingsHero texture.
    for field in [Field::WindowPathBar, Field::HiddenFiles] {
        go_to(cx, &rig, field);
        settle_settings_frames(cx, settings_win);
        cx.update(reset_stats);
        repaint_settings(cx, settings_win);
        assert!(!shows(cx, &rig, "settings-appearance-hero"));
        assert_eq!(
            cx.read(stats).draws_for(ChromeSurface::SettingsHero),
            0,
            "{field:?} page must draw 0 SettingsHero textures"
        );
    }
}

#[gpui_kit::test]
fn settings_appearance_hero_draws_zero_tiles_when_off_or_high_contrast(cx: &mut TestAppContext) {
    let (rig, settings_win) = open_rich_settings(cx);

    // ChromeTexture::Off on Appearance -> hero stays visible (flat), 0 total draws & 0 live tiles.
    rig.press_in(cx, Target::Settings, "left");
    rig.press_in(cx, Target::Settings, "left");
    settle_settings_frames(cx, settings_win);
    cx.update(reset_stats);
    repaint_settings(cx, settings_win);
    assert!(shows(cx, &rig, "settings-appearance-hero"));
    assert_eq!(cx.read(stats).total_draws(), 0);
    assert_eq!(cx.read(stats).live_tiles, 0);

    // Back to Rich, then enable High Contrast -> 0 total draws and 0 live tiles.
    rig.press_in(cx, Target::Settings, "right");
    rig.press_in(cx, Target::Settings, "right");
    settle_settings_frames(cx, settings_win);
    set_policy(
        cx,
        false,
        tokens::SystemPaletteRead::Active(high_contrast_fixture()),
        Some(true),
    );
    reactivate(cx, settings_win);
    settle_settings_frames(cx, settings_win);
    cx.update(reset_stats);
    repaint_settings(cx, settings_win);
    assert!(shows(cx, &rig, "settings-appearance-hero"));
    assert_eq!(cx.read(stats).total_draws(), 0);
    assert_eq!(cx.read(stats).live_tiles, 0);
}

#[gpui_kit::test]
fn chrome_texture_idle_reduce_motion_evicts_and_restores_via_refresh_windows_only(
    cx: &mut TestAppContext,
) {
    let (rig, _settings_win) = open_rich_settings(cx);
    settle_settings_frames(cx, rig.window);
    let writes_before = rig.store.changes.lock().expect("changes").len();
    assert_idle_rich(cx, &rig, writes_before);

    // Idle window: set_reduce_motion(true) + run_until_parked() alone (no manual render/refresh/
    // apply_theme) must schedule redraw via GPUI's refresh_windows(), flatten to Off, and evict.
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.run_until_parked();
    assert_idle_forced_off(
        cx,
        &rig,
        tokens::TextureOverrideReason::ReducedEffects,
        false,
        writes_before,
    );
    assert_forced_off(
        cx,
        &rig,
        tokens::TextureOverrideReason::ReducedEffects,
        false,
        writes_before,
    );

    // Clearing reduce_motion on the idle window must restore Rich and rebuild the tile with
    // run_until_parked() alone.
    cx.update(|cx| cx.set_reduce_motion(false));
    cx.run_until_parked();
    assert_idle_rich(cx, &rig, writes_before);
    assert_rich_restored(cx, &rig, writes_before);
}

#[gpui_kit::test]
fn chrome_texture_idle_appearance_callback_evicts_and_restores_across_os_policies(
    cx: &mut TestAppContext,
) {
    let (rig, _settings_win) = open_rich_settings(cx);
    settle_settings_frames(cx, rig.window);
    let writes_before = rig.store.changes.lock().expect("changes").len();
    assert_idle_rich(cx, &rig, writes_before);

    let cases = [
        (
            tokens::SystemPaletteRead::QueryFailed,
            Some(true),
            Some(true),
            tokens::TextureOverrideReason::SystemPolicyUnavailable,
            false,
        ),
        (
            tokens::SystemPaletteRead::Inactive,
            Some(false),
            Some(true),
            tokens::TextureOverrideReason::ReducedEffects,
            false,
        ),
        (
            tokens::SystemPaletteRead::Inactive,
            Some(true),
            Some(false),
            tokens::TextureOverrideReason::ReducedEffects,
            false,
        ),
        (
            tokens::SystemPaletteRead::Inactive,
            Some(true),
            None,
            tokens::TextureOverrideReason::ReducedEffects,
            false,
        ),
        (
            tokens::SystemPaletteRead::Active(high_contrast_fixture()),
            Some(true),
            Some(true),
            tokens::TextureOverrideReason::HighContrast,
            true,
        ),
    ];

    for (palette, animations, transparency, reason, is_contrast) in cases {
        // Staging OS policy values alone must not auto-mutate an idle window until notified.
        stage_os_policy(cx, palette, animations, transparency);
        assert_idle_rich(cx, &rig, writes_before);

        // Delivering the window appearance callback while idle must immediately flatten & evict.
        deliver_appearance_change(cx, &rig);
        assert_idle_forced_off(cx, &rig, reason, is_contrast, writes_before);
        assert_forced_off(cx, &rig, reason, is_contrast, writes_before);

        // Clearing the OS policy and delivering the callback must restore Rich and its tile.
        stage_os_policy(
            cx,
            tokens::SystemPaletteRead::Inactive,
            Some(true),
            Some(true),
        );
        deliver_appearance_change(cx, &rig);
        assert_idle_rich(cx, &rig, writes_before);
        assert_rich_restored(cx, &rig, writes_before);
    }
}
