//! sRGB/OKLab color conversion, alpha compositing, and WCAG 2.2 relative luminance contrast.

use navo_ui::prelude::Hsla;

/// Opaque sRGB triplet in `[0.0, 1.0]^3`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Srgb(pub(super) [f32; 3]);

/// Axis-aligned sRGB bounding box `[min, max]` in `[0.0, 1.0]^3`.
#[derive(Clone, Copy, Debug)]
pub(super) struct SrgbBox {
    pub(super) min: Srgb,
    pub(super) max: Srgb,
}

impl SrgbBox {
    pub(super) const EMPTY: Self = Self {
        min: Srgb([1.0; 3]),
        max: Srgb([0.0; 3]),
    };

    pub(super) fn point(c: Srgb) -> Self {
        Self { min: c, max: c }
    }

    /// Exact closed box for the affine sRGB segment `(1 - u) * a + u * b`, `u in [0, 1]`,
    /// widened outward by `1e-6` so `f32` blend rounding can only enlarge the enclosure.
    pub(super) fn segment(a: Srgb, b: Srgb) -> Self {
        const SLACK: f32 = 1e-6;
        Self {
            min: Srgb([
                (a.0[0].min(b.0[0]) - SLACK).clamp(0.0, 1.0),
                (a.0[1].min(b.0[1]) - SLACK).clamp(0.0, 1.0),
                (a.0[2].min(b.0[2]) - SLACK).clamp(0.0, 1.0),
            ]),
            max: Srgb([
                (a.0[0].max(b.0[0]) + SLACK).clamp(0.0, 1.0),
                (a.0[1].max(b.0[1]) + SLACK).clamp(0.0, 1.0),
                (a.0[2].max(b.0[2]) + SLACK).clamp(0.0, 1.0),
            ]),
        }
    }

    pub(super) fn include_box(&mut self, other: Self) {
        for i in 0..3 {
            self.min.0[i] = self.min.0[i].min(other.min.0[i]);
            self.max.0[i] = self.max.0[i].max(other.max.0[i]);
        }
    }

    #[cfg(test)]
    pub(super) fn include(&mut self, c: Srgb) {
        for i in 0..3 {
            self.min.0[i] = self.min.0[i].min(c.0[i]);
            self.max.0[i] = self.max.0[i].max(c.0[i]);
        }
    }

    #[cfg(test)]
    pub(super) fn contains(self, c: Srgb, eps: f32) -> bool {
        (0..3).all(|i| c.0[i] >= self.min.0[i] - eps && c.0[i] <= self.max.0[i] + eps)
    }

    #[cfg(test)]
    pub(super) fn widths(self) -> [f32; 3] {
        [
            self.max.0[0] - self.min.0[0],
            self.max.0[1] - self.min.0[1],
            self.max.0[2] - self.min.0[2],
        ]
    }
}

/// Closed real interval `[lo, hi]` with outward-rounded `f64` operations for sound range enclosure.
#[derive(Clone, Copy, Debug)]
struct Interval {
    lo: f64,
    hi: f64,
}

impl Interval {
    /// Conservative outward slack per `f64` operation (>1e6x IEEE-754 `f64` ULP and `powf` error).
    const OP_SLACK: f64 = 1e-9;

    fn new(lo: f64, hi: f64) -> Self {
        Self { lo, hi }
    }

    fn widen(self, margin: f64) -> Self {
        Self {
            lo: self.lo - margin,
            hi: self.hi + margin,
        }
    }

    /// Exact image of the affine function `(1 - t) * x0 + t * x1` on `t in [t0, t1]`.
    fn affine(x0: f64, x1: f64, t0: f64, t1: f64) -> Self {
        let v0 = x0 * (1.0 - t0) + x1 * t0;
        let v1 = x0 * (1.0 - t1) + x1 * t1;
        Self::new(v0.min(v1), v0.max(v1)).widen(Self::OP_SLACK)
    }

    fn scale(self, c: f64) -> Self {
        let (a, b) = (c * self.lo, c * self.hi);
        Self::new(a.min(b), a.max(b)).widen(Self::OP_SLACK)
    }

    fn add(self, other: Self) -> Self {
        Self::new(self.lo + other.lo, self.hi + other.hi).widen(Self::OP_SLACK)
    }

