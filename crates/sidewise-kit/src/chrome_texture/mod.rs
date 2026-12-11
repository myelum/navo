//! Bounded single-tile cache and corner-clipped painter for allowlisted Navo chrome surfaces.

mod pattern;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{
    AnyElement, App, Bounds, ColorSpace, Corners, Global, Hsla, IntoElement, ParentElement, Pixels,
    RenderImage, Styled, Task, Window, canvas, div, fill, linear_color_stop, linear_gradient,
    point, px, size,
};
use image::RgbaImage;

use crate::tokens::{self, ChromeTexture, Theme, relative_luminance};

pub use pattern::{ScaleBucket, TILE_BYTES, TILE_EDGE, TILE_MAX_ALPHA, TileKey, rasterize_tile};

const EDGE_EPS: f32 = 0.5;
const MIN_TILE_LOGICAL_PX: f32 = 32.0;

/// The four Navo chrome surfaces allowlisted to paint a textured gradient layer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ChromeSurface {
    TitleBar,
    ActivePaneHeader,
    EmptyFolderBanner,
    SettingsHero,
}

impl ChromeSurface {
    /// All allowlisted chrome surfaces.
    pub const ALL: [Self; 4] = [
        Self::TitleBar,
        Self::ActivePaneHeader,
        Self::EmptyFolderBanner,
        Self::SettingsHero,
    ];

    /// Peak tile relief modulation factor for this surface at `strength`.
    pub const fn max_modulation(self, strength: ChromeTexture) -> f32 {
        let rich = match self {
            Self::TitleBar | Self::ActivePaneHeader => 0.024,
            Self::EmptyFolderBanner => 0.062,
            Self::SettingsHero => 0.068,
        };
        match strength {
            ChromeTexture::Off => 0.0,
            ChromeTexture::Subtle => rich * 0.5,
            ChromeTexture::Rich => rich,
        }
    }

    /// Element opacity multiplier applied to the shared 128x128 tile without regenerating it.
    pub const fn tile_opacity(self, strength: ChromeTexture) -> f32 {
        self.max_modulation(strength) / TILE_MAX_ALPHA
    }

    /// Wash opacity applied to the 5-stop chromatic ramp behind this surface.
    pub const fn ramp_opacity(self, strength: ChromeTexture) -> f32 {
        let rich = match self {
            Self::TitleBar | Self::ActivePaneHeader => 0.028,
            Self::EmptyFolderBanner => 0.090,
            Self::SettingsHero => 0.098,
        };
        match strength {
            ChromeTexture::Off => 0.0,
            ChromeTexture::Subtle => rich * 0.5,
            ChromeTexture::Rich => rich,
        }
    }
}

/// Configuration for painting one allowlisted textured chrome surface.
#[derive(Clone, Copy, Debug)]
pub struct ChromeLayerSpec {
    pub surface: ChromeSurface,
    pub base_fill: Hsla,
    pub corners: Corners<Pixels>,
}

impl ChromeLayerSpec {
    /// Builds a spec clipped to `top_radius` on top corners and square bottom corners.
    pub fn top_rounded(surface: ChromeSurface, base_fill: Hsla, top_radius: Pixels) -> Self {
        Self {
            surface,
            base_fill,
            corners: Corners {
                top_left: top_radius,
                top_right: top_radius,
                bottom_left: px(0.),
                bottom_right: px(0.),
            },
        }
    }
}

/// Inspection counters for bounded tile caching and per-surface draw audits.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ChromeTextureStats {
    pub generations: u64,
    pub live_tiles: usize,
    pub peak_live_tiles: usize,
    pub live_bytes: usize,
    pub ramp_draws: u64,
    pub title_bar_draws: u64,
    pub active_pane_header_draws: u64,
    pub empty_folder_banner_draws: u64,
    pub settings_hero_draws: u64,
}

impl ChromeTextureStats {
    /// Draw count recorded for one allowlisted surface.
    pub const fn draws_for(&self, surface: ChromeSurface) -> u64 {
        match surface {
            ChromeSurface::TitleBar => self.title_bar_draws,
            ChromeSurface::ActivePaneHeader => self.active_pane_header_draws,
            ChromeSurface::EmptyFolderBanner => self.empty_folder_banner_draws,
            ChromeSurface::SettingsHero => self.settings_hero_draws,
        }
    }

