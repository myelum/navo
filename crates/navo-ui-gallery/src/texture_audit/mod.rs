//! Full 10x2x3 textured-theme contrast evaluator, JSON report writer, and theme-combo helper.

#[cfg(test)]
mod bounds_tests;
mod contrast;
mod oklab;

use std::fmt::Write as _;

use navo_ui::chrome_texture::evict;
use navo_ui::prelude::*;
use navo_ui::tokens::{self, ChromeTexture, ColorTheme, EffectiveTexture, Mode, ThemeLook};

#[cfg(test)]
pub(crate) use bounds_tests::verify_conservative_bounds_for_combo;
pub use contrast::evaluate_combo;

/// WCAG 2.2 AA minimum contrast ratio for normal text and labels.
pub const MIN_TEXT_AA: f32 = 4.5;
/// WCAG 2.2 AA minimum contrast ratio for interactive controls, icons, and focus rings.
pub const MIN_CONTROL_AA: f32 = 3.0;
/// Maximum allowed composite lightness modulation on title bar and active pane header strips.
pub const MAX_STRIP_MODULATION: f32 = 0.045;
/// Maximum allowed composite lightness modulation on the empty-folder banner.
pub const MAX_BANNER_MODULATION: f32 = 0.12;
/// Maximum allowed composite lightness modulation on the Settings Appearance hero.
pub const MAX_HERO_MODULATION: f32 = 0.13;

/// Whether a contrast check targets text (`>= 4.5:1`) or UI controls/focus rings (`>= 3.0:1`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CheckKind {
    Text,
    Control,
}

impl CheckKind {
    const fn label(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Control => "control",
        }
    }

    const fn min_required(self) -> f32 {
        match self {
            Self::Text => MIN_TEXT_AA,
            Self::Control => MIN_CONTROL_AA,
        }
    }
}

/// One named contrast check (label/control foreground against flat or composite background).
#[derive(Clone, Debug)]
pub struct ContrastCheck {
    pub surface: &'static str,
    pub item: &'static str,
    pub kind: CheckKind,
    pub ratio: f32,
    pub min_required: f32,
}

impl ContrastCheck {
    pub(super) fn new(
        surface: &'static str,
        item: &'static str,
        kind: CheckKind,
        ratio: f32,
    ) -> Self {
        Self {
            surface,
            item,
            kind,
            ratio,
            min_required: kind.min_required(),
        }
    }

    /// True when the measured contrast ratio meets or exceeds its WCAG threshold.
    pub fn passed(&self) -> bool {
        self.ratio >= self.min_required
    }
}

/// Measured tile-only and full ramp+tile composite OKLab lightness modulation for one surface.
#[derive(Clone, Copy, Debug, Default)]
pub struct SurfaceModulation {
    pub tile_only: f32,
    pub composite: f32,
}

/// Evaluation result for one `(palette, mode, strength)` cell in the 10x2x3 matrix.
#[derive(Clone, Debug)]
pub struct ComboAudit {
    pub palette: ColorTheme,
    pub mode: Mode,
    pub strength: ChromeTexture,
    pub checks: Vec<ContrastCheck>,
    pub min_text_ratio: f32,
    pub min_control_ratio: f32,
    pub worst_text_label: String,
    pub worst_control_label: String,
    pub strip_modulation: f32,
    pub banner_modulation: f32,
    pub hero_modulation: f32,
    pub strip_tile_modulation: f32,
    pub banner_tile_modulation: f32,
    pub hero_tile_modulation: f32,
}

impl ComboAudit {
    /// True when every text and control check and every composite modulation cap passes.
    pub fn passed(&self) -> bool {
        self.checks.iter().all(ContrastCheck::passed)
            && self.strip_modulation <= MAX_STRIP_MODULATION
            && self.banner_modulation <= MAX_BANNER_MODULATION
            && self.hero_modulation <= MAX_HERO_MODULATION
    }
}

