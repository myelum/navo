use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::AppContext as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, Bounds, Context, Image, ImageFormat, IntoElement, ParentElement, Point,
    Render, Role, Styled, TestAppContext, Window, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, div, px, size,
};

use super::{
    BrandMark, HeaderSearch, NavoTitleBar, main_window_options, system_backdrop, window_options,
};
use crate::tokens::{self, Mode};

const WIDTH: f32 = 1000.;

/// A caller's mark: one flat square per scale band, so a test sees the bar drew the given images.
fn test_mark() -> BrandMark {
    let image = |edge: u32| {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{edge}" height="{edge}"><rect width="{edge}" height="{edge}" fill="#7f7f7f"/></svg>"##
        );
        Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
    };
    BrandMark {
        at_1x: image(24),
        at_2x: image(48),
    }
}

/// The window the title-bar tests draw: the bar as Navo builds it, or with the brand seam set.
struct Shell {
    closes: Rc<Cell<usize>>,
    /// The mark in place of Navo's own logo; `None` keeps Navo's.
    mark: Option<BrandMark>,
    /// Whether the chevron that hints the app menu sits after the title.
    menu_arrow: bool,
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let closes = self.closes.clone();
        let bar = NavoTitleBar::new("Navo")
            .header(HeaderSearch::new())
            .menu_arrow(self.menu_arrow)
            .on_close(move |_, _| closes.set(closes.get() + 1));
        let bar = match self.mark.clone() {
            Some(mark) => bar.mark(mark),
            None => bar,
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(bar)
            .child(div().flex_1())
    }
}

/// The bar exactly as Navo draws it: its own mark and the menu chevron.
fn open(cx: &mut TestAppContext, closes: Rc<Cell<usize>>) -> AnyWindowHandle {
    open_brand(cx, closes, None, true)
}

/// The bar through the brand seam: `mark` replaces Navo's logo when given, `menu_arrow` is the
/// chevron after the title.
fn open_brand(
    cx: &mut TestAppContext,
    closes: Rc<Cell<usize>>,
    mark: Option<BrandMark>,
    menu_arrow: bool,
) -> AnyWindowHandle {
    open_view(cx, move || Shell {
        closes,
        mark,
        menu_arrow,
    })
}

/// Opens a WIDTH-wide test window drawing `build`'s view under the light theme.
fn open_view<V: Render>(cx: &mut TestAppContext, build: impl FnOnce() -> V) -> AnyWindowHandle {
    cx.update(|cx| {
        gpui_kit::init(cx);
        tokens::apply(Mode::Light, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(WIDTH), px(600.)),
            })),
            ..window_options("Navo")
        };
        gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| build()))
            .expect("open test window")
            .0
    })
}

/// The bar with the minimise seam: `minimises` counts handler calls, `with_button` draws it.
struct MinimiseShell {
    minimises: Rc<Cell<usize>>,
    with_button: bool,
}

impl Render for MinimiseShell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let bar = NavoTitleBar::new("Navo");
        let bar = if self.with_button {
            let minimises = self.minimises.clone();
            bar.on_minimize("Minimise", move |_, _| {
                minimises.set(minimises.get() + 1);
            })
        } else {
            bar
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(bar)
            .child(div().flex_1())
    }
}

#[test]
fn window_options_hide_the_native_caption_and_keep_the_title() {
    let options = window_options("Navo");
    let titlebar = options.titlebar.expect("title bar options");
    assert_eq!(titlebar.title.as_deref(), Some("Navo"));
    assert!(titlebar.appears_transparent);
    assert!(options.app_owns_titlebar_drag);
}

#[test]
fn the_main_window_asks_for_the_system_backdrop() {
    let options = main_window_options("Navo", WindowBounds::default());
    assert_eq!(options.window_background, system_backdrop().window);
    if cfg!(not(windows)) {
        assert_eq!(
            options.window_background,
            WindowBackgroundAppearance::Opaque
        );
    }
    assert_eq!(
        window_options("Navo").window_background,
        WindowBackgroundAppearance::Opaque
    );
}

