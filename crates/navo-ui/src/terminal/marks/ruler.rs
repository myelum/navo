//! 10 px scrollbar overview ruler: command ticks, failure ticks, find-hit ticks, viewport thumb,
//! and click-to-scroll for the built-in terminal drawer (NV13h, NV13i).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::{Bounds, MouseButton, Pixels, Role, canvas, relative};
use navo_term::{CommandBlock, CommandBlockState};

use crate::prelude::*;
use crate::tokens::{self, TerminalColors};

/// Maximum rendered ruler ticks so huge scrollbacks stay well within the 8 ms frame budget.
const MAX_RULER_TICKS: usize = 256;
const TICK_NORMAL_H: f32 = 2.0;
const TICK_FAIL_H: f32 = 4.0;

pub(crate) type LineHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Classification of one tick mark drawn on the 10 px scrollbar ruler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RulerTickKind {
    Command,
    /// A command whose exit status the shell did not report.
    Unknown,
    Failed,
    FindHit,
}

impl RulerTickKind {
    fn priority(self) -> u8 {
        match self {
            Self::Command | Self::Unknown => 1,
            Self::Failed => 2,
            Self::FindHit => 3,
        }
    }
}

/// One overview mark placed on the 10 px scrollbar ruler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RulerTick {
    pub kind: RulerTickKind,
    /// Retained position, `0` = oldest line.
    pub abs_line: usize,
}

/// Collects and buckets overview ruler ticks for commands, failures, and find matches, turning
/// their stable lines into retained positions by subtracting `origin`.
pub(crate) fn collect_ruler_ticks(
    blocks: &[CommandBlock],
    find_lines: &[usize],
    origin: usize,
    total_lines: usize,
) -> Vec<RulerTick> {
    let span = total_lines.max(1);
    let mut raw = Vec::new();
    for block in blocks {
        let kind = match block.state {
            CommandBlockState::IdlePrompt => continue,
            CommandBlockState::Failed(_) => RulerTickKind::Failed,
            CommandBlockState::Ok | CommandBlockState::Running => RulerTickKind::Command,
            CommandBlockState::Unknown => RulerTickKind::Unknown,
        };
        raw.push(RulerTick {
            kind,
            abs_line: block.prompt_line.saturating_sub(origin).min(span - 1),
        });
    }
    for &line in find_lines {
        raw.push(RulerTick {
            kind: RulerTickKind::FindHit,
            abs_line: line.saturating_sub(origin).min(span - 1),
        });
    }
    if raw.len() <= MAX_RULER_TICKS {
        return raw;
    }
    let mut buckets: Vec<Option<RulerTick>> = vec![None; MAX_RULER_TICKS];
    for tick in raw {
        let slot = (tick.abs_line * MAX_RULER_TICKS / span).min(MAX_RULER_TICKS - 1);
        let replace = buckets[slot].is_none_or(|prev| tick.kind.priority() >= prev.kind.priority());
        if replace {
            buckets[slot] = Some(tick);
        }
    }
    buckets.into_iter().flatten().collect()
}

/// Maps a pointer Y coordinate inside the ruler bounds to an absolute scrollback line.
pub(crate) fn ruler_y_to_line(y: Pixels, bounds: Bounds<Pixels>, total_lines: usize) -> usize {
    let height = f32::from(bounds.size.height);
    if height <= 0.0 || total_lines <= 1 {
        return 0;
    }
    let frac = (f32::from(y - bounds.origin.y) / height).clamp(0.0, 1.0);
    ((frac * (total_lines.saturating_sub(1) as f32)).round() as usize)
        .min(total_lines.saturating_sub(1))
}

/// Inputs for rendering the 10 px scrollbar overview ruler.
pub(crate) struct RulerModel<'a> {
    pub ticks: &'a [RulerTick],
    pub total_lines: usize,
    pub screen_lines: usize,
    pub top_abs: usize,
    pub bottom_radius: Pixels,
    pub colors: TerminalColors,
    pub paint_bg: bool,
    pub bounds_slot: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// Renders the 10 px scrollbar ruler with viewport thumb, clickable ticks, and track jump.
