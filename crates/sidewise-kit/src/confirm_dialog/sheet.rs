//! The dialog's sheet look: its floating surface, how it rises in, and where a copy or move goes.

use gpui_kit::base::TestSupportExt;
use gpui_kit::base::animation::ease_out_cubic;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Div, ElementId, InteractiveElement, IntoElement,
    ParentElement, Role, SharedString, StatefulInteractiveElement, Styled, div, px,
};

use super::{ConfirmDialog, LINE_CHARS, elide, label, spoken_label};
use crate::tokens::Theme;

const WIDTH: f32 = 520.;
const RADIUS: f32 = 14.;
/// How far the sheet rises as it appears.
const RISE: f32 = 8.;

/// Where a copy or move writes, with a short heading to show in place of the full question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    /// The visible heading; screen readers still hear the dialog's full title.
    pub heading: SharedString,
    pub label: SharedString,
    pub path: SharedString,
}

impl ConfirmDialog {
    /// Shows where the dialog writes below the summary, under `destination`'s heading.
    pub fn destination(mut self, destination: Destination) -> Self {
        self.destination = Some(destination);
        self
    }
}

/// The surface the dialog floats on.
pub(super) fn surface<E: Styled>(element: E, t: &Theme) -> E {
    element
        .w(px(WIDTH))
        .max_w_full()
        .p(t.spacing.xxl)
        .rounded(px(RADIUS))
        .border_1()
        .border_color(t.panes.line_strong)
        .bg(t.surfaces.sheet)
        .shadow(t.shadows.menu.clone())
}

/// The dialog rises and fades in as it appears, unless motion is reduced.
pub(super) fn rise<E>(t: &Theme, id: &ElementId, element: E, cx: &App) -> AnyElement
where
    E: IntoElement + Styled + 'static,
{
    if cx.reduce_motion() {
        return element.into_any_element();
    }
    let enter = Animation::new(t.motion.rise).with_easing(ease_out_cubic);
    let key = ElementId::NamedChild(id.clone().into(), "sheet-rise".into());
    element
        .with_animation(key, enter, |element, delta| {
            element
                .relative()
                .top(px(RISE * (1. - delta)))
                .opacity(delta)
        })
        .into_any_element()
}

/// "To" and the target folder, cut in the middle so both ends stay readable.
pub(super) fn destination_row(t: &Theme, destination: &Destination) -> Div {
    let shown = elide::middle(&destination.path, LINE_CHARS);
    div()
        .flex()
        .flex_col()
        .gap(t.spacing.xxs)
        .child(
            label("destination-label", destination.label.clone())
                .text_size(t.typography.small)
                .text_color(t.colors.muted),
        )
        .child(
            div()
                .id("destination")
                .role(Role::Group)
                .aria_label(destination.path.clone())
                .test_support()
                .px(t.spacing.md)
                .py(t.spacing.sm)
                .rounded(t.radii.lg)
                .border_1()
                .border_color(t.panes.line_strong)
                .font_family(t.typography.mono_font.clone())
                .text_size(t.typography.small)
                .child(spoken_label(
                    "destination-path",
                    shown.into(),
                    destination.path.clone(),
                )),
        )
}
