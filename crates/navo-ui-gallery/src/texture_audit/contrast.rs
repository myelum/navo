//! Exact continuous interval-arithmetic OKLab ramp bounds, exhaustive tile-raster composite
//! enclosure, lightness modulation, and WCAG 2.2 AA contrast auditing.

use std::collections::BTreeSet;

use navo_ui::chrome_texture::{
    ChromeSurface, ScaleBucket, TileKey, rasterize_tile, tile_endpoints,
};
use navo_ui::tokens::{ChromeTexture, ColorTheme, EffectiveTexture, Mode, Theme, ThemeLook};

use super::oklab::{
    Oklab, Srgb, SrgbBox, blend, blend_box, contrast, contrast_hsla, oklab_lerp, oklab_ramp_bounds,
    to_oklab, to_srgb, worst_contrast_in_box,
};
use super::{CheckKind, ComboAudit, ContrastCheck, SurfaceModulation};

pub(super) const RAMP_STEPS: usize = 64;
const LIFT_STEPS: usize = 16;

struct RampEnvelope {
    stops: Vec<Srgb>,
    bounds: SrgbBox,
}

/// Exact continuous sRGB enclosure of a surface's base fill plus sampled base points for
/// lightness-modulation measurement.
pub(super) struct SurfaceBases {
    pub(super) bounds: SrgbBox,
    pub(super) samples: Vec<Srgb>,
}

impl SurfaceBases {
    pub(super) fn solid(color: Srgb) -> Self {
        Self {
            bounds: SrgbBox::point(color),
            samples: vec![color],
        }
    }

    /// Exact continuous base enclosure for the active pane header vertical gradient.
    ///
    /// GPUI blends `t.panes.lift` (alpha `a`) at top linearly down to alpha `0` over
    /// `t.panes.active` at bottom. Because linear interpolation between `top` and `bottom` is
    /// componentwise monotone on `u in [0, 1]`, its exact continuous sRGB image is the closed box
    /// `[min(top, bottom), max(top, bottom)]`.
    pub(super) fn active_header(t: &Theme) -> Self {
        let bottom = to_srgb(t.panes.active);
        let lift_rgb = to_srgb(t.panes.lift);
        let lift_a = t.panes.lift.a;
        let top = blend(lift_rgb, lift_a, bottom);
        let samples = (0..=LIFT_STEPS)
            .map(|step| blend(lift_rgb, lift_a * (step as f32 / LIFT_STEPS as f32), bottom))
            .collect();
        Self {
            bounds: SrgbBox::segment(bottom, top),
            samples,
        }
    }
}

pub(super) struct SurfaceAudit {
    pub(super) bounds: SrgbBox,
    pub(super) modulation: SurfaceModulation,
}

struct SurfaceCtx<'a> {
    stops: &'a [Srgb],
    tile: &'a [(Srgb, f32)],
    ramp_alpha: f32,
    tile_alpha: f32,
}

/// Evaluates flat controls and conservative worst-case OKLab composite surfaces for one cell.
pub fn evaluate_combo(palette: ColorTheme, mode: Mode, strength: ChromeTexture) -> ComboAudit {
    let theme = themed_combo(palette, mode, strength);
    let tile = unique_tile_pixels(&theme);
    let mut checks = Vec::with_capacity(22);
    push_flat_checks(&theme, &mut checks);
    let strip = push_strip_checks(&theme, &tile, &mut checks);
    let (banner, hero) = push_card_checks(&theme, &tile, &mut checks);
    let (min_text_ratio, worst_text_label) = minimum_by_kind(&checks, CheckKind::Text);
    let (min_control_ratio, worst_control_label) = minimum_by_kind(&checks, CheckKind::Control);
    ComboAudit {
        palette,
        mode,
        strength,
        checks,
        min_text_ratio,
        min_control_ratio,
        worst_text_label,
        worst_control_label,
        strip_modulation: strip.composite,
        banner_modulation: banner.composite,
        hero_modulation: hero.composite,
        strip_tile_modulation: strip.tile_only,
        banner_tile_modulation: banner.tile_only,
        hero_tile_modulation: hero.tile_only,
    }
}

