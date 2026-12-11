//! Contract tests for the four textured-theme palettes (TX2 & TX3).

use std::collections::HashSet;

use gpui_kit::{Hsla, Rgba, rgb};

use super::{MODES, is_opaque_srgb, themed};
use crate::tokens::{ColorTheme, Mode, contrast_ratio};

const MAX_CHANNEL_DELTA: f32 = 0.015;

fn assert_near_hex(label: &str, got: Hsla, want_hex: u32) {
    let got = Rgba::from(got);
    let want: Rgba = rgb(want_hex);
    let max_delta = (got.r - want.r)
        .abs()
        .max((got.g - want.g).abs())
        .max((got.b - want.b).abs());
    assert!(
        max_delta <= MAX_CHANNEL_DELTA,
        "{label}: got ({:.3}, {:.3}, {:.3}), want #{want_hex:06x} ({:.3}, {:.3}, {:.3}), delta={max_delta:.4}",
        got.r,
        got.g,
        got.b,
        want.r,
        want.g,
        want.b
    );
}

#[test]
fn all_ten_palettes_are_registered_with_unique_stable_ids() {
    let ids: Vec<&str> = ColorTheme::ALL.iter().map(|t| t.toml()).collect();
    assert_eq!(
        ids,
        vec![
            "open-sea",
            "red-bill",
            "black-cap",
            "fine-mesh",
            "grain",
            "ink-and-amber",
            "pelagic-tide",
            "nordic-slate",
            "verdant-archive",
            "glacier-brass",
        ]
    );
    let unique: HashSet<&str> = ids.iter().copied().collect();
    assert_eq!(unique.len(), 10);
    assert_eq!(ColorTheme::PelagicTide.toml(), "pelagic-tide");
    assert_eq!(ColorTheme::NordicSlate.toml(), "nordic-slate");
    assert_eq!(ColorTheme::VerdantArchive.toml(), "verdant-archive");
    assert_eq!(ColorTheme::GlacierBrass.toml(), "glacier-brass");
}

#[test]
fn pelagic_tide_and_nordic_slate_match_specimen_anchors() {
    let pt_dark = themed(ColorTheme::PelagicTide, Mode::Dark).colors;
    for (name, got, hex) in [
        ("pt dark rail", pt_dark.rail, 0x08131b),
        ("pt dark background", pt_dark.background, 0x0d1c27),
        ("pt dark surface", pt_dark.surface, 0x142836),
        ("pt dark selection", pt_dark.selection, 0x1c3c4c),
        ("pt dark line", pt_dark.line, 0x224152),
        ("pt dark faint", pt_dark.faint, 0x528799),
        ("pt dark text", pt_dark.text, 0xedf4f3),
        ("pt dark muted", pt_dark.muted, 0x91b1b2),
        ("pt dark accent", pt_dark.accent, 0x5cc9cc),
        ("pt dark ok", pt_dark.ok, 0x68ca96),
        ("pt dark warn", pt_dark.warn, 0xe8b85c),
    ] {
        assert_near_hex(name, got, hex);
    }

    let pt_light = themed(ColorTheme::PelagicTide, Mode::Light).colors;
    for (name, got, hex) in [
        ("pt light rail", pt_light.rail, 0xeff4f4),
        ("pt light background", pt_light.background, 0xffffff),
        ("pt light selection", pt_light.selection, 0xd5e5e6),
        ("pt light line", pt_light.line, 0xc2d4d6),
        ("pt light faint", pt_light.faint, 0x52787f),
        ("pt light text", pt_light.text, 0x0a1a24),
        ("pt light muted", pt_light.muted, 0x42606b),
        ("pt light accent", pt_light.accent, 0x156a73),
        ("pt light ok", pt_light.ok, 0x1f6d45),
        ("pt light warn", pt_light.warn, 0x8c5608),
        ("pt light mark", pt_light.mark, 0xb32e2e),
    ] {
        assert_near_hex(name, got, hex);
    }

    let ns_dark = themed(ColorTheme::NordicSlate, Mode::Dark).colors;
    for (name, got, hex) in [
        ("ns dark rail", ns_dark.rail, 0x0f141a),
        ("ns dark background", ns_dark.background, 0x161d25),
        ("ns dark surface", ns_dark.surface, 0x1f2833),
        ("ns dark selection", ns_dark.selection, 0x2b3a4a),
        ("ns dark line", ns_dark.line, 0x324152),
        ("ns dark faint", ns_dark.faint, 0x698199),
        ("ns dark text", ns_dark.text, 0xeef3f7),
        ("ns dark muted", ns_dark.muted, 0x99acb9),
        ("ns dark accent", ns_dark.accent, 0x7ec4e0),
        ("ns dark ok", ns_dark.ok, 0x6ec89a),
        ("ns dark warn", ns_dark.warn, 0xe6b764),
    ] {
        assert_near_hex(name, got, hex);
    }

    let ns_light = themed(ColorTheme::NordicSlate, Mode::Light).colors;
    for (name, got, hex) in [
        ("ns light rail", ns_light.rail, 0xf0f3f6),
        ("ns light background", ns_light.background, 0xffffff),
        ("ns light selection", ns_light.selection, 0xd8e3ec),
        ("ns light line", ns_light.line, 0xc5d1dc),
        ("ns light faint", ns_light.faint, 0x5b6f82),
        ("ns light text", ns_light.text, 0x11161c),
        ("ns light muted", ns_light.muted, 0x4d5e6e),
        ("ns light accent", ns_light.accent, 0x1c6282),
        ("ns light ok", ns_light.ok, 0x226c44),
        ("ns light warn", ns_light.warn, 0x89560a),
        ("ns light mark", ns_light.mark, 0xb33030),
    ] {
        assert_near_hex(name, got, hex);
    }
}

