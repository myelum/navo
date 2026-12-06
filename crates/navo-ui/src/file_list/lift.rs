//! Lifts the rows above the modifier-hint drawer or a bar over the list's foot, and holds that
//! offset while the button that started a press is down, so the press and its release always
//! land on the same row.

use std::rc::Rc;

use gpui_kit::{
    App, Bounds, DispatchPhase, Entity, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Styled, Window, canvas, div, point, px,
};

use super::{FileList, ListContext, ListState, watch};
use crate::modifier_hints::{Cover, rows_to_lift};

impl FileList {
    #[must_use]
    pub fn lift_above(mut self, cover: Option<Cover>) -> Self {
        self.cover = cover;
        self
    }

    /// Keeps the cursor above something that covers the last `height` of the list.
    #[must_use]
    pub fn covered_bottom(mut self, height: Option<Pixels>) -> Self {
        self.covered_bottom = height;
        self
    }
}

/// Returns the lift in pixels for the cursor row under `cover` or the covered foot; the last
/// lift while a button is held. An inactive window lets a held lift go, since its release may
/// never arrive.
pub(super) fn lift_for(
    state: &Entity<ListState>,
    (cursor, len, cover, foot): (u64, usize, Option<Cover>, Option<Pixels>),
    (row_height, effective_y, did_follow): (Pixels, Pixels, bool),
    (window, cx): (&Window, &mut App),
) -> Pixels {
    let is_held = state.read(cx).lift_held.is_some();
    if is_held && window.is_window_active() {
        return state.read(cx).lift;
    }
    state.update(cx, |state, _| {
        if is_held {
            state.lift_held = None;
        }
        if state.list_bounds.is_none() {
            state.last_offset_y = effective_y;
            state.lift = px(0.);
            state.foot_lift = px(0.);
            return px(0.);
        }
        let cursor_or_bar_changed =
            state.last_cursor != Some(cursor) || (foot.is_some() && !state.had_foot) || did_follow;
        if cursor_or_bar_changed {
            state.foot_suppressed = false;
        } else if (effective_y - state.last_offset_y).abs() > px(0.5) {
            state.foot_suppressed = true;
            state.foot_lift = px(0.);
        }
        state.last_cursor = Some(cursor);
        state.had_foot = foot.is_some();
        state.last_offset_y = effective_y;
        let cover_lift = lift_under(state, (cursor, cover), (row_height, effective_y));
        let foot_lift = if !state.foot_suppressed {
            let foot_cover = foot.and_then(|height| {
                state.list_bounds.map(|list| Cover {
                    top: list.bottom() - height,
                    gap: px(0.),
                })
            });
            lift_under(state, (cursor, foot_cover), (row_height, effective_y))
        } else {
            let max_scroll = watch::max_scroll_y(state, len, row_height);
            let max_foot = watch::max_foot_scroll(state, len, row_height, foot);
            if max_foot > px(0.) && effective_y <= -max_scroll + px(0.5) {
                state.foot_lift.clamp(px(0.), max_foot)
            } else {
                px(0.)
            }
        };
        let lift = cover_lift.max(foot_lift);
        state.lift = lift;
        state.foot_lift = (lift - cover_lift).max(px(0.));
        lift
    })
}

fn lift_under(
    state: &ListState,
    (cursor, cover): (u64, Option<Cover>),
    (row_height, effective_y): (Pixels, Pixels),
) -> Pixels {
    let (Some(list), Some(cover)) = (state.list_bounds, cover) else {
        return px(0.);
    };
    if row_height <= px(0.) {
        return px(0.);
    }
    let row_top = list.origin.y + effective_y + row_height * cursor as f32;
    let bottom = row_top + row_height;
    if bottom <= list.origin.y || row_top >= list.bottom() {
        return px(0.);
    }
    let above = ((row_top - list.origin.y) / row_height).floor().max(0.) as usize;
    let max_rows = rows_to_lift(list.bottom() + row_height, cover, row_height);
    let rows = rows_to_lift(bottom, cover, row_height)
        .min(above)
        .min(max_rows);
    row_height * rows as f32
}

pub(super) fn lifted(list: impl IntoElement, lift: Pixels) -> impl IntoElement {
    div()
        .relative()
        .top(-lift)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .size_full()
        .child(list)
}

pub(super) fn unshifted(bounds: Bounds<Pixels>, lift: Pixels) -> Bounds<Pixels> {
    Bounds {
        origin: point(bounds.origin.x, bounds.origin.y + lift),
        size: bounds.size,
    }
}

/// Holds the lift for `button` unless another button already holds it.
fn hold_lift(ctx: &ListContext, button: MouseButton, cx: &mut App) {
    ctx.state.update(cx, |state, _| {
        state.lift_held.get_or_insert(button);
    });
}

/// Lets the lift go when `button` holds it, or for any button when `button` is `None`;
/// redraws once it is let go.
fn release_lift(ctx: &ListContext, button: Option<MouseButton>, window: &mut Window, cx: &mut App) {
    let was_held = ctx.state.update(cx, |state, _| {
        if button.is_none() || state.lift_held == button {
            state.lift_held.take()
        } else {
            None
        }
    });
    if was_held.is_some() {
        window.refresh();
    }
}

/// Watches every button in the window: a press holds the lift, the release of the button
/// that started it or a move with no button held lets it go.
pub(super) fn hold(ctx: &Rc<ListContext>) -> impl IntoElement {
    let ctx = ctx.clone();
    canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            let (pressed, moved, released) = (ctx.clone(), ctx.clone(), ctx);
            window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    hold_lift(&pressed, event.button, cx);
                }
            });
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && event.pressed_button.is_none() {
                    release_lift(&moved, None, window, cx);
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    release_lift(&released, Some(event.button), window, cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}
