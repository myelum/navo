use gpui_kit::AppContext as _;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, Bounds, Context, Corners, IntoElement, ParentElement, Point, Render, Styled,
    TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};

use super::{
    ChromeLayerSpec, ChromeSurface, ScaleBucket, TILE_BYTES, TILE_EDGE, TILE_MAX_ALPHA, TileKey,
    chrome_layer, rasterize_tile, reset_stats, stats, tile_endpoints,
};
use crate::primitives::{GPU_IMAGES, read_tally};
use crate::tokens::{self, ChromeTexture, ColorTheme, EffectiveTexture, Mode, Theme, ThemeLook};

fn apply_texture_theme(
    cx: &mut AppContextGuard<'_>,
    color_theme: ColorTheme,
    mode: Mode,
    strength: ChromeTexture,
) {
    cx.update(|cx| {
        let mut theme = Theme::with_look(
            mode,
            ThemeLook {
                color_theme,
                ..ThemeLook::default()
            },
        );
        theme.chrome_texture = EffectiveTexture {
            strength,
            forced_off_reason: None,
        };
        cx.set_global(theme);
    });
}

type AppContextGuard<'a> = TestAppContext;

struct SurfaceShell {
    surface: ChromeSurface,
    corners: Corners<gpui_kit::Pixels>,
}

impl Render for SurfaceShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens::current(cx);
        let layer = chrome_layer(
            ChromeLayerSpec {
                surface: self.surface,
                base_fill: t.colors.background,
                corners: self.corners,
            },
            window,
            cx,
        );
        div().relative().w(px(640.)).h(px(40.)).children(layer)
    }
}

fn open_surface(
    cx: &mut TestAppContext,
    surface: ChromeSurface,
    color_theme: ColorTheme,
    mode: Mode,
    strength: ChromeTexture,
) -> AnyWindowHandle {
    cx.update(|cx| {
        gpui_kit::init(cx);
        let mut theme = Theme::with_look(
            mode,
            ThemeLook {
                color_theme,
                ..ThemeLook::default()
            },
        );
        theme.chrome_texture = EffectiveTexture {
            strength,
            forced_off_reason: None,
        };
        cx.set_global(theme);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(800.), px(200.)),
            })),
            ..WindowOptions::default()
        };
        gpui_kit::open_window(options, cx, |_, cx| {
            cx.new(|_| SurfaceShell {
                surface,
                corners: Corners::all(px(8.)),
            })
        })
        .expect("open chrome texture test window")
        .0
    })
}

fn render_and_settle(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("render first frame");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("render settled frame");
}

fn endpoints(theme: ColorTheme, mode: Mode) -> (gpui_kit::Hsla, gpui_kit::Hsla) {
    let full = Theme::with_look(
        mode,
        ThemeLook {
            color_theme: theme,
            ..ThemeLook::default()
        },
    );
    tile_endpoints(&full)
}

fn verify_seamless_tile(
    key: TileKey,
    hi: gpui_kit::Hsla,
    lo: gpui_kit::Hsla,
    max_alpha: u8,
) -> Vec<u8> {
    let a = rasterize_tile(key, hi, lo);
    let b = rasterize_tile(key, hi, lo);
    assert_eq!(a.dimensions(), (TILE_EDGE, TILE_EDGE));
    assert_eq!(a.as_raw().len(), TILE_BYTES);
    assert_eq!(a.as_raw(), b.as_raw(), "non-deterministic tile for {key:?}");

    let non_zero_alpha = a.pixels().filter(|px_val| px_val[3] > 0).count();
    for px_val in a.pixels() {
        assert!(
            px_val[3] <= max_alpha,
            "tile alpha {} exceeded cap {} for {key:?}",
            px_val[3],
            max_alpha
        );
    }
    assert!(
        non_zero_alpha > 1_000,
        "tile should carry visible texture pattern for {key:?}, found {non_zero_alpha} non-zero pixels"
    );

    let signed = |x: u32, y: u32| -> f32 {
        let p = a.get_pixel(x, y);
        let lum = f32::from(p[2]) * 0.299 + f32::from(p[1]) * 0.587 + f32::from(p[0]) * 0.114;
        let sign = if lum >= 127.5 { 1.0 } else { -1.0 };
        sign * f32::from(p[3])
    };
    let max_x_seam = (0..TILE_EDGE)
        .map(|y| (signed(0, y) - signed(TILE_EDGE - 1, y)).abs())
        .fold(0.0_f32, f32::max);
    let max_y_seam = (0..TILE_EDGE)
        .map(|x| (signed(x, 0) - signed(x, TILE_EDGE - 1)).abs())
        .fold(0.0_f32, f32::max);
    let max_x_interior = (0..TILE_EDGE)
        .flat_map(|y| (1..TILE_EDGE).map(move |x| (signed(x, y) - signed(x - 1, y)).abs()))
        .fold(0.0_f32, f32::max);
    let max_y_interior = (1..TILE_EDGE)
        .flat_map(|y| (0..TILE_EDGE).map(move |x| (signed(x, y) - signed(x, y - 1)).abs()))
        .fold(0.0_f32, f32::max);
    assert!(
        max_x_seam <= max_x_interior + 2.0,
        "X seam discontinuity for {key:?}: seam={max_x_seam} interior={max_x_interior}"
    );
    assert!(
        max_y_seam <= max_y_interior + 2.0,
        "Y seam discontinuity for {key:?}: seam={max_y_seam} interior={max_y_interior}"
    );
    a.into_raw()
}