/// Aggregate result across all 60 `(palette, mode, strength)` combinations.
#[derive(Clone, Debug)]
pub struct MatrixReport {
    pub combos: Vec<ComboAudit>,
    pub min_light_text: f32,
    pub min_dark_text: f32,
    pub min_light_control: f32,
    pub min_dark_control: f32,
    pub worst_light_text: String,
    pub worst_dark_text: String,
    pub worst_light_control: String,
    pub worst_dark_control: String,
}

impl MatrixReport {
    /// True when all 60 combinations satisfy every WCAG 2.2 AA and modulation contract.
    pub fn passed(&self) -> bool {
        self.combos.len() == 60 && self.combos.iter().all(ComboAudit::passed)
    }

    /// Formats the full 60-combination audit and summary minima as deterministic JSON.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(20 * 1024);
        let _ = writeln!(
            out,
            "{{\n  \"total_combinations\": {},\n  \"passed\": {},",
            self.combos.len(),
            self.passed()
        );
        let _ = writeln!(
            out,
            "  \"thresholds\": {{\"text_aa\": {MIN_TEXT_AA:.1}, \"control_aa\": {MIN_CONTROL_AA:.1}, \"strip_modulation_max\": {MAX_STRIP_MODULATION:.3}, \"banner_modulation_max\": {MAX_BANNER_MODULATION:.3}, \"hero_modulation_max\": {MAX_HERO_MODULATION:.3}}},"
        );
        let _ = writeln!(
            out,
            "  \"summary\": {{\n    \"min_light_text\": {:.3},\n    \"worst_light_text\": \"{}\",\n    \"min_dark_text\": {:.3},\n    \"worst_dark_text\": \"{}\",\n    \"min_light_control\": {:.3},\n    \"worst_light_control\": \"{}\",\n    \"min_dark_control\": {:.3},\n    \"worst_dark_control\": \"{}\"\n  }},\n  \"combinations\": [",
            self.min_light_text,
            self.worst_light_text,
            self.min_dark_text,
            self.worst_dark_text,
            self.min_light_control,
            self.worst_light_control,
            self.min_dark_control,
            self.worst_dark_control
        );
        for (index, combo) in self.combos.iter().enumerate() {
            write_combo_json(&mut out, combo);
            if index + 1 < self.combos.len() {
                out.push(',');
            }
            out.push('\n');
        }
        let _ = writeln!(out, "  ]\n}}");
        out
    }
}

fn write_combo_json(out: &mut String, combo: &ComboAudit) {
    let _ = writeln!(
        out,
        "    {{\n      \"palette\": \"{}\", \"mode\": \"{}\", \"strength\": \"{}\", \"passed\": {},\n      \"min_text_ratio\": {:.3}, \"worst_text\": \"{}\",\n      \"min_control_ratio\": {:.3}, \"worst_control\": \"{}\",\n      \"modulation\": {{\"strip\": {:.4}, \"empty_folder_banner\": {:.4}, \"settings_hero\": {:.4}}},\n      \"tile_only_modulation\": {{\"strip\": {:.4}, \"empty_folder_banner\": {:.4}, \"settings_hero\": {:.4}}},\n      \"checks\": [",
        combo.palette.toml(),
        mode_slug(combo.mode),
        strength_slug(combo.strength),
        combo.passed(),
        combo.min_text_ratio,
        combo.worst_text_label,
        combo.min_control_ratio,
        combo.worst_control_label,
        combo.strip_modulation,
        combo.banner_modulation,
        combo.hero_modulation,
        combo.strip_tile_modulation,
        combo.banner_tile_modulation,
        combo.hero_tile_modulation
    );
    for (i, c) in combo.checks.iter().enumerate() {
        let comma = if i + 1 < combo.checks.len() { "," } else { "" };
        let _ = writeln!(
            out,
            "        {{\"surface\": \"{}\", \"item\": \"{}\", \"kind\": \"{}\", \"ratio\": {:.3}, \"min\": {:.1}, \"passed\": {}}}{comma}",
            c.surface,
            c.item,
            c.kind.label(),
            c.ratio,
            c.min_required,
            c.passed()
        );
    }
    let _ = write!(out, "      ]\n    }}");
}

