//! Colour-theme catalog, OKLCH token projection, and 5-stop chromatic ramps.

mod dark;
mod light;

use gpui_kit::Hsla;

use super::design_b::ok;
use super::{Colors, Mode};

/// Built-in colour palettes shared across light and dark modes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ColorTheme {
    #[default]
    OpenSea,
    RedBill,
    BlackCap,
    FineMesh,
    Grain,
    InkAndAmber,
    PelagicTide,
    NordicSlate,
    VerdantArchive,
    GlacierBrass,
}

/// Pelagic Tide 5-stop specimen ramp (`#C9D5C7` to `#0A1A24`).
const PELAGIC_TIDE_RAMP: [Lch; 5] = [
    lch(85.99, 0.0230, 141.2),
    lch(72.79, 0.0467, 187.3),
    lch(53.08, 0.0602, 207.5),
    lch(33.60, 0.0485, 225.9),
    lch(20.91, 0.0295, 237.9),
];

/// Nordic Slate 5-stop specimen ramp (`#11161C` to `#D3E1EA`).
const NORDIC_SLATE_RAMP: [Lch; 5] = [
    lch(19.78, 0.0144, 253.2),
    lch(29.19, 0.0252, 248.7),
    lch(46.80, 0.0409, 244.9),
    lch(71.07, 0.0399, 237.3),
    lch(90.19, 0.0195, 235.7),
];

/// Verdant Archive 5-stop specimen ramp (`#0C1713` to `#D4E0D4`).
const VERDANT_ARCHIVE_RAMP: [Lch; 5] = [
    lch(19.24, 0.0180, 169.7),
    lch(30.21, 0.0345, 168.1),
    lch(46.51, 0.0527, 164.9),
    lch(67.18, 0.0469, 158.3),
    lch(89.42, 0.0207, 145.4),
];

/// Glacier Brass 5-stop specimen ramp (`#141720` to `#DFD2BC`).
const GLACIER_BRASS_RAMP: [Lch; 5] = [
    lch(20.58, 0.0186, 270.4),
    lch(31.41, 0.0321, 267.2),
    lch(50.30, 0.0338, 266.1),
    lch(69.92, 0.0251, 82.1),
    lch(86.84, 0.0329, 81.0),
];

impl ColorTheme {
    /// All built-in palettes in Settings display order.
    pub const ALL: [Self; 10] = [
        Self::OpenSea,
        Self::RedBill,
        Self::BlackCap,
        Self::FineMesh,
        Self::Grain,
        Self::InkAndAmber,
        Self::PelagicTide,
        Self::NordicSlate,
        Self::VerdantArchive,
        Self::GlacierBrass,
    ];

    /// Stable serialized identifier stored in `navo.toml`.
    pub fn toml(self) -> &'static str {
        match self {
            Self::OpenSea => "open-sea",
            Self::RedBill => "red-bill",
            Self::BlackCap => "black-cap",
            Self::FineMesh => "fine-mesh",
            Self::Grain => "grain",
            Self::InkAndAmber => "ink-and-amber",
            Self::PelagicTide => "pelagic-tide",
            Self::NordicSlate => "nordic-slate",
            Self::VerdantArchive => "verdant-archive",
            Self::GlacierBrass => "glacier-brass",
        }
    }

    /// Fixed 5-stop specimen ramp for textured palettes, or `None` for legacy palettes.
    pub fn specimen_ramp(self) -> Option<[Hsla; 5]> {
        let stops = match self {
            Self::PelagicTide => PELAGIC_TIDE_RAMP,
            Self::NordicSlate => NORDIC_SLATE_RAMP,
            Self::VerdantArchive => VERDANT_ARCHIVE_RAMP,
            Self::GlacierBrass => GLACIER_BRASS_RAMP,
            Self::OpenSea
            | Self::RedBill
            | Self::BlackCap
            | Self::FineMesh
            | Self::Grain
            | Self::InkAndAmber => return None,
        };
        Some(stops.map(Lch::color))
    }

    /// 5-stop chromatic ramp painted behind allowlisted chrome surfaces.
    /// Textured palettes use their fixed specimen stops; legacy palettes derive a tonal ramp.
    pub fn chrome_ramp(self, mode: Mode) -> [Hsla; 5] {
        if let Some(ramp) = self.specimen_ramp() {
            return ramp;
        }
        let t = tokens(self, mode);
        [
            t.bg.color(),
            t.bg.mix(t.surface, 0.5).color(),
            t.surface.color(),
            t.raised.color(),
            t.selected.color(),
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Lch {
    pub l: f32,
    pub c: f32,
    pub h: f32,
}

pub(super) const fn lch(l: f32, c: f32, h: f32) -> Lch {
    Lch { l, c, h }
}

impl Lch {
    pub fn color(self) -> Hsla {
        ok(self.l, self.c, self.h)
    }

    pub fn mix(self, toward: Self, amount: f32) -> Self {
        let step = |from: f32, to: f32| from + (to - from) * amount;
        lch(step(self.l, toward.l), step(self.c, toward.c), toward.h)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Tokens {
    pub bg: Lch,
    pub surface: Lch,
    pub raised: Lch,
    pub border: Lch,
    pub selected: Lch,
    pub text: Lch,
    pub muted: Lch,
    pub border_strong: Lch,
    pub accent: Lch,
    pub accent_text: Lch,
    pub danger: Lch,
    pub success: Lch,
    pub warning: Lch,
    pub info: Lch,
}

const KIND_HUES: [f32; 13] = [
    262., 355., 50., 152., 25., 235., 165., 75., 300., 195., 120., 308., 196.,
];

pub(super) fn tokens(theme: ColorTheme, mode: Mode) -> Tokens {
    match mode {
        Mode::Light => light::tokens(theme),
        Mode::Dark => dark::tokens(theme),
    }
}

pub(super) fn colors(t: &Tokens) -> Colors {
    let kind = |at: usize| lch(t.info.l, t.info.c, KIND_HUES[at]).color();
    Colors {
        background: t.surface.color(),
        surface: t.raised.color(),
        rail: t.bg.color(),
        zebra: t.surface.mix(t.bg, 0.5).color(),
        line: t.border.color(),
        text: t.text.color(),
        muted: t.muted.color(),
        faint: t.border_strong.color(),
        hover: t.surface.mix(t.selected, 0.5).color(),
        selection: t.selected.color(),
        on_selection: t.text.color(),
        on_button: t.text.color(),
        accent: t.accent.color(),
        accent_text: t.accent_text.color(),
        mark: t.danger.color(),
        folder: t.warning.color(),
        kind_code: kind(0),
        kind_image: kind(1),
        kind_archive: kind(2),
        kind_app: kind(3),
        kind_pdf: kind(4),
        kind_doc: kind(5),
        kind_sheet: kind(6),
        kind_slides: kind(7),
        kind_audio: kind(8),
        kind_video: kind(9),
        kind_auto: kind(10),
        kind_data: kind(11),
        kind_text: kind(12),
        ok: t.success.color(),
        warn: t.warning.color(),
        terminal_background: t.bg.color(),
        terminal_text: t.text.color(),
        terminal_muted: t.muted.color(),
    }
}