#[test]
fn the_main_window_sets_the_minimum_size() {
    let options = main_window_options("Navo", WindowBounds::default());
    assert_eq!(options.window_min_size, Some(size(px(800.), px(360.))));
}

#[test]
fn restored_window_bounds_are_clamped_to_the_minimum_size() {
    let restored = Bounds {
        origin: Point {
            x: px(50.),
            y: px(70.),
        },
        size: size(px(300.), px(200.)),
    };
    let expected = Bounds {
        size: size(px(800.), px(360.)),
        ..restored
    };
    for (bounds, expected) in [
        (
            WindowBounds::Windowed(restored),
            WindowBounds::Windowed(expected),
        ),
        (
            WindowBounds::Maximized(restored),
            WindowBounds::Maximized(expected),
        ),
        (
            WindowBounds::Fullscreen(restored),
            WindowBounds::Fullscreen(expected),
        ),
    ] {
        let options = main_window_options("Navo", bounds);
        assert_eq!(options.window_bounds, Some(expected));
    }
}

#[gpui_kit::test]
fn the_title_bar_shows_the_icon_title_and_search(cx: &mut TestAppContext) {
    let window = open(cx, Rc::default());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let bar = window.find("title-bar");
        assert!(bar.visible());
        assert_eq!(bar.bounds().size.width, px(WIDTH));
        assert_eq!(
            bar.bounds().size.height,
            tokens::current(cx).spacing.header_height
        );
        let title = window.find("title-bar-title");
        assert_eq!(title.role(), Some(Role::Label));
        assert_eq!(title.label(), Some("Navo"));
        let icon = window.find("title-bar-icon");
        assert!(icon.visible());
        assert_eq!(icon.bounds().size, size(px(24.), px(24.)));
        let search = window.find("title-bar-search");
        assert_eq!(search.label(), Some("Search or run a command"));
        assert!(search.bounds().left() > title.bounds().right());
        assert_eq!(window.find("title-bar-search-key").label(), Some("Ctrl+K"));
    })
    .expect("window");
}

#[gpui_kit::test]
fn header_content_neither_moves_nor_zooms_the_window(cx: &mut TestAppContext) {
    let window = open(cx, Rc::default());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.drag_to("title-bar-search", "title-bar-search-key", cx);
        window.double_click("title-bar-search", cx);
        assert!(window.find("title-bar-header").visible());
    })
    .expect("window");
}

#[gpui_kit::test]
fn the_menu_arrow_shows_by_default_and_can_be_hidden(cx: &mut TestAppContext) {
    let window = open(cx, Rc::default());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("title-bar-arrow").visible());
    })
    .expect("window");

    let window = open_brand(cx, Rc::default(), None, false);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("title-bar-title").visible());
        assert!(window.try_find("title-bar-arrow").is_none());
    })
    .expect("window");
}

#[gpui_kit::test]
fn a_brand_mark_draws_at_the_icon_size(cx: &mut TestAppContext) {
    let window = open_brand(cx, Rc::default(), Some(test_mark()), true);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let icon = window.find("title-bar-icon");
        assert!(icon.visible());
        assert_eq!(icon.bounds().size, size(px(24.), px(24.)));
    })
    .expect("window");
}

#[gpui_kit::test]
fn window_buttons_use_the_theme_colours(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        for mode in [Mode::Light, Mode::Dark] {
            tokens::apply(mode, cx);
            let colors = tokens::current(cx).colors;
            let kit = cx.theme();
            assert_eq!(kit.foreground, colors.text, "{mode:?} glyphs");
            assert_eq!(kit.secondary_hover, colors.hover, "{mode:?} hover");
            let close = kit.danger;
            let is_red = close.h < 0.05 || close.h > 0.95;
            assert!(is_red && close.s > 0.5, "{mode:?} close hover {close:?}");
        }
    });
}