#[test]
fn tiles_are_deterministic_seamless_and_within_modulation_caps() {
    let featured = [
        ColorTheme::PelagicTide,
        ColorTheme::NordicSlate,
        ColorTheme::VerdantArchive,
        ColorTheme::GlacierBrass,
    ];
    let max_alpha_byte = (TILE_MAX_ALPHA * 255.0).ceil() as u8;

    for theme in ColorTheme::ALL {
        for mode in [Mode::Dark, Mode::Light] {
            let (hi, lo) = endpoints(theme, mode);
            for scale in ScaleBucket::ALL {
                let key = TileKey { theme, mode, scale };
                let _ = verify_seamless_tile(key, hi, lo, max_alpha_byte);
            }
        }
    }

    // All 4 signature designs must produce distinct tiles (not recolored copies of one grain).
    let signatures: Vec<(ColorTheme, Vec<u8>)> = featured
        .into_iter()
        .map(|theme| {
            let (hi, lo) = endpoints(theme, Mode::Dark);
            let key = TileKey {
                theme,
                mode: Mode::Dark,
                scale: ScaleBucket::S100,
            };
            (theme, rasterize_tile(key, hi, lo).into_raw())
        })
        .collect();
    for i in 0..signatures.len() {
        for j in (i + 1)..signatures.len() {
            assert_ne!(
                signatures[i].1, signatures[j].1,
                "{:?} and {:?} produced identical tiles",
                signatures[i].0, signatures[j].0
            );
        }
    }
}

#[test]
fn surface_modulation_caps_match_plan_limits() {
    for strip in [ChromeSurface::TitleBar, ChromeSurface::ActivePaneHeader] {
        assert!(strip.max_modulation(ChromeTexture::Rich) <= 0.045);
        assert!(strip.max_modulation(ChromeTexture::Subtle) <= 0.0225);
        assert_eq!(strip.max_modulation(ChromeTexture::Off), 0.0);
        assert!(
            (strip.tile_opacity(ChromeTexture::Subtle) * 2.0
                - strip.tile_opacity(ChromeTexture::Rich))
            .abs()
                < 1e-6
        );
    }
    assert!(ChromeSurface::EmptyFolderBanner.max_modulation(ChromeTexture::Rich) <= 0.12);
    assert!(ChromeSurface::EmptyFolderBanner.max_modulation(ChromeTexture::Subtle) <= 0.06);
    assert!(ChromeSurface::SettingsHero.max_modulation(ChromeTexture::Rich) <= 0.13);
    assert!(ChromeSurface::SettingsHero.max_modulation(ChromeTexture::Subtle) <= 0.065);
}

#[gpui_kit::test]
fn redrawing_1000_times_uses_a_single_tile_generation(cx: &mut TestAppContext) {
    let window = open_surface(
        cx,
        ChromeSurface::TitleBar,
        ColorTheme::PelagicTide,
        Mode::Dark,
        ChromeTexture::Rich,
    );
    render_and_settle(cx, window);
    cx.update_window(window, |_, window, cx| {
        for _ in 0..1_000 {
            window.render_frame(cx);
        }
    })
    .expect("1000 redraws");

    let s = cx.read(stats);
    assert_eq!(
        s.generations, 1,
        "expected 1 tile generation across 1000 redraws"
    );
    assert_eq!(s.live_tiles, 1);
    assert_eq!(s.peak_live_tiles, 1);
    assert_eq!(s.live_bytes, TILE_BYTES);
    assert!(s.draws_for(ChromeSurface::TitleBar) >= 1_000);
}

