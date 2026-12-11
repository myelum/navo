use std::rc::Rc;

use gpui_kit::{App, Bounds, Entity, Pixels, ScrollEvent, Window, px};
use navo_core::Command;

use super::{KnownWidth, ListContext, ListState, PageRowsHandler, lift, row_index, row_number};
use crate::primitives::ListScroll;

pub(super) struct Followed {
    pub scroll: ListScroll,
    pub offset_y: Pixels,
    pub followed: bool,
}

fn viewport_height(state: &ListState) -> Pixels {
    state
        .list_bounds
        .map(|bounds| bounds.size.height)
        .unwrap_or_else(|| state.scroll.viewport_height())
}

pub(super) fn max_scroll_y(state: &ListState, len: usize, row_height: Pixels) -> Pixels {
    let viewport = viewport_height(state);
    let content = row_height * len as f32;
    (content - viewport).max(px(0.))
}

/// Extra scroll range beyond `max_scroll_y` needed so the last row clears a floating bottom bar
/// (`foot`), snapped to whole rows like cursor lift and capped so the last row stays visible in
/// small viewports.
pub(super) fn max_foot_scroll(
    state: &ListState,
    len: usize,
    row_height: Pixels,
    foot: Option<Pixels>,
) -> Pixels {
    let Some(foot) = foot.filter(|&height| height > px(0.)) else {
        return px(0.);
    };
    if len == 0 || row_height <= px(0.) {
        return px(0.);
    }
    let viewport = viewport_height(state);
    if viewport <= px(0.) {
        return px(0.);
    }
    let content = row_height * len as f32;
    let max_scroll = (content - viewport).max(px(0.));
    let raw_overlap = (content + foot - viewport).max(px(0.)) - max_scroll;
    if raw_overlap <= px(0.) {
        return px(0.);
    }
    let rows = (raw_overlap / row_height).ceil();
    let wanted = if rows.is_finite() && rows > 0. {
        row_height * rows
    } else {
        px(0.)
    };
    let keep_last_row_visible = (content - row_height - max_scroll).max(px(0.));
    wanted.min(keep_last_row_visible).max(px(0.))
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
    pub covered_bottom: Option<Pixels>,
}

fn shown_top(state: &ListState, len: usize, row_height: Pixels) -> u64 {
    let page = state.page_rows.map_or(1, row_index).max(1);
    let last_top = len.saturating_sub(page);
    row_number(state.scroll.top_row(row_height).min(last_top))
}

fn wheel_delta_y(event: &ScrollEvent, window: &Window) -> Pixels {
    let y = event.delta.pixel_delta(window.line_height()).y;
    if f32::from(y).is_finite() { y } else { px(0.) }
}

/// Applies vertical wheel input across the unified scroll + selection-bar foot range
/// `[0, max_scroll + max_foot]`, decomposing the result into `scroll.offset_y` (up to
/// `max_scroll`) and residual `foot_lift` so wheeling reaches the final rows above the bar
/// and small upward gestures from a lifted bottom move smoothly without jumping.
fn apply_wheel_with_foot(
    state: &mut ListState,
    len: usize,
    row_height: Pixels,
    foot: Option<Pixels>,
    delta_y: Pixels,
) -> bool {
    if delta_y == px(0.) {
        return false;
    }
    let old_foot = state.foot_lift.max(px(0.));
    let max_foot = max_foot_scroll(state, len, row_height, foot);
    if old_foot <= px(0.) && max_foot <= px(0.) {
        state.foot_suppressed = true;
        return false;
    }
    let max_scroll = max_scroll_y(state, len, row_height);
    let old_y = state.last_offset_y.clamp(-max_scroll, px(0.));
    let total_old = -old_y + old_foot;
    let total_max = max_scroll + max_foot.max(old_foot);
    let total_new = (total_old - delta_y).clamp(px(0.), total_max);
    let next_y = -total_new.min(max_scroll);
    let next_foot = (total_new - max_scroll).max(px(0.));
    let changed = (next_y - state.scroll.offset_y()).abs() > px(0.01)
        || (next_foot - old_foot).abs() > px(0.01)
        || !state.foot_suppressed;
    state.scroll.set_offset_y(next_y);
    state.last_offset_y = next_y;
    state.foot_lift = next_foot;
    state.foot_suppressed = true;
    changed
}

pub(super) fn report_scroll(
    ctx: &Rc<ListContext>,
    watch: Watch,
) -> impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static {
    let ctx = ctx.clone();
    move |event, window, cx| {
        let known = ctx.props.view.scroll;
        let len = ctx.props.rows.len();
        let delta_y = wheel_delta_y(event, window);
        let (top, absorbed) = watch.state.update(cx, |state, _| {
            let absorbed =
                apply_wheel_with_foot(state, len, watch.row_height, watch.covered_bottom, delta_y);
            let top = shown_top(state, len, watch.row_height);
            state.synced_top = Some((known, top));
            (top, absorbed)
        });
        if top != known {
            ctx.send(Command::PaneScroll { to: top }, window, cx);
        }
        if absorbed {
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
            if let Some(handler) = &ctx.on_scroll_sync {
                handler(&top, window, cx);
            } else {
                ctx.send(Command::PaneScroll { to: top }, window, cx);
            }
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
        let (is_new, refresh) = watch.state.update(cx, |state, cx| {
            let is_new = state.page_rows != Some(rows);
            state.page_rows = Some(rows);
            let was = state.list_bounds.map(|bounds| bounds.size);
            state.list_bounds = Some(lift::unshifted(*list, state.lift));
            if let Some(known) = &known_width {
                known.set(Some(list.size.width));
            }
            if was.map(|size| size.width) != Some(list.size.width) {
                cx.notify();
            }
            let height_changed = was.map(|size| size.height) != Some(list.size.height);
            let refresh = height_changed && (state.lift > px(0.) || state.had_foot);
            (is_new, refresh)
        });
        if refresh {
            window.refresh();
        }
        if let (true, Some(handler)) = (is_new, handler.clone()) {
            window.defer(cx, move |window, cx| handler(&rows, window, cx));
        }
        sync_top(&ctx, &watch, window, cx);
    }
}