pub(super) fn themed_combo(palette: ColorTheme, mode: Mode, strength: ChromeTexture) -> Theme {
    let mut theme = Theme::with_look(
        mode,
        ThemeLook {
            color_theme: palette,
            ..ThemeLook::default()
        },
    );
    theme.chrome_texture = EffectiveTexture {
        strength,
        forced_off_reason: None,
    };
    theme
}

fn minimum_by_kind(checks: &[ContrastCheck], kind: CheckKind) -> (f32, String) {
    let mut best = f32::INFINITY;
    let mut label = String::new();
    for check in checks.iter().filter(|c| c.kind == kind) {
        if check.ratio < best {
            best = check.ratio;
            label = format!("{}::{}", check.surface, check.item);
        }
    }
    (best, label)
}

fn push_group(
    surface: &'static str,
    rows: &[(&'static str, CheckKind, f32)],
    out: &mut Vec<ContrastCheck>,
) {
    for &(item, kind, ratio) in rows {
        out.push(ContrastCheck::new(surface, item, kind, ratio));
    }
}

fn push_flat_checks(t: &Theme, out: &mut Vec<ContrastCheck>) {
    let c = &t.colors;
    let pair_min = c
        .text_pairs()
        .into_iter()
        .map(|pair| pair.ratio)
        .fold(f32::INFINITY, f32::min);
    let card_min = [c.text, c.muted]
        .into_iter()
        .flat_map(|fg| [t.surfaces.card, t.surfaces.sheet].map(|bg| contrast_hsla(fg, bg)))
        .fold(f32::INFINITY, f32::min);
    let ctrl_min = [
        (c.accent, c.background),
        (c.accent, c.surface),
        (c.accent, c.rail),
        (c.accent, t.surfaces.sheet),
        (c.faint, c.background),
        (c.faint, c.surface),
    ]
    .into_iter()
    .map(|(fg, bg)| contrast_hsla(fg, bg))
    .fold(f32::INFINITY, f32::min);
    push_group(
        "flat",
        &[
            ("token_text_pairs_min", CheckKind::Text, pair_min),
            ("card_and_sheet_text", CheckKind::Text, card_min),
            ("controls_and_focus_rings", CheckKind::Control, ctrl_min),
        ],
        out,
    );
}

fn push_strip_checks(
    t: &Theme,
    tile: &[(Srgb, f32)],
    out: &mut Vec<ContrastCheck>,
) -> SurfaceModulation {
    use CheckKind::{Control as Ctrl, Text as Txt};
    let c = &t.colors;
    let (txt, mut_c, acc) = (to_srgb(c.text), to_srgb(c.muted), to_srgb(c.accent));
    let (bg, surf) = (to_srgb(c.background), to_srgb(c.surface));
    let tb_bases = SurfaceBases::solid(bg);
    let hdr_bases = SurfaceBases::active_header(t);
    let tb = sample_surface(t, ChromeSurface::TitleBar, &tb_bases, tile);
    let hdr = sample_surface(t, ChromeSurface::ActivePaneHeader, &hdr_bases, tile);
    let chip = contrast(txt, surf).min(contrast(mut_c, surf));
    let edge = to_srgb(t.panes.edge);
    let (tb_txt, tb_mut) = (
        worst_contrast_in_box(txt, tb.bounds),
        worst_contrast_in_box(mut_c, tb.bounds),
    );
    push_group(
        "title_bar",
        &[
            ("brand_title_composite", Txt, tb_txt),
            ("muted_labels_composite", Txt, tb_mut),
            ("caption_controls_composite", Ctrl, tb_txt.min(tb_mut)),
            (
                "focus_ring_composite",
                Ctrl,
                worst_contrast_in_box(acc, tb.bounds),
            ),
            ("search_placeholder_scrim", Txt, contrast(mut_c, surf)),
        ],
        out,
    );
    push_group(
        "active_pane_header",
        &[
            (
                "folder_title_composite",
                Txt,
                worst_contrast_in_box(txt, hdr.bounds),
            ),
            (
                "crumbs_and_status_composite",
                Txt,
                worst_contrast_in_box(mut_c, hdr.bounds),
            ),
            (
                "focus_edge_composite",
                Ctrl,
                worst_contrast_in_box(edge, hdr.bounds),
            ),
            (
                "active_focus_ring_composite",
                Ctrl,
                worst_contrast_in_box(acc, hdr.bounds),
            ),
            ("git_chip_scrim", Txt, chip),
        ],
        out,
    );
    SurfaceModulation {
        tile_only: tb.modulation.tile_only.max(hdr.modulation.tile_only),
        composite: tb.modulation.composite.max(hdr.modulation.composite),
    }
}

fn push_card_checks(
    t: &Theme,
    tile: &[(Srgb, f32)],
    out: &mut Vec<ContrastCheck>,
) -> (SurfaceModulation, SurfaceModulation) {
    use CheckKind::{Control as Ctrl, Text as Txt};
    let c = &t.colors;
    let (txt, mut_c, acc) = (to_srgb(c.text), to_srgb(c.muted), to_srgb(c.accent));
    let (card, acc_txt) = (to_srgb(t.surfaces.card), to_srgb(c.accent_text));
    let card_bases = SurfaceBases::solid(card);
    let ban = sample_surface(t, ChromeSurface::EmptyFolderBanner, &card_bases, tile);
    let hero = sample_surface(t, ChromeSurface::SettingsHero, &card_bases, tile);
    let card_txt = contrast(txt, card).min(contrast(mut_c, card));
    push_group(
        "empty_folder_banner",
        &[
            ("badge_icon_on_scrim", Ctrl, contrast(acc_txt, card)),
            ("title_and_hint_on_card", Txt, card_txt),
            (
                "text_vs_composite_scrim_guard",
                Txt,
                worst_contrast_in_box(txt, ban.bounds),
            ),
            (
                "focus_ring_composite",
                Ctrl,
                worst_contrast_in_box(acc, ban.bounds),
            ),
        ],
        out,
    );
    push_group(
        "settings_hero",
        &[
            ("palette_and_summary_on_scrim", Txt, card_txt),
            ("accent_swatch_on_scrim", Ctrl, contrast(acc, card)),
            (
                "text_vs_composite_scrim_guard",
                Txt,
                worst_contrast_in_box(txt, hero.bounds),
            ),
            (
                "focus_ring_composite",
                Ctrl,
                worst_contrast_in_box(acc, hero.bounds),
            ),
        ],
        out,
    );
    (ban.modulation, hero.modulation)
}

/// Computes the exact continuous composite sRGB bounding box `[comp_min, comp_max]` and dense
/// OKLab lightness modulation over `bases` for every unique tile pixel across all 5 DPI scales.
pub(super) fn sample_surface(
    theme: &Theme,
    surface: ChromeSurface,
    bases: &SurfaceBases,
    tile: &[(Srgb, f32)],
) -> SurfaceAudit {
    let strength = theme.chrome_texture.strength;
    if strength.is_off() {
        return SurfaceAudit {
            bounds: bases.bounds,
            modulation: SurfaceModulation::default(),
        };
    }
    let ramp = evaluate_oklab_ramp(theme.color_theme.chrome_ramp(theme.mode).map(to_srgb));
    let ramp_alpha = surface.ramp_opacity(strength);
    let tile_alpha = surface.tile_opacity(strength);
    let ramped_box = blend_box(ramp.bounds, ramp_alpha, bases.bounds);
    let mut bounds = SrgbBox::EMPTY;
    for &(rgb, raw_alpha) in tile {
        let alpha = raw_alpha * tile_alpha;
        bounds.include_box(blend_box(SrgbBox::point(rgb), alpha, ramped_box));
    }
    let ctx = SurfaceCtx {
        stops: &ramp.stops,
        tile,
        ramp_alpha,
        tile_alpha,
    };
    SurfaceAudit {
        bounds,
        modulation: measure_modulation(&bases.samples, &ctx),
    }
}

fn measure_modulation(bases: &[Srgb], ctx: &SurfaceCtx<'_>) -> SurfaceModulation {
    let (mut max_tile, mut max_comp) = (0.0_f32, 0.0_f32);
    for &base in bases {
        let m = modulation_for_base(base, ctx);
        max_tile = max_tile.max(m.tile_only);
        max_comp = max_comp.max(m.composite);
    }
    SurfaceModulation {
        tile_only: max_tile,
        composite: max_comp,
    }
}

fn modulation_for_base(base: Srgb, ctx: &SurfaceCtx<'_>) -> SurfaceModulation {
    let base_l = to_oklab(base).0[0];
    let mut tile_span = LSpan::new(base_l);
    for &(rgb, raw_alpha) in ctx.tile {
        tile_span.record(to_oklab(blend(rgb, raw_alpha * ctx.tile_alpha, base)).0[0]);
    }
    let mut comp_span = LSpan::new(base_l);
    for &stop in ctx.stops {
        let ramped = blend(stop, ctx.ramp_alpha, base);
        for &(rgb, raw_alpha) in ctx.tile {
            comp_span.record(to_oklab(blend(rgb, raw_alpha * ctx.tile_alpha, ramped)).0[0]);
        }
    }
    SurfaceModulation {
        tile_only: tile_span.finish(),
        composite: comp_span.finish(),
    }
}

struct LSpan {
    base_l: f32,
    min_l: f32,
    max_l: f32,
    max_dev: f32,
}

impl LSpan {
    fn new(base_l: f32) -> Self {
        Self {
            base_l,
            min_l: base_l,
            max_l: base_l,
            max_dev: 0.0,
        }
    }

    fn record(&mut self, l: f32) {
        self.min_l = self.min_l.min(l);
        self.max_l = self.max_l.max(l);
        self.max_dev = self.max_dev.max((l - self.base_l).abs());
    }

    fn finish(self) -> f32 {
        (self.max_l - self.min_l).max(self.max_dev)
    }
}

/// Computes the exact continuous interval-arithmetic sRGB enclosure over all 4 wide OKLab
/// segments plus the narrow `ramp[0]..ramp[4]` fallback, alongside discrete stops for
/// lightness-modulation measurement.
fn evaluate_oklab_ramp(ramp: [Srgb; 5]) -> RampEnvelope {
    let ok = ramp.map(to_oklab);
    let bounds = oklab_ramp_bounds(ok, RAMP_STEPS);
    let segments = [
        (ok[0], ok[1], 0..=RAMP_STEPS),
        (ok[1], ok[2], 1..=RAMP_STEPS),
        (ok[2], ok[3], 1..=RAMP_STEPS),
        (ok[3], ok[4], 1..=RAMP_STEPS),
        (ok[0], ok[4], 1..=(RAMP_STEPS - 1)),
    ];
    let mut stops = Vec::with_capacity(5 * RAMP_STEPS);
    for (a, b, keep) in segments {
        sample_segment_stops(a, b, keep, &mut stops);
    }
    RampEnvelope { stops, bounds }
}

fn sample_segment_stops(
    a: Oklab,
    b: Oklab,
    keep: std::ops::RangeInclusive<usize>,
    stops: &mut Vec<Srgb>,
) {
    for step in keep {
        stops.push(oklab_lerp(a, b, step as f32 / RAMP_STEPS as f32));
    }
}

/// Exhaustively scans all 81,920 pixels across all 5 DPI buckets of the 128x128 tile and
/// deduplicates every unique `(r, g, b, a)` pixel, always including transparent `(0, 0, 0, 0)`.
pub(super) fn unique_tile_pixels(theme: &Theme) -> Vec<(Srgb, f32)> {
    let (hi, lo) = tile_endpoints(theme);
    let mut unique = BTreeSet::new();
    unique.insert([0u8, 0, 0, 0]);
    for scale in ScaleBucket::ALL {
        let key = TileKey {
            theme: theme.color_theme,
            mode: theme.mode,
            scale,
        };
        for &[b, g, r, a] in rasterize_tile(key, hi, lo).as_raw().as_chunks::<4>().0 {
            unique.insert([r, g, b, a]);
        }
    }
    unique
        .into_iter()
        .map(|[r, g, b, a]| {
            (
                Srgb([
                    f32::from(r) / 255.0,
                    f32::from(g) / 255.0,
                    f32::from(b) / 255.0,
                ]),
                f32::from(a) / 255.0,
            )
        })
        .collect()
}