#[test]
fn verdant_archive_and_glacier_brass_match_specimen_anchors() {
    let va_dark = themed(ColorTheme::VerdantArchive, Mode::Dark).colors;
    for (name, got, hex) in [
        ("va dark rail", va_dark.rail, 0x0b1410),
        ("va dark background", va_dark.background, 0x12201a),
        ("va dark surface", va_dark.surface, 0x1b2e26),
        ("va dark selection", va_dark.selection, 0x254236),
        ("va dark line", va_dark.line, 0x2c4a3d),
        ("va dark faint", va_dark.faint, 0x628f7b),
        ("va dark text", va_dark.text, 0xeef4ef),
        ("va dark muted", va_dark.muted, 0x98b5a3),
        ("va dark accent", va_dark.accent, 0x76cf9e),
        ("va dark ok", va_dark.ok, 0x76cf9e),
        ("va dark warn", va_dark.warn, 0xe5bc64),
    ] {
        assert_near_hex(name, got, hex);
    }

    let va_light = themed(ColorTheme::VerdantArchive, Mode::Light).colors;
    for (name, got, hex) in [
        ("va light rail", va_light.rail, 0xeff3f0),
        ("va light background", va_light.background, 0xffffff),
        ("va light selection", va_light.selection, 0xd7e5dc),
        ("va light line", va_light.line, 0xc4d4c9),
        ("va light faint", va_light.faint, 0x557865),
        ("va light text", va_light.text, 0x0c1713),
        ("va light muted", va_light.muted, 0x435e51),
        ("va light accent", va_light.accent, 0x1f6b48),
        ("va light ok", va_light.ok, 0x1f6b48),
        ("va light warn", va_light.warn, 0x8b570a),
        ("va light mark", va_light.mark, 0xb2312b),
    ] {
        assert_near_hex(name, got, hex);
    }

    let gb_dark = themed(ColorTheme::GlacierBrass, Mode::Dark).colors;
    for (name, got, hex) in [
        ("gb dark rail", gb_dark.rail, 0x12151d),
        ("gb dark background", gb_dark.background, 0x1a1f2b),
        ("gb dark surface", gb_dark.surface, 0x242b3a),
        ("gb dark selection", gb_dark.selection, 0x343d4f),
        ("gb dark line", gb_dark.line, 0x3a4357),
        ("gb dark faint", gb_dark.faint, 0x7a8296),
        ("gb dark text", gb_dark.text, 0xf3efe8),
        ("gb dark accent", gb_dark.accent, 0xdfba7b),
        ("gb dark ok", gb_dark.ok, 0x74c796),
        ("gb dark warn", gb_dark.warn, 0xe6be6c),
    ] {
        assert_near_hex(name, got, hex);
    }

    let gb_light = themed(ColorTheme::GlacierBrass, Mode::Light).colors;
    for (name, got, hex) in [
        ("gb light rail", gb_light.rail, 0xf2f3f5),
        ("gb light background", gb_light.background, 0xffffff),
        ("gb light selection", gb_light.selection, 0xdfe2e9),
        ("gb light line", gb_light.line, 0xccd1dc),
        ("gb light faint", gb_light.faint, 0x636b7e),
        ("gb light text", gb_light.text, 0x141720),
        ("gb light muted", gb_light.muted, 0x535a6b),
        ("gb light accent", gb_light.accent, 0x7d5a20),
        ("gb light ok", gb_light.ok, 0x216c44),
        ("gb light warn", gb_light.warn, 0x89550a),
        ("gb light mark", gb_light.mark, 0xb32f2f),
    ] {
        assert_near_hex(name, got, hex);
    }
}