/// Applies `(palette, mode, strength)` to the global Navo theme and evicts cached tiles on `Off`.
pub fn apply_theme_combo(palette: ColorTheme, mode: Mode, strength: ChromeTexture, cx: &mut App) {
    let look = ThemeLook {
        color_theme: palette,
        ..ThemeLook::default()
    };
    tokens::apply_look(mode, look, cx);
    let mut theme = tokens::current(cx).clone();
    theme.chrome_texture = EffectiveTexture {
        strength,
        forced_off_reason: None,
    };
    cx.set_global(theme);
    if strength.is_off() {
        evict(cx);
    }
}

/// Parses a serialized palette ID (`open-sea`, `pelagic-tide`, etc.) into a [`ColorTheme`].
pub fn parse_palette(id: &str) -> Result<ColorTheme, String> {
    ColorTheme::ALL
        .into_iter()
        .find(|theme| theme.toml() == id)
        .ok_or_else(|| format!("unknown palette {id}"))
}

/// Parses a serialized chrome texture strength (`off`, `subtle`, `rich`).
pub fn parse_texture(id: &str) -> Result<ChromeTexture, String> {
    match id {
        "off" => Ok(ChromeTexture::Off),
        "subtle" => Ok(ChromeTexture::Subtle),
        "rich" => Ok(ChromeTexture::Rich),
        _ => Err(format!("unknown chrome texture strength {id}")),
    }
}

/// Stable slug for [`Mode`].
pub const fn mode_slug(mode: Mode) -> &'static str {
    match mode {
        Mode::Light => "light",
        Mode::Dark => "dark",
    }
}

/// Stable slug for [`ChromeTexture`].
pub const fn strength_slug(strength: ChromeTexture) -> &'static str {
    match strength {
        ChromeTexture::Off => "off",
        ChromeTexture::Subtle => "subtle",
        ChromeTexture::Rich => "rich",
    }
}

struct ModeMinima {
    light_text: (f32, String),
    dark_text: (f32, String),
    light_control: (f32, String),
    dark_control: (f32, String),
}

impl ModeMinima {
    fn new() -> Self {
        Self {
            light_text: (f32::INFINITY, String::new()),
            dark_text: (f32::INFINITY, String::new()),
            light_control: (f32::INFINITY, String::new()),
            dark_control: (f32::INFINITY, String::new()),
        }
    }

    fn record(&mut self, audit: &ComboAudit) {
        let prefix = format!(
            "{}/{}/{}",
            audit.palette.toml(),
            mode_slug(audit.mode),
            strength_slug(audit.strength)
        );
        let (text_slot, ctrl_slot) = match audit.mode {
            Mode::Light => (&mut self.light_text, &mut self.light_control),
            Mode::Dark => (&mut self.dark_text, &mut self.dark_control),
        };
        if audit.min_text_ratio < text_slot.0 {
            *text_slot = (
                audit.min_text_ratio,
                format!("{prefix}: {}", audit.worst_text_label),
            );
        }
        if audit.min_control_ratio < ctrl_slot.0 {
            *ctrl_slot = (
                audit.min_control_ratio,
                format!("{prefix}: {}", audit.worst_control_label),
            );
        }
    }
}

/// Evaluates all 10 palettes x 2 modes x 3 strengths = 60 combinations.
pub fn evaluate_matrix() -> MatrixReport {
    let mut combos = Vec::with_capacity(60);
    let mut minima = ModeMinima::new();
    for palette in ColorTheme::ALL {
        for mode in [Mode::Light, Mode::Dark] {
            for strength in ChromeTexture::ALL {
                let audit = evaluate_combo(palette, mode, strength);
                minima.record(&audit);
                combos.push(audit);
            }
        }
    }
    MatrixReport {
        combos,
        min_light_text: minima.light_text.0,
        min_dark_text: minima.dark_text.0,
        min_light_control: minima.light_control.0,
        min_dark_control: minima.dark_control.0,
        worst_light_text: minima.light_text.1,
        worst_dark_text: minima.dark_text.1,
        worst_light_control: minima.light_control.1,
        worst_dark_control: minima.dark_control.1,
    }
}
