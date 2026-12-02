//! Tests for the settings navo pushes into the kit theme.

use gpui_kit::TestAppContext;
use gpui_kit::component::theme::Theme as KitTheme;

use crate::tokens::{ColorTheme, Mode, ThemeLook, apply, apply_look};

#[gpui_kit::test]
fn the_text_caret_stops_blinking_when_idle(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        for mode in [Mode::Light, Mode::Dark] {
            apply(mode, cx);
            let blink = KitTheme::global(cx).cursor_blink;
            assert!(
                blink.is_steady() || blink.idle_timeout().is_some(),
                "an idle focused field must not wake the app forever: {blink:?}"
            );
        }
    });
}

#[gpui_kit::test]
fn the_overlay_scrollbar_track_is_transparent_in_built_in_themes(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        for color_theme in ColorTheme::ALL {
            for mode in [Mode::Light, Mode::Dark] {
                apply_look(
                    mode,
                    ThemeLook {
                        color_theme,
                        ..ThemeLook::default()
                    },
                    cx,
                );
                let kit = KitTheme::global(cx);
                assert_eq!(
                    kit.colors.scrollbar.a, 0.0,
                    "{color_theme:?} {mode:?}: overlay scrollbar track must be transparent"
                );
                assert_eq!(
                    kit.tokens.scrollbar.color.a, 0.0,
                    "{color_theme:?} {mode:?}: kit token scrollbar track must be transparent"
                );
            }
        }
    });
}
