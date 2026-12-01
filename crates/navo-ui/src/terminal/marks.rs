//! Command-block projection, 22 px gutter marks, block action overlays, 10 px scrollbar ruler,
//! and calm status toast for the built-in terminal drawer (NV13h).

mod ruler;

use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::{Animation, AnimationExt as _, MouseButton, Pixels, Role};
use navo_term::{CommandBlock, CommandBlockState};

use super::grid::{BlockKind, RowBlock};
use crate::prelude::*;
use crate::primitives::{IconName, Tooltip, icon};
use crate::tokens::{self, TerminalColors, Theme};

pub(crate) use ruler::{RulerModel, RulerTick, collect_ruler_ticks, render_ruler};

const OK_DOT_SIZE: f32 = 6.0;
const RUNNING_RING_SIZE: f32 = 8.0;
const MARK_ICON_SIZE: f32 = 10.0;
const ACTION_ICON_SIZE: f32 = 12.0;
const ACTION_HEIGHT: f32 = 20.0;
const EXIT_CHIP_HEIGHT: f32 = 18.0;
const TOAST_HEIGHT: f32 = 30.0;

pub(crate) type BlockHandler = Rc<dyn Fn(u64, &mut Window, &mut App)>;

/// Direction when stepping between command blocks (`Ctrl+Up` / `Ctrl+Down`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockStep {
    Previous,
    Next,
}

/// Viewport parameters used to project stable-line command blocks into visible rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ViewportProjection {
    /// Stable line shown in the first viewport row.
    pub top_line: usize,
    pub screen_lines: usize,
    /// Stable line of the cursor.
    pub cursor_line: usize,
    pub current_id: Option<u64>,
    pub hovered_id: Option<u64>,
}

/// One command block clipped to the currently visible viewport rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VisibleBlock {
    pub id: u64,
    pub start_row: u16,
    pub end_row: u16,
    pub prompt_visible_row: Option<u16>,
    pub state: CommandBlockState,
    pub current: bool,
    pub hovered: bool,
}

impl VisibleBlock {
    fn is_command(self) -> bool {
        !matches!(self.state, CommandBlockState::IdlePrompt)
    }
}

/// Projects absolute-line `blocks` into only the blocks intersecting the visible viewport
/// (`O(log B + visible)`).
pub(crate) fn project_visible_blocks(
    blocks: &[CommandBlock],
    params: ViewportProjection,
) -> Vec<VisibleBlock> {
    if blocks.is_empty() || params.screen_lines == 0 {
        return Vec::new();
    }
    let top_abs = params.top_line;
    let bottom_abs = top_abs.saturating_add(params.screen_lines);
    let first = blocks
        .partition_point(|b| b.prompt_line < top_abs)
        .saturating_sub(1);
    let mut out = Vec::new();
    for block in blocks.get(first..).unwrap_or_default() {
        if block.prompt_line >= bottom_abs {
            break;
        }
        let end_inclusive = block.visual_end_line(params.cursor_line);
        if end_inclusive < top_abs {
            continue;
        }
        let vis_start = block.prompt_line.saturating_sub(top_abs);
        let vis_end = end_inclusive
            .saturating_sub(top_abs)
            .min(params.screen_lines.saturating_sub(1));
        let prompt_visible_row = (block.prompt_line >= top_abs && block.prompt_line < bottom_abs)
            .then(|| u16::try_from(block.prompt_line - top_abs).ok())
            .flatten();
        let (Ok(start_row), Ok(end_row)) = (u16::try_from(vis_start), u16::try_from(vis_end))
        else {
            continue;
        };
        out.push(VisibleBlock {
            id: block.id,
            start_row,
            end_row,
            prompt_visible_row,
            state: block.state,
            current: params.current_id == Some(block.id),
            hovered: params.hovered_id == Some(block.id),
        });
    }
    out
}

