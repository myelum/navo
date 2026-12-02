mod button;
mod drawer;
mod line;
mod stops;

#[cfg(test)]
mod tests;

use std::rc::Rc;

use gpui_kit::base::animation::ease_out_cubic;
use gpui_kit::{Animation, AnimationExt};
use navo_core::OpKind;

use crate::activity::{ActivityId, ActivityItem, ActivityKind};
use crate::prelude::*;
use crate::primitives::{IconName, icon};
use crate::tokens::Theme;

pub use drawer::ActivityDrawer;
pub use line::{ActivityStrip, ChipsShown};
pub use stops::{
    Act, Stop, acts_of, drawer_stops, line_stops, settle, shown_line_stops, step, step_item,
};

gpui_kit::actions!(
    activity_strip,
    [
        Previous,
        Next,
        PreviousItem,
        NextItem,
        PauseOrResume,
        Remove,
        Press,
        Leave
    ]
);

pub const STRIP: &str = "ActivityStrip";
pub const DRAWER: &str = "ActivityDrawer";

pub(crate) fn bind_keys(cx: &mut App) {
    crate::commands::bind_namespace(cx, "activity_strip");
}

pub type StopHandler = Rc<dyn Fn(Stop, &mut Window, &mut App)>;
pub type HoverHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

const FILL_ALPHA: f32 = 0.11;
const BADGE_SIZE: f32 = 22.;
const BADGE_ICON: f32 = 13.;
const BACKGROUND_KEYS: u64 = 1 << 62;

#[must_use]
pub fn key_of(id: ActivityId) -> u64 {
    match id {
        ActivityId::Job(id) => id,
        ActivityId::Background(id) => BACKGROUND_KEYS | id,
        ActivityId::Drag => u64::MAX,
    }
}

fn glyph(t: &Theme, item: &ActivityItem) -> (IconName, Hsla) {
    match (item.kind, item.op) {
        (ActivityKind::Failure, _) => (IconName::TriangleAlert, t.colors.warn),
        (ActivityKind::Done, _) => (IconName::CircleCheck, t.colors.ok),
        (ActivityKind::Drag, _) => (IconName::MousePointer, t.colors.accent_text),
        (ActivityKind::Background, _) => (IconName::LoaderCircle, t.colors.muted),
        (ActivityKind::Job, Some(OpKind::Move)) => (IconName::FolderInput, t.colors.accent_text),
        (ActivityKind::Job, Some(OpKind::Recycle | OpKind::Delete)) => {
            (IconName::Trash, t.colors.accent_text)
        }
        (ActivityKind::Job, _) => (IconName::Copy, t.colors.accent_text),
    }
}

fn badge(t: &Theme, item: &ActivityItem) -> impl IntoElement + Styled + use<> {
    let (name, color) = glyph(t, item);
    let fill = match item.kind {
        ActivityKind::Failure => t.colors.warn.opacity(FILL_ALPHA),
        ActivityKind::Done => t.colors.ok.opacity(FILL_ALPHA),
        ActivityKind::Job if !item.paused => t.colors.selection,
        ActivityKind::Job | ActivityKind::Drag | ActivityKind::Background => t.surfaces.field,
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(BADGE_SIZE))
        .rounded_full()
        .bg(fill)
        .child(icon(name, px(BADGE_ICON), color))
}

fn fill_color(t: &Theme, item: &ActivityItem) -> Hsla {
    if item.paused {
        t.colors.faint.opacity(FILL_ALPHA)
    } else {
        t.colors.selection
    }
}

fn fade_in<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
    t: &Theme,
) -> AnyElement {
    let enter = Animation::new(t.motion.fade).with_easing(ease_out_cubic);
    element
        .with_animation(id, enter, |element, delta| element.opacity(delta))
        .into_any_element()
}

fn fade_away<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
    t: &Theme,
) -> AnyElement {
    element
        .with_animation(id, Animation::new(t.motion.fade), |element, delta| {
            if delta >= 1. {
                element.invisible()
            } else {
                element.opacity(1. - delta)
            }
        })
        .into_any_element()
}