    /// Exact image of `x -> x^3`, which is strictly monotonically increasing on all of `R`.
    fn cube(self) -> Self {
        Self::new(self.lo.powi(3), self.hi.powi(3)).widen(Self::OP_SLACK)
    }

    /// Exact image of `encode_srgb` on clamped `[0, 1]`, widened on `f64 -> f32` conversion
    /// so IEEE-754 rounding and `f32` shader evaluation remain strictly enclosed.
    fn encode_srgb_f32(self) -> (f32, f32) {
        const F32_SLACK: f32 = 1e-5;
        let lo = encode_srgb_f64(self.lo.clamp(0.0, 1.0));
        let hi = encode_srgb_f64(self.hi.clamp(0.0, 1.0));
        (
            (lo as f32 - F32_SLACK).clamp(0.0, 1.0),
            (hi as f32 + F32_SLACK).clamp(0.0, 1.0),
        )
    }
}

/// OKLab color triplet `(L, a, b)` matching GPUI's `ColorSpace::Oklab` gradient interpolation.
#[derive(Clone, Copy, Debug)]
pub(super) struct Oklab(pub(super) [f32; 3]);

pub(super) fn to_srgb(color: Hsla) -> Srgb {
    let rgb = color.to_rgb();
    Srgb([rgb.r, rgb.g, rgb.b])
}

pub(super) fn to_oklab(c: Srgb) -> Oklab {
    let (r, g, b) = (linear(c.0[0]), linear(c.0[1]), linear(c.0[2]));
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b)
        .max(0.0)
        .cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b)
        .max(0.0)
        .cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b)
        .max(0.0)
        .cbrt();
    Oklab([
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ])
}

pub(super) fn oklab_lerp(a: Oklab, b: Oklab, t: f32) -> Srgb {
    let inv = 1.0 - t;
    let [l_ok, oa, ob] = [
        a.0[0] * inv + b.0[0] * t,
        a.0[1] * inv + b.0[1] * t,
        a.0[2] * inv + b.0[2] * t,
    ];
    let l = (l_ok + 0.396_337_78 * oa + 0.215_803_76 * ob).powi(3);
    let m = (l_ok - 0.105_561_346 * oa - 0.063_854_17 * ob).powi(3);
    let s = (l_ok - 0.089_484_18 * oa - 1.291_485_5 * ob).powi(3);
    Srgb([
        encode_srgb(4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s),
        encode_srgb(-1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s),
        encode_srgb(-0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s),
    ])
}

/// Exact continuous interval enclosure of one OKLab segment `(a, b)` over `t in [0, 1]`,
/// subdivided into `steps` closed sub-intervals `[t_k, t_{k+1}]`.
pub(super) fn oklab_segment_bounds(a: Oklab, b: Oklab, steps: usize) -> SrgbBox {
    let steps = steps.max(1);
    let mut bounds = SrgbBox::EMPTY;
    for k in 0..steps {
        let t0 = k as f64 / steps as f64;
        let t1 = (k + 1) as f64 / steps as f64;
        bounds.include_box(oklab_subinterval_box(a, b, t0, t1));
    }
    bounds
}

/// Exact continuous interval enclosure of all 4 wide OKLab segments plus the narrow
/// `ok[0]..ok[4]` fallback over the uncountable continuum `t in [0, 1]`.
pub(super) fn oklab_ramp_bounds(ok: [Oklab; 5], steps: usize) -> SrgbBox {
    let segments = [
        (ok[0], ok[1]),
        (ok[1], ok[2]),
        (ok[2], ok[3]),
        (ok[3], ok[4]),
        (ok[0], ok[4]),
    ];
    let mut bounds = SrgbBox::EMPTY;
    for (a, b) in segments {
        bounds.include_box(oklab_segment_bounds(a, b, steps));
    }
    bounds
}