    /// Total tile draws recorded across every allowlisted surface.
    pub const fn total_draws(&self) -> u64 {
        self.title_bar_draws
            + self.active_pane_header_draws
            + self.empty_folder_banner_draws
            + self.settings_hero_draws
    }
}

struct ReadyTile {
    key: TileKey,
    image: Arc<RenderImage>,
    bytes: usize,
}

#[derive(Default)]
struct ChromeTileCache {
    active: Option<ReadyTile>,
    pending: Option<TileKey>,
    request_gen: u64,
    task: Option<Task<()>>,
    stats: ChromeTextureStats,
    owner_draws: HashMap<(ChromeSurface, u64), u64>,
}

impl Global for ChromeTileCache {}

/// Highlight and shadow token endpoints for tile rasterization, ordered bright-first.
pub fn tile_endpoints(theme: &Theme) -> (Hsla, Hsla) {
    let (a, b) = if let Some(ramp) = theme.color_theme.specimen_ramp() {
        (ramp[0], ramp[4])
    } else {
        (theme.colors.text, theme.colors.rail)
    };
    if relative_luminance(a) >= relative_luminance(b) {
        (a, b)
    } else {
        (b, a)
    }
}

/// Returns a non-interactive, corner-clipped background element painting the 5-stop
/// token ramp and tiled 128x128 texture, or `None` when effective chrome texture is `Off`.
pub fn chrome_layer(spec: ChromeLayerSpec, window: &Window, cx: &mut App) -> Option<AnyElement> {
    build_chrome_layer(spec, None, window, cx)
}

/// Like [`chrome_layer`], tagging tile draws with `owner` (e.g. `PaneId::get`) for draw audits.
pub fn chrome_layer_owned(
    spec: ChromeLayerSpec,
    owner: u64,
    window: &Window,
    cx: &mut App,
) -> Option<AnyElement> {
    build_chrome_layer(spec, Some(owner), window, cx)
}

fn build_chrome_layer(
    spec: ChromeLayerSpec,
    owner: Option<u64>,
    window: &Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let theme = tokens::current(cx).clone();
    if !theme.chrome_texture.is_active() {
        evict(cx);
        return None;
    }
    let strength = theme.chrome_texture.strength;
    let key = TileKey {
        theme: theme.color_theme,
        mode: theme.mode,
        scale: ScaleBucket::from_scale(window.scale_factor()),
    };
    let _ = request_or_get_tile(key, &theme, cx);
    let ramp = theme.color_theme.chrome_ramp(theme.mode);
    let ramp_alpha = spec.surface.ramp_opacity(strength);
    let tile_alpha = spec.surface.tile_opacity(strength);

    let ramp_canvas = canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let ready = ready_image(key, cx).is_some();
            let alpha = if ready { ramp_alpha } else { 0.0 };
            if alpha > 0.0 && bounds.size.width > px(0.) && bounds.size.height > px(0.) {
                record_ramp_draw(cx);
            }
            paint_ramp(bounds, spec.base_fill, ramp, alpha, spec.corners, window);
        },
    )
    .absolute()
    .inset_0();

    let tile_layer = div().absolute().inset_0().opacity(tile_alpha).child(
        canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                paint_tiles(bounds, spec.corners, key, (spec.surface, owner), window, cx);
            },
        )
        .absolute()
        .inset_0(),
    );

    Some(
        div()
            .absolute()
            .inset_0()
            .child(ramp_canvas)
            .child(tile_layer)
            .into_any_element(),
    )
}

/// Immediately evicts any cached GPU tile and cancels in-flight rasterization.
pub fn evict(cx: &mut App) {
    if !cx.has_global::<ChromeTileCache>() {
        return;
    }
    let evicted = {
        let cache = cx.global_mut::<ChromeTileCache>();
        cache.pending = None;
        cache.task = None;
        cache.request_gen = cache.request_gen.wrapping_add(1);
        cache.stats.live_tiles = 0;
        cache.stats.live_bytes = 0;
        cache.active.take().map(|ready| ready.image)
    };
    if let Some(image) = evicted {
        crate::primitives::release_image(image, cx);
    }
}

/// Snapshot of bounded tile cache and per-surface draw counters.
pub fn stats(cx: &App) -> ChromeTextureStats {
    cx.try_global::<ChromeTileCache>()
        .map(|cache| cache.stats)
        .unwrap_or_default()
}