#[cfg(target_os = "windows")]
#[gpui_kit::test]
fn the_title_bar_ends_with_minimise_maximise_and_close(cx: &mut TestAppContext) {
    let window = open(cx, Rc::default());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let controls = window.within("window-controls");
        let minimise = controls.find("minimize").bounds();
        let maximise = controls.find("maximize").bounds();
        let close = controls.find("close").bounds();
        assert!(minimise.right() <= maximise.left());
        assert!(maximise.right() <= close.left());
        assert_eq!(close.right(), px(WIDTH));
    })
    .expect("window");
}

#[gpui_kit::test]
fn on_minimize_draws_a_named_button_that_fires(cx: &mut TestAppContext) {
    let minimises = Rc::new(Cell::new(0));
    let window = open_view(cx, {
        let minimises = minimises.clone();
        move || MinimiseShell {
            minimises,
            with_button: true,
        }
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let button = window.find("title-bar-minimize");
        assert!(button.visible());
        assert_eq!(button.role(), Some(Role::Button));
        assert_eq!(button.label(), Some("Minimise"));
        if let Some(close) = window.try_find("close") {
            assert!(button.bounds().right() <= close.bounds().left());
        }
        window.click("title-bar-minimize", cx);
    })
    .expect("window");
    assert_eq!(minimises.get(), 1);
}

#[gpui_kit::test]
fn the_minimise_button_carries_its_label_as_a_tooltip(cx: &mut TestAppContext) {
    let window = open_view(cx, || MinimiseShell {
        minimises: Rc::default(),
        with_button: true,
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // The kit button reads its tooltip as the accessibility description.
        assert_eq!(
            window.find("title-bar-minimize").description(),
            Some("Minimise")
        );
    })
    .expect("window");
}

#[gpui_kit::test]
fn without_on_minimize_the_bar_draws_no_minimise_button(cx: &mut TestAppContext) {
    let window = open_view(cx, || MinimiseShell {
        minimises: Rc::default(),
        with_button: false,
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("title-bar-minimize").is_none());
    })
    .expect("window");
}

#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn server_decorations_leave_the_window_buttons_to_the_window_manager(cx: &mut TestAppContext) {
    let window = open(cx, Rc::default());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("title-bar").visible());
        assert!(window.try_find("close").is_none());
    })
    .expect("window");
}

struct LeadingShell;

impl Render for LeadingShell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::InteractiveElement as _;
        use gpui_kit::base::TestSupportExt as _;

        let block =
            |id: &'static str, width: f32| div().id(id).test_support().w(px(width)).h(px(28.));
        let bar = NavoTitleBar::new("Navo")
            .menu_arrow(false)
            .leading(block("leading-block", 200.))
            .header(HeaderSearch::new())
            .trailing(block("trailing-block", 90.));
        div().size_full().flex().flex_col().child(bar)
    }
}

#[gpui_kit::test]
fn the_search_stays_centred_between_leading_and_trailing_content(cx: &mut TestAppContext) {
    let window = open_view(cx, || LeadingShell);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let bar = window.find("title-bar").bounds();
        let search = window.find("title-bar-search").bounds();
        let leading = window.find("leading-block").bounds();
        let trailing = window.find("trailing-block").bounds();
        let off_centre = f32::from(search.center().x - bar.center().x).abs();
        assert!(off_centre <= 1., "search is {off_centre} px off centre");
        assert!(leading.right() <= search.left());
        assert!(search.right() <= trailing.left());
    })
    .expect("window");
}

struct InlineShell;

impl Render for InlineShell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::InteractiveElement as _;
        use gpui_kit::base::TestSupportExt as _;

        let bar = NavoTitleBar::new("Search")
            .height(px(36.))
            .menu_arrow(false)
            .inline_header(
                div()
                    .id("inline-strip")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .h_full(),
            )
            .trailing(
                div()
                    .id("inline-trailing")
                    .test_support()
                    .w(px(28.))
                    .h(px(28.)),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(bar)
            .child(div().flex_1())
    }
}