/// Converts visible command blocks into [`RowBlock`] bands for [`super::TerminalGrid`].
pub(crate) fn visible_to_row_blocks(visible: &[VisibleBlock]) -> Vec<RowBlock> {
    visible
        .iter()
        .filter_map(|block| {
            let kind = match block.state {
                CommandBlockState::IdlePrompt => return None,
                CommandBlockState::Ok | CommandBlockState::Unknown => BlockKind::Ok,
                CommandBlockState::Failed(_) => BlockKind::Failed,
                CommandBlockState::Running => BlockKind::Running,
            };
            Some(RowBlock {
                start_row: block.start_row,
                end_row: block.end_row,
                kind,
                current: block.current,
                hovered: block.hovered,
            })
        })
        .collect()
}

/// Steps the current block selection backward (`Ctrl+Up`) or forward (`Ctrl+Down`) among
/// executed/running command blocks (skipping idle prompts).
pub(crate) fn step_current_block(
    blocks: &[CommandBlock],
    current: Option<u64>,
    step: BlockStep,
) -> Option<u64> {
    let nav: Vec<u64> = blocks
        .iter()
        .filter(|b| b.is_command())
        .map(|b| b.id)
        .collect();
    if nav.is_empty() {
        return None;
    }
    match step {
        BlockStep::Previous => match current.and_then(|id| nav.iter().position(|&c| c == id)) {
            None => nav.last().copied(),
            Some(0) => Some(nav[0]),
            Some(pos) => Some(nav[pos - 1]),
        },
        BlockStep::Next => match current.and_then(|id| nav.iter().position(|&c| c == id)) {
            None => None,
            Some(pos) if pos + 1 < nav.len() => Some(nav[pos + 1]),
            Some(_) => None,
        },
    }
}

/// Finds the executed/running command block containing `abs_line` in `O(log B)`.
pub(crate) fn block_at_line(
    blocks: &[CommandBlock],
    abs_line: usize,
    cursor_line: usize,
) -> Option<u64> {
    let idx = blocks.partition_point(|b| b.prompt_line <= abs_line);
    let candidate = blocks.get(idx.checked_sub(1)?)?;
    if !candidate.is_command() {
        return None;
    }
    (abs_line <= candidate.visual_end_line(cursor_line)).then_some(candidate.id)
}

/// Inputs for rendering the 22 px command-mark gutter.
pub(crate) struct GutterModel<'a> {
    pub enabled: bool,
    pub blocks: &'a [VisibleBlock],
    pub cell_height: Pixels,
    pub padding: Pixels,
    pub bottom_radius: Pixels,
    pub colors: TerminalColors,
    pub paint_bg: bool,
}

/// Renders the 22 px command-mark gutter beside the terminal grid. Stays cleanly empty when
/// prompt marks are disabled or no OSC 133 marks have arrived.
pub(crate) fn render_gutter(
    model: GutterModel<'_>,
    on_select: BlockHandler,
    cx: &App,
) -> AnyElement {
    let t = tokens::current(cx);
    let mut marks = Vec::new();
    if model.enabled {
        for &block in model.blocks {
            if let Some(row) = block.prompt_visible_row {
                marks.push(gutter_mark(block, row, &model, Rc::clone(&on_select), t));
            }
        }
    }
    div()
        .id("terminal-gutter")
        .test_support()
        .aria_label(navo_l10n::tr("terminal-gutter-label"))
        .relative()
        .flex_none()
        .w(px(tokens::GUTTER))
        .h_full()
        .when(model.paint_bg, |el| el.bg(model.colors.background))
        .rounded_bl(model.bottom_radius)
        .overflow_hidden()
        .children(marks)
        .into_any_element()
}

