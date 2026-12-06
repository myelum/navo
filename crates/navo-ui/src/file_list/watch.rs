use std::rc::Rc;

use gpui_kit::{App, Bounds, Entity, Pixels, ScrollDelta, ScrollEvent, Window, px};
use navo_core::Command;

use super::{KnownWidth, ListContext, ListState, PageRowsHandler, lift, row_index, row_number};
use crate::primitives::ListScroll;

pub(super) struct Followed {
    pub scroll: ListScroll,
    pub offset_y: Pixels,
    pub followed: bool,
}

fn max_scroll_y(state: &ListState, len: usize, row_height: Pixels) -> Pixels {
    let viewport = state
        .list_bounds
        .map(|bounds| bounds.size.height)
        .unwrap_or_else(|| state.scroll.viewport_height());
    let content = row_height * len as f32;
    (content - viewport).max(px(0.))
}

fn clamped_offset_y(
    state: &ListState,
    (target, len): (usize, usize),
    row_height: Pixels,
) -> Pixels {
    let max_scroll = max_scroll_y(state, len, row_height);
    -(row_height * target as f32).min(max_scroll)
}

pub(super) fn follow_scroll(
    state: &Entity<ListState>,
    (wanted, len): (u64, usize),
    row_height: Pixels,
    cx: &mut App,
) -> Followed {
    state.update(cx, |state, _| {
        let key = (wanted, len, row_height);
        let mut offset_y = state.scroll.offset_y();
        let mut followed = false;
        if len > 0 && state.followed_scroll != Some(key) {
            state.followed_scroll = Some(key);
            if row_number(state.scroll.top_row(row_height)) != wanted {
                let target = row_index(wanted);
                state.scroll.scroll_to_top(target);
                offset_y = clamped_offset_y(state, (target, len), row_height);
                followed = true;
            }
        }
        Followed {
            scroll: state.scroll.clone(),
            offset_y,
            followed,
        }
    })
}

pub(super) struct Watch {
    pub state: Entity<ListState>,
    pub row_height: Pixels,
}

fn shown_top(state: &ListState, len: usize, row_height: Pixels) -> u64 {
    let page = state.page_rows.map_or(1, row_index).max(1);
    let last_top = len.saturating_sub(page);
    row_number(state.scroll.top_row(row_height).min(last_top))
}

fn wheel_delta_y(event: &ScrollEvent, row_height: Pixels) -> f32 {
    match event.delta {
        ScrollDelta::Lines(delta) => delta.y * f32::from(row_height),
        ScrollDelta::Pixels(delta) => f32::from(delta.y),
    }
}

/// Releases any active selection-bar lift when the user wheels vertically, folding its offset
/// into the scroll position so scrolling never jumps or fights the wheel.
fn absorb_foot_lift(state: &mut ListState, len: usize, row_height: Pixels, delta_y: f32) -> bool {
    if delta_y == 0. {
        return false;
    }
    let foot = state.foot_lift;
    if foot <= px(0.) {
        state.foot_suppressed = true;
        return false;
    }
    let max_scroll = max_scroll_y(state, len, row_height);
    if delta_y < 0. && state.last_offset_y <= -max_scroll + px(0.5) {
        return false;
    }
    let next_y = if delta_y > 0. && state.last_offset_y >= px(-0.5) {
        (-foot + px(delta_y)).clamp(-max_scroll, px(0.))
    } else {
        (state.scroll.offset_y() - foot).clamp(-max_scroll, px(0.))
    };
    state.scroll.set_offset_y(next_y);
    state.foot_lift = px(0.);
    state.foot_suppressed = true;
    true
}

pub(super) fn report_scroll(
    ctx: &Rc<ListContext>,
    watch: Watch,
) -> impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static {
    let ctx = ctx.clone();
    move |event, window, cx| {
        let known = ctx.props.view.scroll;
        let len = ctx.props.rows.len();
        let delta_y = wheel_delta_y(event, watch.row_height);
        let (top, absorbed) = watch.state.update(cx, |state, _| {
            let absorbed = absorb_foot_lift(state, len, watch.row_height, delta_y);
            let top = shown_top(state, len, watch.row_height);
            state.synced_top = Some((known, top));
            (top, absorbed)
        });
        if top != known {
            ctx.send(Command::PaneScroll { to: top }, window, cx);
        } else if absorbed {
            window.refresh();
        }
    }
}

fn sync_top(ctx: &Rc<ListContext>, watch: &Watch, window: &mut Window, cx: &mut App) {
    let props = &ctx.props;
    if !props.is_active || props.rows.is_empty() {
        return;
    }
    let known = props.view.scroll;
    let top = watch.state.update(cx, |state, _| {
        state.page_rows?;
        let top = shown_top(state, props.rows.len(), watch.row_height);
        let pair = Some((known, top));
        let is_past_end = known > top && state.scroll.is_at_bottom();
        let is_new = top != known && !is_past_end && state.synced_top != pair;
        state.synced_top = pair;
        is_new.then_some(top)
    });
    if let Some(top) = top {
        let ctx = ctx.clone();
        window.defer(cx, move |window, cx| {
            ctx.send(Command::PaneScroll { to: top }, window, cx);
        });
    }
}

pub(super) fn report_page_rows(
    (ctx, handler, known_width): (Rc<ListContext>, Option<PageRowsHandler>, Option<KnownWidth>),
    watch: Watch,
) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
    move |bounds, window, cx| {
        let Some(list) = bounds.first() else {
            return;
        };
        let rows = (list.size.height / watch.row_height).floor();
        let rows = if rows.is_finite() && rows > 0. {
            rows as u64
        } else {
            0
        };
        let is_new = watch.state.update(cx, |state, cx| {
            let is_new = state.page_rows != Some(rows);
            state.page_rows = Some(rows);
            let was = state.list_bounds.map(|bounds| bounds.size.width);
            state.list_bounds = Some(lift::unshifted(*list, state.lift));
            if let Some(known) = &known_width {
                known.set(Some(list.size.width));
            }
            if was != Some(list.size.width) {
                cx.notify();
            }
            is_new
        });
        if let (true, Some(handler)) = (is_new, handler.clone()) {
            window.defer(cx, move |window, cx| handler(&rows, window, cx));
        }
        sync_top(&ctx, &watch, window, cx);
    }
}