fn oklab_subinterval_box(a: Oklab, b: Oklab, t0: f64, t1: f64) -> SrgbBox {
    let l_ok = Interval::affine(f64::from(a.0[0]), f64::from(b.0[0]), t0, t1);
    let oa = Interval::affine(f64::from(a.0[1]), f64::from(b.0[1]), t0, t1);
    let ob = Interval::affine(f64::from(a.0[2]), f64::from(b.0[2]), t0, t1);

    let l = l_ok
        .add(oa.scale(0.396_337_78))
        .add(ob.scale(0.215_803_76))
        .cube();
    let m = l_ok
        .add(oa.scale(-0.105_561_346))
        .add(ob.scale(-0.063_854_17))
        .cube();
    let s = l_ok
        .add(oa.scale(-0.089_484_18))
        .add(ob.scale(-1.291_485_5))
        .cube();

    let (r_lo, r_hi) = l
        .scale(4.076_741_7)
        .add(m.scale(-3.307_711_6))
        .add(s.scale(0.230_969_94))
        .encode_srgb_f32();
    let (g_lo, g_hi) = l
        .scale(-1.268_438)
        .add(m.scale(2.609_757_4))
        .add(s.scale(-0.341_319_38))
        .encode_srgb_f32();
    let (b_lo, b_hi) = l
        .scale(-0.004_196_086_3)
        .add(m.scale(-0.703_418_6))
        .add(s.scale(1.707_614_7))
        .encode_srgb_f32();

    SrgbBox {
        min: Srgb([r_lo, g_lo, b_lo]),
        max: Srgb([r_hi, g_hi, b_hi]),
    }
}

pub(super) fn blend(src: Srgb, alpha: f32, dst: Srgb) -> Srgb {
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    Srgb([
        (src.0[0] * a + dst.0[0] * inv).clamp(0.0, 1.0),
        (src.0[1] * a + dst.0[1] * inv).clamp(0.0, 1.0),
        (src.0[2] * a + dst.0[2] * inv).clamp(0.0, 1.0),
    ])
}

/// Exact outward-rounded image of alpha-blending every `src in src_box` over every `dst in dst_box`.
///
/// Because `src * a + dst * (1 - a)` is channel-monotonic in both `src` and `dst` for `a in [0, 1]`,
/// the exact closed image is `[blend(src.min, a, dst.min), blend(src.max, a, dst.max)]`.
pub(super) fn blend_box(src: SrgbBox, alpha: f32, dst: SrgbBox) -> SrgbBox {
    let a = f64::from(alpha.clamp(0.0, 1.0));
    let inv = 1.0 - a;
    let mut min = [0.0_f32; 3];
    let mut max = [0.0_f32; 3];
    for i in 0..3 {
        let lo = f64::from(src.min.0[i]) * a + f64::from(dst.min.0[i]) * inv;
        let hi = f64::from(src.max.0[i]) * a + f64::from(dst.max.0[i]) * inv;
        min[i] = (lo as f32).next_down().clamp(0.0, 1.0);
        max[i] = (hi as f32).next_up().clamp(0.0, 1.0);
    }
    SrgbBox {
        min: Srgb(min),
        max: Srgb(max),
    }
}

pub(super) fn contrast(fg: Srgb, bg: Srgb) -> f32 {
    contrast_luminance(luminance(fg), luminance(bg))
}

pub(super) fn contrast_luminance(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub(super) fn contrast_hsla(fg: Hsla, bg: Hsla) -> f32 {
    contrast(to_srgb(fg), to_srgb(bg))
}

/// Provably conservative minimum WCAG 2.2 contrast between `fg` and every sRGB color in `bg`.
///
/// Because WCAG relative luminance `Y(r, g, b)` is strictly channel-monotonic on `[0, 1]^3`,
/// the luminance image of `bg` is the exact closed interval `[Y(bg.min), Y(bg.max)]`.
pub(super) fn worst_contrast_in_box(fg: Srgb, bg: SrgbBox) -> f32 {
    let y_fg = luminance(fg);
    let y_min = luminance(bg.min);
    let y_max = luminance(bg.max);
    if y_fg >= y_min && y_fg <= y_max {
        1.0
    } else {
        contrast(fg, bg.min).min(contrast(fg, bg.max))
    }
}

fn linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn encode_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn encode_srgb_f64(c: f64) -> f64 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

pub(super) fn luminance(c: Srgb) -> f32 {
    0.2126 * linear(c.0[0]) + 0.7152 * linear(c.0[1]) + 0.0722 * linear(c.0[2])
}