fn gutter_mark(
    block: VisibleBlock,
    row: u16,
    model: &GutterModel<'_>,
    on_select: BlockHandler,
    t: &Theme,
) -> AnyElement {
    let colors = &model.colors;
    let top = model.padding + model.cell_height * f32::from(row);
    let (label, glyph): (SharedString, AnyElement) = match block.state {
        CommandBlockState::Ok => (
            navo_l10n::tr("terminal-mark-ok").into(),
            div()
                .w(px(OK_DOT_SIZE))
                .h(px(OK_DOT_SIZE))
                .rounded(t.radii.full)
                .bg(colors.mark_ok)
                .into_any_element(),
        ),
        CommandBlockState::Failed(code) => (
            navo_l10n::t!("terminal-mark-fail", code = code).into(),
            icon(IconName::X, px(MARK_ICON_SIZE), colors.mark_fail).into_any_element(),
        ),
        CommandBlockState::Running => (
            navo_l10n::tr("terminal-mark-running").into(),
            div()
                .w(px(RUNNING_RING_SIZE))
                .h(px(RUNNING_RING_SIZE))
                .rounded(t.radii.full)
                .border_2()
                .border_color(colors.mark_run)
                .into_any_element(),
        ),
        CommandBlockState::Unknown => (
            navo_l10n::tr("terminal-mark-unknown").into(),
            div()
                .w(px(OK_DOT_SIZE))
                .h(px(OK_DOT_SIZE))
                .rounded(t.radii.full)
                .border_1()
                .border_color(colors.muted)
                .into_any_element(),
        ),
        CommandBlockState::IdlePrompt => (
            navo_l10n::tr("terminal-mark-idle").into(),
            icon(IconName::ChevronRight, px(MARK_ICON_SIZE), colors.mark_run).into_any_element(),
        ),
    };
    let tip = label.clone();
    let id = block.id;
    let is_command = block.is_command();

    div()
        .id(("terminal-gutter-mark", id))
        .test_support()
        .aria_label(label)
        .absolute()
        .left_0()
        .top(top)
        .w(px(tokens::GUTTER))
        .h(model.cell_height)
        .flex()
        .items_center()
        .justify_center()
        .when(is_command, |d| {
            d.cursor_pointer().on_click(move |_, window, cx| {
                on_select(id, window, cx);
            })
        })
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(glyph)
        .into_any_element()
}

/// Inputs for rendering right-aligned block badges and hover/current action pills.
pub(crate) struct OverlayModel<'a> {
    pub enabled: bool,
    pub is_compact: bool,
    pub blocks: &'a [VisibleBlock],
    pub cell_height: Pixels,
    pub padding: Pixels,
    pub colors: TerminalColors,
}

/// Callbacks wired to block action buttons.
pub(crate) struct OverlayActions {
    pub on_copy_output: BlockHandler,
    pub on_copy_command: BlockHandler,
}

/// Renders right-aligned exit chips, running badges, and `Copy output` / `Copy command` pills.
pub(crate) fn render_block_overlays(
    model: OverlayModel<'_>,
    actions: OverlayActions,
    cx: &App,
) -> Vec<AnyElement> {
    if !model.enabled {
        return Vec::new();
    }
    let t = tokens::current(cx);
    let mut overlays = Vec::new();
    for &block in model.blocks {
        let Some(row) = block.prompt_visible_row else {
            continue;
        };
        let show_actions = block.is_command() && (block.current || block.hovered);
        let show_badge = matches!(
            block.state,
            CommandBlockState::Failed(_) | CommandBlockState::Running
        );
        if !show_actions && !show_badge {
            continue;
        }
        overlays.push(block_overlay_row(
            block,
            row,
            &model,
            &actions,
            show_actions,
            t,
        ));
    }
    overlays
}

fn block_overlay_row(
    block: VisibleBlock,
    row: u16,
    model: &OverlayModel<'_>,
    actions: &OverlayActions,
    show_actions: bool,
    t: &Theme,
) -> AnyElement {
    let top = model.padding + model.cell_height * f32::from(row);
    let colors = &model.colors;
    let badge = block_status_badge(block, colors, t);
    let mut row_div = div()
        .absolute()
        .top(top)
        .right(model.padding)
        .h(model.cell_height)
        .flex()
        .items_center()
        .gap(t.spacing.xs)
        .children(badge);

    if show_actions {
        let out_label: SharedString = if model.is_compact {
            navo_l10n::tr("terminal-block-copy-output-short").into()
        } else {
            navo_l10n::tr("terminal-block-copy-output").into()
        };
        let cmd_label: SharedString = if model.is_compact {
            navo_l10n::tr("terminal-block-copy-command-short").into()
        } else {
            navo_l10n::tr("terminal-block-copy-command").into()
        };
        row_div = row_div
            .child(block_action_button(
                ("terminal-block-copy-output", block.id),
                out_label,
                navo_l10n::tr("terminal-block-copy-output-tip").into(),
                block.id,
                Rc::clone(&actions.on_copy_output),
                (t, colors),
            ))
            .child(block_action_button(
                ("terminal-block-copy-command", block.id),
                cmd_label,
                navo_l10n::tr("terminal-block-copy-command-tip").into(),
                block.id,
                Rc::clone(&actions.on_copy_command),
                (t, colors),
            ));
    }
    row_div.into_any_element()
}

