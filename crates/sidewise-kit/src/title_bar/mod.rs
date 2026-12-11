mod backdrop;
mod brand;
mod search;

#[cfg(test)]
mod tests;

use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::TitleBar;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, ClickEvent, Corners, Decorations, InteractiveElement, IntoElement,
    ParentElement, Pixels, RenderOnce, SharedString, Size, Styled, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, px, size, transparent_black,
};

use crate::primitives::{IconButton, IconName};
use crate::tokens::{self, Theme};

pub use backdrop::{GradientLayer, system_backdrop};
pub use brand::BrandMark;
pub use brand::icon_for as logo;
pub use search::HeaderSearch;

type WindowHandler = Rc<dyn Fn(&mut Window, &mut App)>;
pub(crate) type AppButtonHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub fn window_options(title: impl Into<SharedString>) -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    }
}

const MAIN_WINDOW_MIN_SIZE: (f32, f32) = (800., 360.);

fn main_window_min_size() -> Size<Pixels> {
    size(px(MAIN_WINDOW_MIN_SIZE.0), px(MAIN_WINDOW_MIN_SIZE.1))
}

pub fn at_least_minimum(mut bounds: WindowBounds) -> WindowBounds {
    let minimum = main_window_min_size();
    let (WindowBounds::Windowed(restored)
    | WindowBounds::Maximized(restored)
    | WindowBounds::Fullscreen(restored)) = &mut bounds;
    restored.size.width = restored.size.width.max(minimum.width);
    restored.size.height = restored.size.height.max(minimum.height);
    bounds
}

pub fn main_window_options(title: impl Into<SharedString>, bounds: WindowBounds) -> WindowOptions {
    WindowOptions {
        window_min_size: Some(main_window_min_size()),
        window_bounds: Some(at_least_minimum(bounds)),
        window_background: system_backdrop().window,
        ..window_options(title)
    }
}

#[derive(IntoElement)]
pub struct NavoTitleBar {
    title: SharedString,
    height: Option<Pixels>,
    header: Vec<AnyElement>,
    inline_header: Option<AnyElement>,
    /// Content right after the brand; the first header item then centres between it and the
    /// trailing controls.
    leading: Option<AnyElement>,
    header_inset: Pixels,
    trailing: Vec<AnyElement>,
    is_on_mica: bool,
    textured_chrome: bool,
    on_close: Option<WindowHandler>,
    on_minimize: Option<(SharedString, WindowHandler)>,
    app_button: Option<(bool, AppButtonHandler)>,
    /// The mark left of the title; `None` draws Navo's own logo.
    mark: Option<BrandMark>,
    /// Whether the chevron that hints the title opens the app menu is drawn; Navo draws it.
    menu_arrow: bool,
}

impl NavoTitleBar {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            height: None,
            header: Vec::new(),
            inline_header: None,
            leading: None,
            header_inset: px(CENTRE_INSET),
            trailing: Vec::new(),
            is_on_mica: false,
            textured_chrome: false,
            on_close: None,
            on_minimize: None,
            app_button: None,
            mark: None,
            menu_arrow: true,
        }
    }

    /// Override the title bar height; defaults to `Theme::spacing.header_height`.
    #[must_use]
    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    pub fn header(mut self, content: impl IntoElement) -> Self {
        self.header.push(content.into_any_element());
        self
    }

    /// Render `content` as an in-flow flex child between the brand mark and trailing controls.
    #[must_use]
    pub fn inline_header(mut self, content: impl IntoElement) -> Self {
        self.inline_header = Some(content.into_any_element());
        self
    }

    /// Render `content` after the brand (Navo's workspace pills). The first header item stays
    /// centred on the window while both sides fit; a wider side pushes it, never overlaps it.
    #[must_use]
    pub fn leading(mut self, content: impl IntoElement) -> Self {
        self.leading = Some(content.into_any_element());
        self
    }

    pub fn header_inset(mut self, inset: Pixels) -> Self {
        self.header_inset = inset;
        self
    }

    #[must_use]
    pub fn trailing(mut self, content: impl IntoElement) -> Self {
        self.trailing.push(content.into_any_element());
        self
    }

    #[must_use]
    pub fn on_mica(mut self) -> Self {
        self.is_on_mica = true;
        self
    }

    /// Opt in to painting the active chrome texture strip behind the title bar.
    /// Shared callers default to `false` so secondary windows and Sidewise stay flat.
    #[must_use]
    pub fn textured_chrome(mut self, enabled: bool) -> Self {
        self.textured_chrome = enabled;
        self
    }

    pub fn app_button(
        mut self,
        is_open: bool,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.app_button = Some((is_open, Rc::new(handler)));
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }

    /// Draw Navo's own minimise button left of the stock window controls; `label` is its
    /// tooltip and accessibility label.
    pub fn on_minimize(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_minimize = Some((label.into(), Rc::new(handler)));
        self
    }

    /// Draw `mark` left of the title instead of Navo's own logo; the caller holds both scale bands.
    #[must_use]
    pub fn mark(mut self, mark: BrandMark) -> Self {
        self.mark = Some(mark);
        self
    }

    /// Show (`true`, Navo's own bar) or hide the chevron that hints the title opens the app menu.
    #[must_use]
    pub fn menu_arrow(mut self, shown: bool) -> Self {
        self.menu_arrow = shown;
        self
    }
}

