//! Exact continuous interval-enclosure, tightness, and contrast-monotonicity verifier for
//! `texture_audit`.

use navo_ui::chrome_texture::ChromeSurface;
use navo_ui::tokens::{ChromeTexture, ColorTheme, Mode, Theme};

use super::contrast::{
    RAMP_STEPS, SurfaceBases, evaluate_combo, sample_surface, themed_combo, unique_tile_pixels,
};
use super::oklab::{
    Oklab, Srgb, SrgbBox, blend, contrast_luminance, luminance, oklab_lerp, oklab_ramp_bounds,
    to_oklab, to_srgb, worst_contrast_in_box,
};

/// Golden-ratio conjugate `phi - 1` for low-discrepancy interior `t in (0, 1)` sampling.
const GOLDEN_CONJ: f64 = 0.618_033_988_749_894_9;
const GOLDEN_RAMP_SAMPLES: usize = 256;
const GOLDEN_BASE_SAMPLES: usize = 32;

pub(crate) fn verify_conservative_bounds_for_combo(
    palette: ColorTheme,
    mode: Mode,
    strength: ChromeTexture,
) {
    // Coprime to RAMP_STEPS (64) and LIFT_STEPS (16), plus exact sub-interval midpoints and
    // golden-ratio interior samples across `t in (0, 1)`.
    const FINE_RAMP_STEPS: usize = 193;
    const FINE_BASE_STEPS: usize = 17;

    let theme = themed_combo(palette, mode, strength);
    let tile = unique_tile_pixels(&theme);
    let ok = theme
        .color_theme
        .chrome_ramp(mode)
        .map(to_srgb)
        .map(to_oklab);
    let fine_stops = dense_interior_oklab_samples(ok, FINE_RAMP_STEPS);
    let fg_colors = [
        to_srgb(theme.colors.text),
        to_srgb(theme.colors.muted),
        to_srgb(theme.colors.accent),
        to_srgb(theme.panes.edge),
    ];
    let surfaces = [
        (
            ChromeSurface::TitleBar,
            SurfaceBases::solid(to_srgb(theme.colors.background)),
        ),
        (
            ChromeSurface::ActivePaneHeader,
            SurfaceBases::active_header(&theme),
        ),
        (
            ChromeSurface::EmptyFolderBanner,
            SurfaceBases::solid(to_srgb(theme.surfaces.card)),
        ),
        (
            ChromeSurface::SettingsHero,
            SurfaceBases::solid(to_srgb(theme.surfaces.card)),
        ),
    ];

    for (surface, audit_bases) in surfaces {
        let audit = sample_surface(&theme, surface, &audit_bases, &tile);
        let fine_bases = fine_surface_bases(&theme, surface, FINE_BASE_STEPS);
        assert_samples_enclosed(
            audit.bounds,
            (&fine_bases, &fine_stops, &tile),
            (
                surface.ramp_opacity(strength),
                surface.tile_opacity(strength),
            ),
            &fg_colors,
        );
    }
}

fn interior_parameters(grid_steps: usize) -> Vec<f32> {
    let mut ts = Vec::with_capacity(grid_steps + 1 + RAMP_STEPS + GOLDEN_RAMP_SAMPLES);
    for i in 0..=grid_steps {
        ts.push(i as f32 / grid_steps as f32);
    }
    for k in 0..RAMP_STEPS {
        ts.push((k as f64 + 0.5) as f32 / RAMP_STEPS as f32);
    }
    for i in 1..=GOLDEN_RAMP_SAMPLES {
        ts.push(((i as f64 * GOLDEN_CONJ).fract()) as f32);
    }
    ts
}

fn dense_interior_oklab_samples(ok: [Oklab; 5], grid_steps: usize) -> Vec<Srgb> {
    let segs = [
        (ok[0], ok[1]),
        (ok[1], ok[2]),
        (ok[2], ok[3]),
        (ok[3], ok[4]),
        (ok[0], ok[4]),
    ];
    let ts = interior_parameters(grid_steps);
    let mut out = Vec::with_capacity(segs.len() * ts.len());
    for (a, b) in segs {
        for &t in &ts {
            out.push(oklab_lerp(a, b, t));
        }
    }
    out
}

