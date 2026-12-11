//! Deterministic seamless 128x128 BGRA tile rasterizer for allowlisted chrome surfaces.

use std::f32::consts::TAU;

use gpui_kit::{Hsla, Rgba};
use image::RgbaImage;

use crate::tokens::{ColorTheme, Mode};

/// Fixed width and height of the reusable seamless chrome texture tile in pixels.
pub const TILE_EDGE: u32 = 128;

/// Pixel payload size of one 128x128 RGBA/BGRA tile in bytes (64 KiB).
pub const TILE_BYTES: usize = (TILE_EDGE as usize) * (TILE_EDGE as usize) * 4;

/// Maximum pixel alpha baked into the normalized relief tile (12% peak-to-peak ΔL at opacity 1.0).
pub const TILE_MAX_ALPHA: f32 = 0.12;

const EDGE_F32: f32 = TILE_EDGE as f32;
const WRAP_MASK: u32 = TILE_EDGE - 1;

/// Quantized display DPI bucket so fractional scales map to crisp periodic tile frequencies
/// without unbounded cache keys.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ScaleBucket {
    /// 100% display scale (<= 1.125x).
    S100,
    /// 125% display scale (1.125x..1.375x).
    S125,
    /// 150% display scale (1.375x..1.625x).
    S150,
    /// 175% display scale (1.625x..1.875x).
    S175,
    /// 200%+ display scale (>= 1.875x).
    S200,
}

impl ScaleBucket {
    /// All discrete scale buckets in ascending order.
    pub const ALL: [Self; 5] = [Self::S100, Self::S125, Self::S150, Self::S175, Self::S200];

    /// Maps a window's floating-point DPI scale factor into a deterministic bucket.
    pub fn from_scale(scale: f32) -> Self {
        if scale < 1.125 {
            Self::S100
        } else if scale < 1.375 {
            Self::S125
        } else if scale < 1.625 {
            Self::S150
        } else if scale < 1.875 {
            Self::S175
        } else {
            Self::S200
        }
    }

    /// Representative DPI scale factor for this bucket.
    pub const fn factor(self) -> f32 {
        match self {
            Self::S100 => 1.0,
            Self::S125 => 1.25,
            Self::S150 => 1.5,
            Self::S175 => 1.75,
            Self::S200 => 2.0,
        }
    }
}

/// Cache key uniquely identifying the single pre-baked 128x128 tile.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TileKey {
    pub theme: ColorTheme,
    pub mode: Mode,
    pub scale: ScaleBucket,
}