#[gpui_kit::test]
fn height_and_inline_header_render_in_flow_between_brand_and_trailing(cx: &mut TestAppContext) {
    let window = open_view(cx, || InlineShell);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let bar = window.find("title-bar").bounds();
        let title = window.find("title-bar-title").bounds();
        let header = window.find("title-bar-header").bounds();
        let trailing = window.find("inline-trailing").bounds();
        assert_eq!(bar.size.height, px(36.));
        assert!(header.left() >= title.right());
        assert!(header.right() <= trailing.left());
    })
    .expect("window");
}

struct TexturedTitleShell {
    opt_in: bool,
    on_mica: bool,
}

impl Render for TexturedTitleShell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let bar = NavoTitleBar::new("Navo")
            .header(HeaderSearch::new())
            .textured_chrome(self.opt_in);
        let bar = if self.on_mica { bar.on_mica() } else { bar };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(bar)
            .child(div().flex_1())
    }
}

fn set_title_bar_theme(
    cx: &mut TestAppContext,
    color_theme: tokens::ColorTheme,
    mode: Mode,
    strength: tokens::ChromeTexture,
) {
    cx.update(|cx| {
        let mut theme = tokens::Theme::with_look(
            mode,
            tokens::ThemeLook {
                color_theme,
                ..tokens::ThemeLook::default()
            },
        );
        theme.chrome_texture = tokens::EffectiveTexture {
            strength,
            forced_off_reason: None,
        };
        cx.set_global(theme);
    });
}

#[gpui_kit::test]
fn non_opt_in_title_bar_draws_zero_texture_even_when_rich(cx: &mut TestAppContext) {
    let window = open_view(cx, || TexturedTitleShell {
        opt_in: false,
        on_mica: false,
    });
    set_title_bar_theme(
        cx,
        tokens::ColorTheme::PelagicTide,
        Mode::Dark,
        tokens::ChromeTexture::Rich,
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("render");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("render");

    let s = cx.read(crate::chrome_texture::stats);
    assert_eq!(s.generations, 0);
    assert_eq!(s.live_tiles, 0);
    assert_eq!(s.total_draws(), 0);
}

#[gpui_kit::test]
fn opt_in_title_bar_draws_bounded_tile_and_preserves_hit_regions(cx: &mut TestAppContext) {
    let window = open_view(cx, || TexturedTitleShell {
        opt_in: true,
        on_mica: true,
    });
    set_title_bar_theme(
        cx,
        tokens::ColorTheme::GlacierBrass,
        Mode::Dark,
        tokens::ChromeTexture::Rich,
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("first paint");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let bar = window.find("title-bar");
        let search = window.find("title-bar-search");
        assert!(bar.visible());
        assert!(search.visible());
        window.drag_to("title-bar-search", "title-bar-search-key", cx);
        window.double_click("title-bar-search", cx);
        assert!(window.find("title-bar-header").visible());
    })
    .expect("textured title bar frame");

    let s = cx.read(crate::chrome_texture::stats);
    assert_eq!(s.generations, 1);
    assert_eq!(s.live_tiles, 1);
    assert_eq!(s.live_bytes, crate::chrome_texture::TILE_BYTES);
    assert!(s.draws_for(crate::chrome_texture::ChromeSurface::TitleBar) >= 1);

    // Turning Off immediately evicts the cached tile and skips draws.
    set_title_bar_theme(
        cx,
        tokens::ColorTheme::GlacierBrass,
        Mode::Dark,
        tokens::ChromeTexture::Off,
    );
    cx.update(crate::chrome_texture::reset_stats);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("off paint");
    cx.run_until_parked();
    let s = cx.read(crate::chrome_texture::stats);
    assert_eq!(s.live_tiles, 0);
    assert_eq!(s.live_bytes, 0);
    assert_eq!(s.total_draws(), 0);
}
