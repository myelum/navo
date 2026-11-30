use super::{ColorTheme, Tokens, lch};

const OPEN_SEA: Tokens = Tokens {
    bg: lch(93.8, 0.012, 232.),
    surface: lch(100., 0., 232.),
    raised: lch(99.7, 0.001, 232.),
    border: lch(90., 0.013, 232.),
    selected: lch(92.2, 0.019, 230.),
    text: lch(22., 0.028, 242.),
    muted: lch(46., 0.027, 240.),
    border_strong: lch(61., 0.022, 238.),
    accent: lch(51., 0.12, 230.),
    accent_text: lch(46., 0.11, 232.),
    danger: lch(49., 0.2, 22.),
    success: lch(49., 0.13, 155.),
    warning: lch(50., 0.11, 80.),
    info: lch(50., 0.15, 262.),
};

const RED_BILL: Tokens = Tokens {
    bg: lch(93.8, 0.012, 250.),
    surface: lch(100., 0., 250.),
    raised: lch(99.7, 0.002, 250.),
    border: lch(90., 0.013, 250.),
    selected: lch(92.2, 0.019, 250.),
    text: lch(22., 0.024, 250.),
    muted: lch(46., 0.024, 250.),
    border_strong: lch(61., 0.019, 250.),
    accent: lch(51., 0.12, 250.),
    accent_text: lch(46., 0.11, 250.),
    danger: lch(48., 0.19, 18.),
    success: lch(48., 0.12, 150.),
    warning: lch(50., 0.11, 95.),
    info: lch(50., 0.13, 235.),
};

const BLACK_CAP: Tokens = Tokens {
    bg: lch(93.8, 0.01, 245.),
    surface: lch(100., 0., 245.),
    raised: lch(99.7, 0.002, 245.),
    border: lch(90., 0.011, 245.),
    selected: lch(92.2, 0.022, 48.),
    text: lch(22., 0.02, 245.),
    muted: lch(46., 0.02, 245.),
    border_strong: lch(61., 0.016, 245.),
    accent: lch(51., 0.14, 48.),
    accent_text: lch(46., 0.129, 48.),
    danger: lch(48., 0.19, 15.),
    success: lch(48., 0.12, 160.),
    warning: lch(50., 0.11, 95.),
    info: lch(50., 0.13, 245.),
};

const FINE_MESH: Tokens = Tokens {
    bg: lch(93.8, 0.006, 85.),
    surface: lch(100., 0., 85.),
    raised: lch(99.7, 0.002, 85.),
    border: lch(90., 0.007, 85.),
    selected: lch(92.2, 0.016, 195.),
    text: lch(22., 0.012, 85.),
    muted: lch(46., 0.012, 85.),
    border_strong: lch(61., 0.01, 85.),
    accent: lch(51., 0.1, 195.),
    accent_text: lch(46., 0.092, 195.),
    danger: lch(48., 0.19, 22.),
    success: lch(48., 0.12, 150.),
    warning: lch(50., 0.11, 85.),
    info: lch(50., 0.13, 245.),
};

const GRAIN: Tokens = Tokens {
    bg: lch(93.8, 0.004, 80.),
    surface: lch(100., 0., 80.),
    raised: lch(99.7, 0.002, 80.),
    border: lch(90., 0.004, 80.),
    selected: lch(92.2, 0.018, 72.),
    text: lch(22., 0.008, 80.),
    muted: lch(46., 0.008, 80.),
    border_strong: lch(61., 0.006, 80.),
    accent: lch(51., 0.11, 72.),
    accent_text: lch(46., 0.101, 72.),
    danger: lch(48., 0.19, 25.),
    success: lch(48., 0.12, 150.),
    warning: lch(50., 0.11, 95.),
    info: lch(50., 0.13, 235.),
};

const INK_AND_AMBER: Tokens = Tokens {
    bg: lch(93.8, 0.012, 255.),
    surface: lch(100., 0., 255.),
    raised: lch(99.7, 0.002, 255.),
    border: lch(90., 0.013, 255.),
    selected: lch(92.2, 0.018, 255.),
    text: lch(22., 0.024, 255.),
    muted: lch(46., 0.024, 255.),
    border_strong: lch(61., 0.019, 255.),
    accent: lch(51., 0.11, 255.),
    accent_text: lch(46., 0.101, 255.),
    danger: lch(48., 0.19, 20.),
    success: lch(48., 0.12, 158.),
    warning: lch(50., 0.11, 90.),
    info: lch(50., 0.13, 225.),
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
