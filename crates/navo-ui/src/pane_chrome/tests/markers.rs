use gpui_kit::Styled;

use super::super::{PaneMarks, card_header};
use crate::tokens::{ColorTheme, Mode, Theme, ThemeLook, contrast_ratio};

fn themes() -> impl Iterator<Item = Theme> {
    ColorTheme::ALL.into_iter().flat_map(|color_theme| {
        [Mode::Light, Mode::Dark].map(|mode| {
            Theme::with_look(
                mode,
                ThemeLook {
                    color_theme,
                    ..ThemeLook::default()
                },
            )
        })
    })
}

#[test]
fn numbers_need_three_shown_panes_and_the_target_tag_needs_two() {
    assert_eq!(PaneMarks::new(1, 1, true), PaneMarks::default());
    assert_eq!(
        PaneMarks::new(2, 2, true),
        PaneMarks {
            number: None,
            is_target: true,
        }
    );
    assert_eq!(PaneMarks::new(2, 1, false), PaneMarks::default());
    assert_eq!(
        PaneMarks::new(4, 3, false),
        PaneMarks {
            number: Some(3),
            is_target: false,
        }
    );
}

#[test]
fn the_target_tag_text_reads_at_four_and_a_half_to_one_on_both_pane_grounds() {
    for t in themes() {
        for (ground, color) in [("active", t.panes.active), ("idle", t.panes.idle)] {
            let ratio = contrast_ratio(t.colors.accent_text, color);
            assert!(
                ratio >= 4.5,
                "{:?} {:?} {ground}: {ratio}",
                t.color_theme,
                t.mode
            );
        }
    }
}

#[test]
fn card_header_rounds_only_its_top_corners() {
    for t in themes() {
        let mut header = card_header(&t);
        let radii = &header.style().corner_radii;
        let expected = Some(t.radii.card.into());
        assert_eq!(radii.top_left, expected, "{:?} {:?}", t.color_theme, t.mode);
        assert_eq!(
            radii.top_right, expected,
            "{:?} {:?}",
            t.color_theme, t.mode
        );
        assert_eq!(radii.bottom_left, None);
        assert_eq!(radii.bottom_right, None);
    }
}