const CENTRE_INSET: f32 = 180.;
/// The width of one of gpui-component's caption buttons, which follow the bar's content.
const CAPTION_WIDTH: f32 = 34.;

/// How much width the caption buttons take, mirroring gpui-component's own choice of which
/// ones it draws.
fn caption_width(window: &Window) -> Pixels {
    if cfg!(target_os = "macos") {
        return px(0.);
    }
    if cfg!(target_os = "linux")
        && !matches!(window.window_decorations(), Decorations::Client { .. })
    {
        return px(0.);
    }
    let supported = window.window_controls();
    let count = 1 + u8::from(supported.minimize) + u8::from(supported.maximize);
    px(CAPTION_WIDTH * f32::from(count))
}

/// The brand, the leading content, the centre and the trailing controls in one row that may
/// shrink below its content, so a short window squeezes the centre and never the caption buttons.
fn row(columns: impl IntoIterator<Item = AnyElement>) -> impl IntoElement {
    // A zero width that grows: the component's bar never shrinks below its children's content,
    // so the row must not count its content towards that.
    div()
        .flex()
        .flex_grow(1.)
        .w_0()
        .h_full()
        .overflow_hidden()
        .items_center()
        .children(columns)
}

/// The brand and the leading content. Its basis carries the caption buttons' width, so both
/// sides of the centre end up equal on the whole window, not just on the bar.
fn start_column(
    brand: impl IntoElement,
    leading: AnyElement,
    captions: Pixels,
) -> impl IntoElement {
    div()
        .flex()
        .flex_grow(1.)
        .flex_basis(captions)
        .items_center()
        .child(brand)
        .child(held(leading))
}

fn middle_column(item: AnyElement) -> impl IntoElement {
    div()
        .id("title-bar-header")
        .test_support()
        .flex()
        .min_w_0()
        .overflow_hidden()
        .child(held(item))
}

fn end_column(t: &Theme, items: impl Iterator<Item = AnyElement>) -> impl IntoElement {
    div()
        .flex()
        .flex_grow(1.)
        .flex_basis(px(0.))
        .justify_end()
        .items_center()
        .gap(t.spacing.xxs)
        // The same as the bar's left padding, so the search stays centred.
        .mr(t.spacing.md)
        .flex_shrink_0()
        .children(items.map(held))
}

fn held(item: AnyElement) -> impl IntoElement {
    div().flex().min_w_0().occlude().child(item)
}

fn held_fixed(item: AnyElement) -> impl IntoElement {
    div().flex().flex_none().occlude().child(item)
}

/// Wraps inline title-bar content in one shrinking row (`w_0 + flex_grow(1)`) so `gpui-component`'s
/// `flex_shrink_0` `TitleBar` never pushes trailing or caption buttons off narrow windows.
fn shrinking_row() -> gpui_kit::Div {
    div()
        .flex()
        .flex_grow(1.)
        .w_0()
        .h_full()
        .overflow_hidden()
        .items_center()
}

fn centre_area(t: &Theme, item: AnyElement, inset: Pixels) -> impl IntoElement {
    div()
        .id("title-bar-header")
        .test_support()
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .flex()
        .items_center()
        .justify_center()
        .px(inset)
        .gap(t.spacing.md)
        .child(held(item))
}