/// Draw count recorded for one allowlisted `(surface, owner)` pair since last reset.
pub fn owner_draws(cx: &App, surface: ChromeSurface, owner: u64) -> u64 {
    cx.try_global::<ChromeTileCache>()
        .and_then(|cache| cache.owner_draws.get(&(surface, owner)).copied())
        .unwrap_or(0)
}

/// Resets cumulative draw and generation counters while keeping live tile state accurate.
pub fn reset_stats(cx: &mut App) {
    if !cx.has_global::<ChromeTileCache>() {
        return;
    }
    let cache = cx.global_mut::<ChromeTileCache>();
    let live_tiles = usize::from(cache.active.is_some());
    let live_bytes = cache.active.as_ref().map_or(0, |ready| ready.bytes);
    cache.owner_draws.clear();
    cache.stats = ChromeTextureStats {
        generations: 0,
        live_tiles,
        peak_live_tiles: live_tiles,
        live_bytes,
        ramp_draws: 0,
        title_bar_draws: 0,
        active_pane_header_draws: 0,
        empty_folder_banner_draws: 0,
        settings_hero_draws: 0,
    };
}

fn request_or_get_tile(key: TileKey, theme: &Theme, cx: &mut App) -> Option<Arc<RenderImage>> {
    if let Some(image) = cx
        .try_global::<ChromeTileCache>()
        .and_then(|cache| cache.active.as_ref())
        .filter(|ready| ready.key == key)
        .map(|ready| ready.image.clone())
    {
        return Some(image);
    }

    let (evicted, generation) = {
        let cache = cx.default_global::<ChromeTileCache>();
        let evicted = cache.active.take().map(|ready| ready.image);
        if evicted.is_some() {
            cache.stats.live_tiles = 0;
            cache.stats.live_bytes = 0;
        }
        if cache.pending == Some(key) {
            (evicted, None)
        } else {
            cache.request_gen = cache.request_gen.wrapping_add(1);
            cache.pending = Some(key);
            (evicted, Some(cache.request_gen))
        }
    };
    if let Some(old) = evicted {
        crate::primitives::release_image(old, cx);
    }
    if let Some(generation) = generation {
        let (highlight, shadow) = tile_endpoints(theme);
        let work = cx
            .background_executor()
            .spawn(async move { rasterize_tile(key, highlight, shadow) });
        let task = cx.spawn(async move |cx| {
            let pixels = work.await;
            cx.update(|cx| install_ready_tile(key, generation, pixels, cx));
        });
        cx.default_global::<ChromeTileCache>().task = Some(task);
    }
    None
}

fn install_ready_tile(key: TileKey, generation: u64, pixels: RgbaImage, cx: &mut App) {
    if !tokens::current(cx).chrome_texture.is_active() {
        return;
    }
    let matches = cx
        .try_global::<ChromeTileCache>()
        .is_some_and(|cache| cache.request_gen == generation && cache.pending == Some(key));
    if !matches {
        return;
    }
    let gpu = crate::primitives::gpu_images(cx);
    let bytes = pixels.as_raw().len();
    let image = crate::primitives::new_image(pixels, &gpu);
    let evicted = {
        let cache = cx.default_global::<ChromeTileCache>();
        let evicted = cache
            .active
            .replace(ReadyTile { key, image, bytes })
            .map(|old| old.image);
        cache.pending = None;
        cache.task = None;
        cache.stats.generations += 1;
        cache.stats.live_tiles = 1;
        cache.stats.peak_live_tiles = cache.stats.peak_live_tiles.max(1);
        cache.stats.live_bytes = bytes;
        evicted
    };
    if let Some(old) = evicted {
        crate::primitives::release_image(old, cx);
    }
    cx.refresh_windows();
}

fn record_ramp_draw(cx: &mut App) {
    cx.default_global::<ChromeTileCache>().stats.ramp_draws += 1;
}

fn record_draw(surface: ChromeSurface, owner: Option<u64>, cx: &mut App) {
    let cache = cx.default_global::<ChromeTileCache>();
    if let Some(id) = owner {
        *cache.owner_draws.entry((surface, id)).or_insert(0) += 1;
    }
    let stats = &mut cache.stats;
    match surface {
        ChromeSurface::TitleBar => stats.title_bar_draws += 1,
        ChromeSurface::ActivePaneHeader => stats.active_pane_header_draws += 1,
        ChromeSurface::EmptyFolderBanner => stats.empty_folder_banner_draws += 1,
        ChromeSurface::SettingsHero => stats.settings_hero_draws += 1,
    }
}