#[gpui_kit::test]
fn switching_subtle_and_rich_does_not_regenerate_the_tile(cx: &mut TestAppContext) {
    let window = open_surface(
        cx,
        ChromeSurface::TitleBar,
        ColorTheme::NordicSlate,
        Mode::Dark,
        ChromeTexture::Subtle,
    );
    render_and_settle(cx, window);
    assert_eq!(cx.read(stats).generations, 1);

    for strength in [
        ChromeTexture::Rich,
        ChromeTexture::Subtle,
        ChromeTexture::Rich,
        ChromeTexture::Subtle,
    ] {
        apply_texture_theme(cx, ColorTheme::NordicSlate, Mode::Dark, strength);
        render_and_settle(cx, window);
    }

    let s = cx.read(stats);
    assert_eq!(
        s.generations, 1,
        "Subtle<->Rich must reuse the single cached tile"
    );
    assert_eq!(s.live_tiles, 1);
    assert_eq!(s.live_bytes, TILE_BYTES);
}

#[gpui_kit::test]
fn switching_themes_repeatedly_retains_at_most_one_live_tile(cx: &mut TestAppContext) {
    let window = open_surface(
        cx,
        ChromeSurface::TitleBar,
        ColorTheme::PelagicTide,
        Mode::Dark,
        ChromeTexture::Rich,
    );
    render_and_settle(cx, window);

    for theme in ColorTheme::ALL {
        for mode in [Mode::Dark, Mode::Light] {
            apply_texture_theme(cx, theme, mode, ChromeTexture::Rich);
            render_and_settle(cx, window);
            let s = cx.read(stats);
            assert_eq!(
                s.live_tiles, 1,
                "expected 1 live tile on {theme:?}/{mode:?}"
            );
            assert_eq!(s.peak_live_tiles, 1, "peak live tiles exceeded 1");
            assert_eq!(s.live_bytes, TILE_BYTES);
            let gpu = cx.read(|cx| read_tally(&GPU_IMAGES, cx));
            assert!(
                gpu.bytes <= TILE_BYTES as u64,
                "GPU_IMAGES retained {} bytes > {}",
                gpu.bytes,
                TILE_BYTES
            );
        }
    }
}

#[gpui_kit::test]
fn switching_to_off_evicts_immediately_and_performs_zero_draws(cx: &mut TestAppContext) {
    let window = open_surface(
        cx,
        ChromeSurface::TitleBar,
        ColorTheme::VerdantArchive,
        Mode::Dark,
        ChromeTexture::Rich,
    );
    render_and_settle(cx, window);
    assert_eq!(cx.read(stats).live_tiles, 1);

    apply_texture_theme(
        cx,
        ColorTheme::VerdantArchive,
        Mode::Dark,
        ChromeTexture::Off,
    );
    cx.update(reset_stats);
    render_and_settle(cx, window);

    let s = cx.read(stats);
    assert_eq!(s.live_tiles, 0, "tile must be evicted immediately on Off");
    assert_eq!(s.live_bytes, 0);
    assert_eq!(s.generations, 0, "Off must never generate a tile");
    assert_eq!(s.total_draws(), 0, "Off must record zero tile draws");
    let gpu = cx.read(|cx| read_tally(&GPU_IMAGES, cx));
    assert_eq!(gpu.bytes, 0, "GPU_IMAGES must release tile bytes on Off");
}

#[gpui_kit::test]
fn first_paint_stays_flat_while_tile_is_pending_then_draws_ramp_and_tile_when_ready(
    cx: &mut TestAppContext,
) {
    let window = open_surface(
        cx,
        ChromeSurface::TitleBar,
        ColorTheme::PelagicTide,
        Mode::Dark,
        ChromeTexture::Rich,
    );
    // First paint before background tile rasterization completes: flat base fill only.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("first paint while pending");
    let pending = cx.read(stats);
    assert_eq!(pending.live_tiles, 0, "tile must still be pending");
    assert_eq!(pending.ramp_draws, 0, "ramp must not paint while pending");
    assert_eq!(
        pending.total_draws(),
        0,
        "tile must not paint while pending"
    );

    // Once background rasterization finishes, next paint renders both ramp and tile.
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("paint after ready");
    let ready = cx.read(stats);
    assert_eq!(ready.live_tiles, 1);
    assert!(ready.ramp_draws >= 1, "ramp must paint once tile is ready");
    assert!(ready.total_draws() >= 1, "tile must paint once ready");

    // Switching palettes evicts old tile and keeps first paint flat until new tile is ready.
    apply_texture_theme(
        cx,
        ColorTheme::GlacierBrass,
        Mode::Light,
        ChromeTexture::Rich,
    );
    cx.update(reset_stats);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("first paint after theme switch");
    let switching = cx.read(stats);
    assert_eq!(switching.live_tiles, 0);
    assert_eq!(
        switching.ramp_draws, 0,
        "ramp must stay flat during theme switch"
    );
    assert_eq!(switching.total_draws(), 0);

    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("paint after theme switch ready");
    let settled = cx.read(stats);
    assert_eq!(settled.live_tiles, 1);
    assert!(settled.ramp_draws >= 1);
    assert!(settled.total_draws() >= 1);
}