pub(crate) fn render_ruler(model: RulerModel<'_>, on_jump: LineHandler, cx: &App) -> AnyElement {
    let t = tokens::current(cx);
    let colors = &model.colors;
    let span = model.total_lines.max(1);
    let top_frac = (model.top_abs as f32 / span as f32).clamp(0.0, 1.0);
    let height_frac = ((model.screen_lines.max(1) as f32) / span as f32).clamp(0.04, 1.0);
    let bounds_track = Rc::clone(&model.bounds_slot);
    let bounds_click = Rc::clone(&model.bounds_slot);
    let jump_track = Rc::clone(&on_jump);
    let total_lines = model.total_lines;

    let labels = TickLabels::resolve();
    let tick_elements: Vec<AnyElement> = model
        .ticks
        .iter()
        .enumerate()
        .map(|(idx, &tick)| ruler_tick(idx, tick, span, Rc::clone(&on_jump), (&labels, colors)))
        .collect();

    div()
        .id("terminal-ruler")
        .test_support()
        .aria_label(navo_l10n::tr("terminal-ruler-label"))
        .relative()
        .flex_none()
        .w(px(tokens::RULER))
        .h_full()
        .when(model.paint_bg, |el| el.bg(colors.background))
        .border_l_1()
        .border_color(colors.muted.opacity(0.25))
        .rounded_br(model.bottom_radius)
        .overflow_hidden()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            cx.stop_propagation();
            if let Some(bounds) = bounds_click.get() {
                let target = ruler_y_to_line(event.position.y, bounds, total_lines);
                jump_track(target, window, cx);
            }
        })
        .child(
            canvas(
                move |bounds, _, _| bounds_track.set(Some(bounds)),
                |_, (), _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .left(px(1.0))
                .right(px(1.0))
                .top(relative(top_frac))
                .h(relative(height_frac))
                .rounded(t.radii.xs)
                .bg(colors.muted.opacity(0.22)),
        )
        .children(tick_elements)
        .into_any_element()
}

/// Tick names, looked up once per frame rather than once per tick.
struct TickLabels {
    command: SharedString,
    failed: SharedString,
    find: SharedString,
}

impl TickLabels {
    fn resolve() -> Self {
        Self {
            command: navo_l10n::tr("terminal-ruler-tick-command").into(),
            failed: navo_l10n::tr("terminal-ruler-tick-failed").into(),
            find: navo_l10n::tr("terminal-ruler-tick-find").into(),
        }
    }
}

fn ruler_tick(
    index: usize,
    tick: RulerTick,
    span: usize,
    on_jump: LineHandler,
    (labels, colors): (&TickLabels, &TerminalColors),
) -> AnyElement {
    let frac = (tick.abs_line as f32 / span as f32).clamp(0.0, 0.98);
    let (color, height, left_inset, label) = match tick.kind {
        RulerTickKind::Command => (colors.mark_ok, TICK_NORMAL_H, 2.0, &labels.command),
        RulerTickKind::Unknown => (colors.mark_run, TICK_NORMAL_H, 2.0, &labels.command),
        RulerTickKind::Failed => (colors.mark_fail, TICK_FAIL_H, 2.0, &labels.failed),
        RulerTickKind::FindHit => (colors.find_current, TICK_NORMAL_H, 4.0, &labels.find),
    };
    let line = tick.abs_line;
    div()
        .id(("terminal-ruler-tick", index))
        .role(Role::Button)
        .aria_label(label.clone())
        .test_support()
        .absolute()
        .left(px(left_inset))
        .right(px(2.0))
        .top(relative(frac))
        .h(px(height))
        .rounded(px(1.0))
        .bg(color)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            on_jump(line, window, cx);
        })
        .into_any_element()
}