fn paint_ramp(
    bounds: Bounds<Pixels>,
    base_fill: Hsla,
    ramp: [Hsla; 5],
    ramp_alpha: f32,
    corners: Corners<Pixels>,
    window: &mut Window,
) {
    if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
        return;
    }
    if base_fill.a > 0.0 {
        window.paint_quad(fill(bounds, base_fill).corner_radii(corners));
    }
    if ramp_alpha <= 0.0 {
        return;
    }
    let max_corner = f32::from(
        corners
            .top_left
            .max(corners.top_right)
            .max(corners.bottom_left)
            .max(corners.bottom_right),
    );
    if f32::from(bounds.size.width) < max_corner * 4.0 {
        let grad = linear_gradient(
            90.,
            linear_color_stop(ramp[0].opacity(ramp_alpha), 0.),
            linear_color_stop(ramp[4].opacity(ramp_alpha), 1.),
        )
        .color_space(ColorSpace::Oklab);
        window.paint_quad(fill(bounds, grad).corner_radii(corners));
        return;
    }
    for i in 0..4 {
        let x0 = if i == 0 {
            bounds.left()
        } else {
            bounds.left() + bounds.size.width * (i as f32 / 4.0)
        };
        let x1 = if i == 3 {
            bounds.right()
        } else {
            bounds.left() + bounds.size.width * ((i + 1) as f32 / 4.0)
        };
        let band = Bounds::new(point(x0, bounds.top()), size(x1 - x0, bounds.size.height));
        let grad = linear_gradient(
            90.,
            linear_color_stop(ramp[i].opacity(ramp_alpha), 0.),
            linear_color_stop(ramp[i + 1].opacity(ramp_alpha), 1.),
        )
        .color_space(ColorSpace::Oklab);
        window.paint_quad(fill(band, grad).corner_radii(cell_corners(band, bounds, corners)));
    }
}

fn ready_image(key: TileKey, cx: &App) -> Option<Arc<RenderImage>> {
    if !tokens::current(cx).chrome_texture.is_active() {
        return None;
    }
    cx.try_global::<ChromeTileCache>()
        .and_then(|cache| cache.active.as_ref())
        .filter(|ready| ready.key == key)
        .map(|ready| ready.image.clone())
}

fn paint_tiles(
    bounds: Bounds<Pixels>,
    corners: Corners<Pixels>,
    key: TileKey,
    (surface, owner): (ChromeSurface, Option<u64>),
    window: &mut Window,
    cx: &mut App,
) {
    if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
        return;
    }
    let Some(tile_image) = ready_image(key, cx) else {
        return;
    };
    record_draw(surface, owner, cx);
    let step = (TILE_EDGE as f32 / window.scale_factor().max(0.5)).max(MIN_TILE_LOGICAL_PX);
    let cols = (f32::from(bounds.size.width) / step).ceil().max(1.0) as u32;
    let rows = (f32::from(bounds.size.height) / step).ceil().max(1.0) as u32;
    for row in 0..rows {
        for col in 0..cols {
            let tile_rect = Bounds::new(
                point(
                    bounds.left() + px(col as f32 * step),
                    bounds.top() + px(row as f32 * step),
                ),
                size(px(step), px(step)),
            );
            let clip = tile_rect.intersect(&bounds);
            if clip.size.width <= px(0.) || clip.size.height <= px(0.) {
                continue;
            }
            let tile_corners = cell_corners(clip, bounds, corners);
            let _ = window.paint_image(clip, tile_rect, tile_corners, tile_image.clone(), 0, false);
        }
    }
}

fn cell_corners(
    cell: Bounds<Pixels>,
    outer: Bounds<Pixels>,
    radii: Corners<Pixels>,
) -> Corners<Pixels> {
    let left = f32::from(cell.left() - outer.left()) <= EDGE_EPS;
    let top = f32::from(cell.top() - outer.top()) <= EDGE_EPS;
    let right = f32::from(outer.right() - cell.right()) <= EDGE_EPS;
    let bottom = f32::from(outer.bottom() - cell.bottom()) <= EDGE_EPS;
    let pick = |on: bool, r: Pixels| if on { r } else { px(0.) };
    Corners {
        top_left: pick(left && top, radii.top_left),
        top_right: pick(right && top, radii.top_right),
        bottom_left: pick(left && bottom, radii.bottom_left),
        bottom_right: pick(right && bottom, radii.bottom_right),
    }
}
