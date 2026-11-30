//! Contrast of file-row text over the translucent washes, composited on both pane grounds.

use gpui_kit::Hsla;

use super::every_theme;
use crate::tokens::{Theme, contrast_ratio};

fn grounds(theme: &Theme) -> [(&'static str, Hsla); 2] {
    [("active", theme.panes.active), ("idle", theme.panes.idle)]
}

/// Every text colour a file row draws, with the ground and wash it sits on.
fn row_pairs(theme: &Theme) -> Vec<(String, Hsla, Hsla)> {
    let (c, p) = (theme.colors, theme.panes);
    let mut pairs = Vec::new();
    for (ground_name, ground) in grounds(theme) {
        let plain = [
            ("plain", ground),
            ("hover", ground.blend(p.hover)),
            ("cursor", ground.blend(p.cursor)),
        ];
        for (row_name, row) in plain {
            pairs.push((format!("text on {ground_name} {row_name}"), c.text, row));
            pairs.push((format!("muted on {ground_name} {row_name}"), c.muted, row));
        }
        // A marked cursor row paints the cursor wash instead of the mark wash.
        for (row_name, wash) in [("marked", p.mark), ("marked cursor", p.cursor)] {
            let name = format!("mark text on {ground_name} {row_name}");
            pairs.push((name, p.mark_text, ground.blend(wash)));
        }
    }
    pairs
}

#[test]
fn pane_grounds_are_opaque_and_differ() {
    for (label, theme) in every_theme() {
        let p = theme.panes;
        assert_eq!(p.active.a, 1.0, "{label}: active ground");
        assert_eq!(p.idle.a, 1.0, "{label}: idle ground");
        assert_ne!(p.active, p.idle, "{label}: the panes look the same");
    }
}

#[test]
fn row_text_reads_at_four_and_a_half_to_one_on_every_row_state() {
    for (label, theme) in every_theme() {
        for (name, text, row) in row_pairs(&theme) {
            let ratio = contrast_ratio(text, row);
            assert!(ratio >= 4.5, "{label}: {name} is {ratio:.2}:1");
        }
    }
}

#[test]
fn the_pane_edge_stands_out_three_to_one_on_both_grounds() {
    for (label, theme) in every_theme() {
        for (ground_name, ground) in grounds(&theme) {
            let ratio = contrast_ratio(theme.panes.edge, ground);
            assert!(
                ratio >= 3.0,
                "{label}: edge on {ground_name} is {ratio:.2}:1"
            );
        }
    }
}