fn fine_surface_bases(theme: &Theme, surface: ChromeSurface, steps: usize) -> Vec<Srgb> {
    match surface {
        ChromeSurface::TitleBar => vec![to_srgb(theme.colors.background)],
        ChromeSurface::ActivePaneHeader => {
            let act = to_srgb(theme.panes.active);
            let lift_rgb = to_srgb(theme.panes.lift);
            let lift_a = theme.panes.lift.a;
            let mut out = Vec::with_capacity(steps + 1 + GOLDEN_BASE_SAMPLES);
            for i in 0..=steps {
                out.push(blend(lift_rgb, lift_a * (i as f32 / steps as f32), act));
            }
            for i in 1..=GOLDEN_BASE_SAMPLES {
                let u = ((i as f64 * GOLDEN_CONJ).fract()) as f32;
                out.push(blend(lift_rgb, lift_a * u, act));
            }
            out
        }
        ChromeSurface::EmptyFolderBanner | ChromeSurface::SettingsHero => {
            vec![to_srgb(theme.surfaces.card)]
        }
    }
}

fn assert_samples_enclosed(
    bounds: SrgbBox,
    samples: (&[Srgb], &[Srgb], &[(Srgb, f32)]),
    alphas: (f32, f32),
    fg_colors: &[Srgb],
) {
    let (bases, stops, tile) = samples;
    let (ramp_a, tile_a) = alphas;
    let fg_y: Vec<(f32, f32)> = fg_colors
        .iter()
        .map(|&fg| (luminance(fg), worst_contrast_in_box(fg, bounds)))
        .collect();
    for &base in bases {
        for &stop in stops {
            let ramped = blend(stop, ramp_a, base);
            assert_tile_samples_enclosed(bounds, ramped, (tile, tile_a), &fg_y);
        }
    }
}

fn assert_tile_samples_enclosed(
    bounds: SrgbBox,
    ramped: Srgb,
    tile_spec: (&[(Srgb, f32)], f32),
    fg_y: &[(f32, f32)],
) {
    let (tile, tile_a) = tile_spec;
    for &(rgb, raw_a) in tile {
        let comp = blend(rgb, raw_a * tile_a, ramped);
        assert!(
            bounds.contains(comp, 0.0),
            "sample {comp:?} escaped exact interval box {bounds:?}"
        );
        let y_comp = luminance(comp);
        for &(y_fg, min_ratio) in fg_y {
            let ratio = contrast_luminance(y_fg, y_comp);
            assert!(
                ratio + 1e-4 >= min_ratio,
                "sample contrast {ratio:.4} < interval bound {min_ratio:.4}"
            );
        }
    }
}

#[test]
fn oklab_interval_bounds_enclose_dense_interior_samples_and_stay_tight() {
    // Raw OKLab->sRGB interval dependency over 64 sub-intervals stays well under 0.12
    // (<= 0.012 after max ramp_alpha 0.098), keeping all 60/60 combinations above WCAG AA.
    const MAX_RAMP_OVERESTIMATION: f32 = 0.12;
    for palette in ColorTheme::ALL {
        for mode in [Mode::Light, Mode::Dark] {
            let ok = palette.chrome_ramp(mode).map(to_srgb).map(to_oklab);
            let interval_box = oklab_ramp_bounds(ok, RAMP_STEPS);
            let samples = dense_interior_oklab_samples(ok, 193);
            let mut empirical = SrgbBox::EMPTY;
            for sample in samples {
                assert!(
                    interval_box.contains(sample, 0.0),
                    "{palette:?}/{mode:?}: interior sample {sample:?} escaped {interval_box:?}"
                );
                empirical.include(sample);
            }
            let iv_w = interval_box.widths();
            let emp_w = empirical.widths();
            for ch in 0..3 {
                let excess = iv_w[ch] - emp_w[ch];
                assert!(
                    excess <= MAX_RAMP_OVERESTIMATION,
                    "{palette:?}/{mode:?} ch={ch}: interval width {:.5} exceeds empirical {:.5} by {:.5}",
                    iv_w[ch],
                    emp_w[ch],
                    excess
                );
            }
            for strength in ChromeTexture::ALL {
                let audit = evaluate_combo(palette, mode, strength);
                assert!(
                    audit.passed(),
                    "{palette:?}/{mode:?}/{strength:?} failed AA contrast under interval bounds: text {:.3} ({}), ctrl {:.3} ({})",
                    audit.min_text_ratio,
                    audit.worst_text_label,
                    audit.min_control_ratio,
                    audit.worst_control_label
                );
            }
        }
    }
}
