use super::{ColorTheme, Tokens, lch};

const OPEN_SEA: Tokens = Tokens {
    bg: lch(15., 0.02, 242.),
    surface: lch(21., 0.021, 238.),
    raised: lch(24.5, 0.023, 237.),
    border: lch(29., 0.022, 237.),
    selected: lch(30.5, 0.036, 212.),
    text: lch(93.5, 0.009, 228.),
    muted: lch(71., 0.025, 232.),
    border_strong: lch(57., 0.025, 235.),
    accent: lch(80.5, 0.115, 212.),
    accent_text: lch(80.5, 0.115, 212.),
    danger: lch(70., 0.17, 22.),
    success: lch(79., 0.14, 155.),
    warning: lch(82., 0.13, 80.),
    info: lch(77., 0.12, 262.),
};

const RED_BILL: Tokens = Tokens {
    bg: lch(15., 0.012, 250.),
    surface: lch(21., 0.012, 250.),
    raised: lch(24.5, 0.012, 250.),
    border: lch(29., 0.012, 250.),
    selected: lch(29.8, 0.029, 250.),
    text: lch(93.5, 0.012, 250.),
    muted: lch(71., 0.014, 250.),
    border_strong: lch(57., 0.016, 250.),
    accent: lch(76., 0.12, 250.),
    accent_text: lch(76., 0.12, 250.),
    danger: lch(72., 0.17, 18.),
    success: lch(82., 0.13, 150.),
    warning: lch(82., 0.13, 95.),
    info: lch(77., 0.12, 235.),
};

const BLACK_CAP: Tokens = Tokens {
    bg: lch(15., 0.01, 245.),
    surface: lch(21., 0.01, 245.),
    raised: lch(24.5, 0.01, 245.),
    border: lch(29., 0.01, 245.),
    selected: lch(29.8, 0.031, 48.),
    text: lch(93.5, 0.01, 245.),
    muted: lch(71., 0.012, 245.),
    border_strong: lch(57., 0.013, 245.),
    accent: lch(76., 0.14, 48.),
    accent_text: lch(76., 0.14, 48.),
    danger: lch(72., 0.17, 15.),
    success: lch(82., 0.13, 160.),
    warning: lch(82., 0.13, 95.),
    info: lch(77., 0.12, 245.),
};

const FINE_MESH: Tokens = Tokens {
    bg: lch(15., 0.006, 85.),
    surface: lch(21., 0.006, 85.),
    raised: lch(24.5, 0.006, 85.),
    border: lch(29., 0.006, 85.),
    selected: lch(29.8, 0.021, 195.),
    text: lch(93.5, 0.006, 85.),
    muted: lch(71., 0.007, 85.),
    border_strong: lch(57., 0.008, 85.),
    accent: lch(76., 0.1, 195.),
    accent_text: lch(76., 0.1, 195.),
    danger: lch(72., 0.17, 22.),
    success: lch(82., 0.13, 150.),
    warning: lch(82., 0.13, 85.),
    info: lch(77., 0.12, 245.),
};

const GRAIN: Tokens = Tokens {
    bg: lch(15., 0.01, 80.),
    surface: lch(21., 0.01, 80.),
    raised: lch(24.5, 0.01, 80.),
    border: lch(29., 0.01, 80.),
    selected: lch(29.8, 0.026, 72.),
    text: lch(93.5, 0.01, 80.),
    muted: lch(71., 0.012, 80.),
    border_strong: lch(57., 0.013, 80.),
    accent: lch(76., 0.11, 72.),
    accent_text: lch(76., 0.11, 72.),
    danger: lch(72., 0.17, 25.),
    success: lch(82., 0.13, 150.),
    warning: lch(82., 0.13, 95.),
    info: lch(77., 0.12, 235.),
};

const INK_AND_AMBER: Tokens = Tokens {
    bg: lch(15., 0.012, 255.),
    surface: lch(21., 0.012, 255.),
    raised: lch(24.5, 0.012, 255.),
    border: lch(29., 0.012, 255.),
    selected: lch(29.8, 0.028, 255.),
    text: lch(93.5, 0.012, 255.),
    muted: lch(71., 0.014, 255.),
    border_strong: lch(57., 0.016, 255.),
    accent: lch(76., 0.11, 255.),
    accent_text: lch(76., 0.11, 255.),
    danger: lch(72., 0.17, 20.),
    success: lch(82., 0.13, 158.),
    warning: lch(82., 0.13, 90.),
    info: lch(77., 0.12, 225.),
};

pub(super) fn tokens(theme: ColorTheme) -> Tokens {
    match theme {
        ColorTheme::OpenSea => OPEN_SEA,
        ColorTheme::RedBill => RED_BILL,
        ColorTheme::BlackCap => BLACK_CAP,
        ColorTheme::FineMesh => FINE_MESH,
        ColorTheme::Grain => GRAIN,
        ColorTheme::InkAndAmber => INK_AND_AMBER,
    }
}
