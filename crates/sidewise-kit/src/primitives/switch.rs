//! The face of an on/off switch: a pill track with a round knob, as settings and dialogs draw it.

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{Div, ParentElement, Styled, div, px};

use crate::tokens::Theme;

const TRACK: (f32, f32) = (34., 18.);
const KNOB: f32 = 10.;

/// The track with its knob left while off and right while on. It carries no role of its own:
/// the control around it says what it is.
pub fn switch_face(t: &Theme, is_on: bool) -> Div {
    let (track, edge, knob) = if is_on {
        (t.colors.accent, t.colors.accent, t.colors.background)
    } else {
        (t.surfaces.field, t.colors.faint, t.colors.muted)
    };
    let inset = (px(TRACK.1) - px(KNOB)) / 2. - px(1.);
    div()
        .relative()
        .flex_none()
        .w(px(TRACK.0))
        .h(px(TRACK.1))
        .rounded(t.radii.full)
        .border_1()
        .border_color(edge)
        .bg(track)
        .child(
            div()
                .absolute()
                .top(inset)
                .when(is_on, |knob| knob.right(inset))
                .when(!is_on, |knob| knob.left(inset))
                .size(px(KNOB))
                .rounded(t.radii.full)
                .bg(knob),
        )
}