fn block_status_badge(
    block: VisibleBlock,
    colors: &TerminalColors,
    t: &Theme,
) -> Option<AnyElement> {
    let chip_bg = if block.current {
        colors.block_current
    } else if block.hovered {
        colors.block_hover
    } else {
        colors.background
    };
    match block.state {
        CommandBlockState::Failed(code) => {
            let text: SharedString = navo_l10n::t!("terminal-block-exit", code = code).into();
            Some(
                div()
                    .id(("terminal-block-exit", block.id))
                    .test_support()
                    .aria_label(text.clone())
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .h(px(EXIT_CHIP_HEIGHT))
                    .px(t.spacing.sm)
                    .rounded(t.radii.full)
                    .bg(chip_bg)
                    .border_1()
                    .border_color(colors.mark_fail)
                    .text_size(t.typography.small)
                    .text_color(colors.mark_fail)
                    .child(text)
                    .into_any_element(),
            )
        }
        CommandBlockState::Running => Some(
            div()
                .flex()
                .items_center()
                .h(px(EXIT_CHIP_HEIGHT))
                .px(t.spacing.xs)
                .bg(chip_bg)
                .text_size(t.typography.small)
                .text_color(colors.mark_run)
                .child(navo_l10n::tr("terminal-block-running"))
                .into_any_element(),
        ),
        CommandBlockState::Ok | CommandBlockState::Unknown | CommandBlockState::IdlePrompt => None,
    }
}

fn block_action_button(
    id: (&'static str, u64),
    label: SharedString,
    tip: SharedString,
    block_id: u64,
    on_click: BlockHandler,
    (t, colors): (&Theme, &TerminalColors),
) -> AnyElement {
    let accent = t.colors.accent;
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .test_support()
        .flex()
        .items_center()
        .gap(t.spacing.xs)
        .h(px(ACTION_HEIGHT))
        .px(t.spacing.sm)
        .rounded(t.radii.sm)
        .bg(colors.chrome)
        .border_1()
        .border_color(colors.muted.opacity(0.35))
        .text_size(t.typography.small)
        .text_color(colors.text)
        .cursor_pointer()
        .hover(move |style| style.border_color(accent))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            on_click(block_id, window, cx);
        })
        .child(icon(IconName::Copy, px(ACTION_ICON_SIZE), colors.muted))
        .child(label)
        .into_any_element()
}

/// Renders a calm floating status toast at the bottom center of the terminal drawer, fading in.
pub(crate) fn render_toast(message: SharedString, cx: &App) -> AnyElement {
    let t = tokens::current(cx);
    div()
        .id("terminal-toast")
        .role(Role::Status)
        .aria_label(message.clone())
        .test_support()
        .flex()
        .items_center()
        .gap(t.spacing.sm)
        .h(px(TOAST_HEIGHT))
        .px(t.spacing.lg)
        .rounded(t.radii.full)
        .bg(t.colors.surface)
        .border_1()
        .border_color(t.colors.line)
        .shadow(t.shadows.menu.clone())
        .text_size(t.typography.small)
        .text_color(t.colors.text)
        .child(icon(IconName::Check, px(ACTION_ICON_SIZE), t.colors.ok))
        .child(message)
        .with_animation(
            "terminal-toast-fade",
            Animation::new(t.motion.fade),
            |toast, delta| toast.opacity(delta),
        )
        .into_any_element()
}