fn inline_header_area(t: &Theme, item: AnyElement) -> impl IntoElement {
    div()
        .id("title-bar-header")
        .test_support()
        .flex()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .items_center()
        .mx(t.spacing.sm)
        .child(item)
}

fn header_area(
    t: &Theme,
    items: impl Iterator<Item = AnyElement>,
    expand: bool,
) -> impl IntoElement {
    let trailing_gap = if expand { t.spacing.md } else { t.spacing.xs };
    div()
        .flex()
        .when(expand, |area| area.flex_1().min_w_0())
        .when(!expand, Styled::flex_none)
        .justify_end()
        .items_center()
        .gap(t.spacing.md)
        .mr(trailing_gap)
        .children(items.map(held))
}

fn minimize_button(label: SharedString, handler: WindowHandler) -> AnyElement {
    IconButton::new("title-bar-minimize", IconName::WindowMinimize, label)
        .on_click(move |_, window, cx| handler(window, cx))
        .into_any_element()
}

fn title_bar_texture(window: &Window, cx: &mut App) -> Option<AnyElement> {
    let base_fill = tokens::current(cx).colors.background;
    let radii = gpui_kit::component::window_corner_radii(window, cx);
    let corners = Corners {
        top_left: radii.top_left,
        top_right: radii.top_right,
        bottom_left: px(0.),
        bottom_right: px(0.),
    };
    crate::chrome_texture::chrome_layer(
        crate::chrome_texture::ChromeLayerSpec {
            surface: crate::chrome_texture::ChromeSurface::TitleBar,
            base_fill,
            corners,
        },
        window,
        cx,
    )
}

impl RenderOnce for NavoTitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let texture = self
            .textured_chrome
            .then(|| title_bar_texture(window, cx))
            .flatten();
        let has_texture = texture.is_some();
        let t = tokens::current(cx);
        let has_inline = self.inline_header.is_some();
        let mut items = self.header.into_iter();
        let centre = (!has_inline).then(|| items.next()).flatten();
        let brand = brand::brand(
            t,
            brand::Brand {
                title: self.title,
                mark: self.mark,
                menu_arrow: self.menu_arrow,
            },
            window.scale_factor(),
            self.app_button,
        );
        let bar = TitleBar::new()
            .h(self.height.unwrap_or(t.spacing.header_height))
            .pl(t.spacing.md)
            .bg(t.colors.background)
            .border_color(t.colors.line)
            .text_color(t.colors.text)
            .font_family(t.typography.ui_font.clone())
            .text_size(t.typography.body)
            .when(self.is_on_mica, |bar| {
                bar.bg(transparent_black())
                    .border_color(transparent_black())
            })
            .when(has_texture, |bar| bar.bg(transparent_black()))
            .relative();
        let trailing = items.chain(self.trailing);
        let bar = match (self.leading, self.inline_header) {
            (Some(leading), _) => {
                let start = start_column(brand, leading, caption_width(window));
                let columns = [
                    Some(start.into_any_element()),
                    centre.map(|item| middle_column(item).into_any_element()),
                    Some(end_column(t, trailing).into_any_element()),
                ];
                bar.child(row(columns.into_iter().flatten()))
                    .when_some(self.on_minimize, |bar, (label, handler)| {
                        bar.child(held(minimize_button(label, handler)))
                    })
            }
            (None, Some(inline)) => bar.child(
                shrinking_row()
                    .child(brand)
                    .child(inline_header_area(t, inline))
                    .child(header_area(t, trailing, false))
                    .when_some(self.on_minimize, |row, (label, handler)| {
                        row.child(held_fixed(minimize_button(label, handler)))
                    }),
            ),
            (None, None) => bar
                .child(brand)
                .children(centre.map(|item| centre_area(t, item, self.header_inset)))
                .child(header_area(t, trailing, true))
                .when_some(self.on_minimize, |bar, (label, handler)| {
                    bar.child(held(minimize_button(label, handler)))
                }),
        };
        let bar = bar.when_some(self.on_close, |bar, handler| {
            bar.on_close_window(move |_, window, cx| {
                handler(window, cx);
            })
        });
        match texture {
            Some(layer) => div()
                .relative()
                .flex_shrink_0()
                .child(layer)
                .child(bar)
                .into_any_element(),
            None => bar.into_any_element(),
        }
    }
}