/// Rasterizes a deterministic, seamless 128x128 straight-BGRA relief tile from theme tokens.
pub fn rasterize_tile(key: TileKey, highlight: Hsla, shadow: Hsla) -> RgbaImage {
    let hi = bgra_triplet(Rgba::from(highlight));
    let lo = bgra_triplet(Rgba::from(shadow));
    let mut raw = vec![0u8; TILE_BYTES];
    for y in 0..TILE_EDGE {
        let v = y as f32 / EDGE_F32;
        for x in 0..TILE_EDGE {
            let u = x as f32 / EDGE_F32;
            let relief = sample_relief(key.theme, key.scale, x, y, u, v);
            let [b, g, r] = if relief >= 0.0 { hi } else { lo };
            let alpha = (relief.abs() * TILE_MAX_ALPHA * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            let offset = ((y * TILE_EDGE + x) * 4) as usize;
            raw[offset] = b;
            raw[offset + 1] = g;
            raw[offset + 2] = r;
            raw[offset + 3] = alpha;
        }
    }
    RgbaImage::from_raw(TILE_EDGE, TILE_EDGE, raw)
        .unwrap_or_else(|| RgbaImage::new(TILE_EDGE, TILE_EDGE))
}

fn bgra_triplet(color: Rgba) -> [u8; 3] {
    let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
    [byte(color.b), byte(color.g), byte(color.r)]
}

fn sample_relief(theme: ColorTheme, scale: ScaleBucket, x: u32, y: u32, u: f32, v: f32) -> f32 {
    match theme {
        ColorTheme::PelagicTide => pelagic_waves(scale, u, v),
        ColorTheme::NordicSlate => nordic_flutes(scale, u, v),
        ColorTheme::VerdantArchive => verdant_engraving(scale, u, v),
        ColorTheme::GlacierBrass => glacier_contours(scale, x, y, u, v),
        ColorTheme::OpenSea
        | ColorTheme::RedBill
        | ColorTheme::BlackCap
        | ColorTheme::FineMesh
        | ColorTheme::Grain
        | ColorTheme::InkAndAmber => legacy_tonal_grain(x, y, u, v),
    }
}

/// #11 Low tide horizontal wave lines (~11 px strip pitch, integer periodic harmonics).
fn pelagic_waves(scale: ScaleBucket, u: f32, v: f32) -> f32 {
    let ky = match scale {
        ScaleBucket::S100 => 11.0,
        ScaleBucket::S125 => 9.0,
        ScaleBucket::S150 => 8.0,
        ScaleBucket::S175 | ScaleBucket::S200 => 6.0,
    };
    let drift = 0.09 * (TAU * u).sin() + 0.04 * (TAU * (2.0 * u + v)).cos();
    let wave = (TAU * (ky * v + drift)).sin();
    let harmonic = (TAU * (2.0 * ky * v + 2.0 * drift + 0.15)).sin();
    (wave * 0.78 + harmonic * 0.22).clamp(-1.0, 1.0)
}

/// Vertical cylindrical fluted glass ribs (~12 px pitch, soft cylindrical refraction).
fn nordic_flutes(scale: ScaleBucket, u: f32, v: f32) -> f32 {
    let kx = match scale {
        ScaleBucket::S100 => 11.0,
        ScaleBucket::S125 => 9.0,
        ScaleBucket::S150 => 7.0,
        ScaleBucket::S175 => 6.0,
        ScaleBucket::S200 => 5.0,
    };
    let primary = (TAU * kx * u).cos();
    let bevel = (TAU * 2.0 * kx * u).sin();
    let sheen = 0.90 + 0.10 * (TAU * v).cos();
    ((primary * 0.72 + bevel * 0.28) * sheen).clamp(-1.0, 1.0)
}

/// 30-degree copperplate engraving lines (~9 px pitch) with shadow-only cross-hatching.
fn verdant_engraving(scale: ScaleBucket, u: f32, v: f32) -> f32 {
    let (a, b) = match scale {
        ScaleBucket::S100 => (7.0, 12.0),
        ScaleBucket::S125 => (6.0, 10.0),
        ScaleBucket::S150 => (5.0, 8.0),
        ScaleBucket::S175 | ScaleBucket::S200 => (4.0, 7.0),
    };
    let line = (TAU * (a * u + b * v)).sin();
    let primary = line * (0.68 + 0.32 * line.abs());
    let shadow = (0.5 - 0.5 * (TAU * (u + v)).cos()).powi(2);
    let cross = (TAU * (a * u - b * v)).sin() * shadow * 0.45;
    (primary * 0.78 + cross).clamp(-1.0, 1.0)
}

/// Deterministic topographic iso-contour bands paired with periodic fine mineral grain.
fn glacier_contours(scale: ScaleBucket, x: u32, y: u32, u: f32, v: f32) -> f32 {
    let elevation = 0.44 * (TAU * (u + v)).sin()
        + 0.30 * (TAU * (2.0 * u - v + 0.17)).cos()
        + 0.18 * (TAU * (u - 2.0 * v + 0.41)).sin()
        + 0.12 * (TAU * (3.0 * u + 2.0 * v + 0.73)).cos();
    let freq = match scale {
        ScaleBucket::S100 => 3.5,
        ScaleBucket::S125 => 2.8,
        ScaleBucket::S150 => 2.35,
        ScaleBucket::S175 => 2.0,
        ScaleBucket::S200 => 1.75,
    };
    let raw = (TAU * freq * elevation).sin();
    let contour = raw.signum() * raw.abs().powf(0.75);
    let grain = smooth_grain(x, y, 0x9e37_79b9);
    (contour * 0.72 + grain * 0.28).clamp(-1.0, 1.0)
}

/// Restrained periodic tonal grain for the six legacy palettes.
fn legacy_tonal_grain(x: u32, y: u32, u: f32, v: f32) -> f32 {
    let wave = (TAU * (u + v)).sin() * 0.30;
    let grain = smooth_grain(x, y, 0x517c_c1b7) * 0.70;
    ((wave + grain) * 0.55).clamp(-1.0, 1.0)
}

/// Periodic 2x2 smoothed hash noise on `[0, 128)^2` in `[-1.0, +1.0]`.
fn smooth_grain(x: u32, y: u32, seed: u32) -> f32 {
    let x1 = (x + 1) & WRAP_MASK;
    let y1 = (y + 1) & WRAP_MASK;
    let sum = hash_signed(x, y, seed)
        + hash_signed(x1, y, seed)
        + hash_signed(x, y1, seed)
        + hash_signed(x1, y1, seed);
    sum * 0.25
}

fn hash_signed(x: u32, y: u32, seed: u32) -> f32 {
    let mut n = x
        .wrapping_mul(0x27d4_eb2d)
        .wrapping_add(y.wrapping_mul(0x1656_67b1))
        ^ seed;
    n ^= n >> 15;
    n = n.wrapping_mul(0x85eb_ca6b);
    n ^= n >> 13;
    n = n.wrapping_mul(0xc2b2_ae35);
    n ^= n >> 16;
    let unit = (n as f32) / (u32::MAX as f32);
    unit * 2.0 - 1.0
}