#[test]
fn specimen_and_chrome_ramps_are_opaque_and_match_five_stop_anchors() {
    let cases = [
        (
            ColorTheme::PelagicTide,
            [0xc9d5c7, 0x86b1ac, 0x3e767e, 0x173c4a, 0x0a1a24],
        ),
        (
            ColorTheme::NordicSlate,
            [0x11161c, 0x222d38, 0x475d70, 0x8ba6b8, 0xd3e1ea],
        ),
        (
            ColorTheme::VerdantArchive,
            [0x0c1713, 0x1c342b, 0x3c6352, 0x7e9f8b, 0xd4e0d4],
        ),
        (
            ColorTheme::GlacierBrass,
            [0x141720, 0x2a3142, 0x5b6478, 0xa69d8d, 0xdfd2bc],
        ),
    ];
    for (theme, hex_stops) in cases {
        let stops = theme
            .specimen_ramp()
            .unwrap_or_else(|| panic!("{theme:?} has a specimen ramp"));
        for (idx, (got, hex)) in stops.into_iter().zip(hex_stops).enumerate() {
            assert_near_hex(&format!("{} ramp[{idx}]", theme.toml()), got, hex);
        }
    }

    for legacy in [
        ColorTheme::OpenSea,
        ColorTheme::RedBill,
        ColorTheme::BlackCap,
        ColorTheme::FineMesh,
        ColorTheme::Grain,
        ColorTheme::InkAndAmber,
    ] {
        assert!(legacy.specimen_ramp().is_none(), "{legacy:?} is legacy");
    }

    for theme in ColorTheme::ALL {
        for mode in MODES {
            for (idx, stop) in theme.chrome_ramp(mode).into_iter().enumerate() {
                assert!(
                    is_opaque_srgb(stop),
                    "{theme:?} {mode:?} chrome_ramp[{idx}] is {stop:?}"
                );
            }
        }
    }
}

#[test]
fn all_four_textured_palettes_clear_wcag_aa_with_distinct_accents_and_alerts() {
    let textured = [
        ColorTheme::PelagicTide,
        ColorTheme::NordicSlate,
        ColorTheme::VerdantArchive,
        ColorTheme::GlacierBrass,
    ];
    for mode in MODES {
        let open_sea = themed(ColorTheme::OpenSea, mode).colors;
        let accents: Vec<Hsla> = textured
            .iter()
            .map(|t| themed(*t, mode).colors.accent)
            .collect();
        for (i, accent) in accents.iter().enumerate() {
            assert_ne!(
                *accent, open_sea.accent,
                "{mode:?} {:?} vs OpenSea",
                textured[i]
            );
            assert!(
                !accents[..i].contains(accent),
                "{mode:?} {:?} repeats another textured accent",
                textured[i]
            );
        }
        for theme in textured {
            let c = themed(theme, mode).colors;
            assert_eq!(c.accent_text, c.accent, "{theme:?} {mode:?} accent_text");
            assert_ne!(c.mark, c.accent, "{theme:?} {mode:?} alert vs focus");
            assert_ne!(c.mark, c.warn, "{theme:?} {mode:?} danger vs warn");
            assert_ne!(c.mark, c.ok, "{theme:?} {mode:?} danger vs ok");
            for (label, fg) in [("mark", c.mark), ("muted", c.muted), ("text", c.text)] {
                let ratio = contrast_ratio(fg, c.selection);
                assert!(
                    ratio >= 4.5,
                    "{theme:?} {mode:?}: {label} on selection is {ratio:.2}:1"
                );
            }
        }
    }
}
