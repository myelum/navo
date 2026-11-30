use gpui_kit::base::TestSupportExt;
use gpui_kit::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::primitives::{IconName, Kbd, icon};
use crate::tokens;

const WIDTH: f32 = 330.;
const HEIGHT: f32 = 28.;

#[derive(IntoElement)]
pub struct HeaderSearch {
    placeholder: SharedString,
    keys: &'static str,
}

impl Default for HeaderSearch {
    fn default() -> Self {
        Self::new()
    }
}

impl HeaderSearch {
    pub fn new() -> Self {
        Self {
            placeholder: "Search or run a command".into(),
            keys: "ctrl-k",
        }
    }

    /// The caller's own (translated) placeholder.
    #[must_use]
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }
}

impl RenderOnce for HeaderSearch {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens::current(cx);
        let edge = t.colors.line;
        div()
            .id("title-bar-search")
            .aria_label(self.placeholder.clone())
            .test_support()
            .flex()
            .items_center()
            .gap(t.spacing.md)
            .w(px(WIDTH))
            .min_w_0()
            .flex_shrink(1.)
            .h(px(HEIGHT))
            .pl(t.spacing.lg)
            .pr(t.spacing.sm)
            .border_1()
            .border_color(t.colors.line.opacity(0.))
            .rounded(t.radii.lg)
            .bg(t.colors.surface)
            .text_size(t.typography.small)
            .text_color(t.colors.muted)
            .hover(move |style| style.border_color(edge))
            .child(icon(IconName::Search, t.spacing.icon, t.colors.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(self.placeholder),
            )
            .children(Kbd::new("title-bar-search-key", self.keys))
    }
}
