//! The bar that floats over the focused pane's list while items are marked: how much is marked
//! and the actions on it. Each button runs the command whose key it shows.

use gpui_kit::base::animation::ease_out_cubic;
use gpui_kit::base::{ObservedElement, TestSupportExt};
use gpui_kit::{
    Animation, AnimationExt, AnyElement, ClickEvent, Div, FontWeight, Role, SharedString, Stateful,
};
use navo_core::{Command, CursorMove, PaneId};
use navo_l10n::{t, tr};

use super::NavoWindow;
use crate::commands::{active, by_name};
use crate::format;
use crate::prelude::*;
use crate::primitives::{IconName, Kbd, Tooltip, icon};
use crate::status_bar::StatusBarProps;
use crate::tokens::{self, Theme};

const HEIGHT: f32 = 40.;
/// The space between the bar and the bottom of the list.
const GAP: f32 = 10.;
/// What the list keeps the cursor above while the bar shows.
pub(super) const COVERED: f32 = HEIGHT + GAP;
/// How far the bar rises as it appears. Zero leaves only the fade.
const RISE: f32 = 8.;
const BUTTON: f32 = 28.;
const GLYPH: f32 = 14.;
/// List widths below which first the keys, then the labels, give way.
const KEYS_FROM: f32 = 600.;
const LABELS_FROM: f32 = 420.;

/// How much each button of the bar shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Detail {
    Keys,
    Labels,
    Icons,
}

impl Detail {
    fn at(width: Option<Pixels>) -> Self {
        match width.map(f32::from) {
            Some(width) if width < LABELS_FROM => Self::Icons,
            Some(width) if width < KEYS_FROM => Self::Labels,
            _ => Self::Keys,
        }
    }
}

#[derive(Clone, Copy)]
enum Act {
    Copy,
    Move,
    Rename,
    Delete,
    Clear,
}

struct ActSpec {
    id: &'static str,
    glyph: IconName,
    label: &'static str,
    command: &'static str,
}

impl Act {
    const ALL: [Self; 5] = [
        Self::Copy,
        Self::Move,
        Self::Rename,
        Self::Delete,
        Self::Clear,
    ];

    /// Renaming several items opens the batch tool; one is renamed in place.
    fn spec(self, count: u64) -> ActSpec {
        let (id, glyph, label, command) = match self {
            Self::Copy => (
                "selection-copy",
                IconName::Copy,
                "selection-bar-copy",
                "files.copy",
            ),
            Self::Move => (
                "selection-move",
                IconName::ArrowRight,
                "selection-bar-move",
                "files.move",
            ),
            Self::Rename => (
                "selection-rename",
                IconName::Pencil,
                "selection-bar-rename",
                if count == 1 {
                    "files.rename"
                } else {
                    "files.multi_rename"
                },
            ),
            Self::Delete => (
                "selection-delete",
                IconName::Trash,
                "selection-bar-delete",
                "files.recycle",
            ),
            Self::Clear => (
                "selection-clear",
                IconName::X,
                "selection-bar-clear",
                "files.unmark_all",
            ),
        };
        ActSpec {
            id,
            glyph,
            label,
            command,
        }
    }
}

impl NavoWindow {
    /// The bar over `pane`'s list. `None` while nothing is marked there.
    pub(super) fn selection_bar(
        &self,
        pane: PaneId,
        (status, width): (&StatusBarProps, Option<Pixels>),
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if status.marked == 0 {
            return None;
        }
        let detail = Detail::at(width);
        let count = status.marked;
        let acts = Act::ALL.map(|act| self.act_button(pane, (act, count, detail), cx));
        let t = tokens::current(cx);
        let size = (detail != Detail::Icons && status.marked_bytes > 0)
            .then(|| format::size(status.marked_bytes));
        let bar = bar_face(t, pane)
            .child(
                div()
                    .mr(t.spacing.xs)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("selection-bar-count", count = count)),
            )
            .children(size.map(|size| {
                div()
                    .mr(t.spacing.sm)
                    .text_color(t.colors.muted)
                    .child(size)
            }))
            .children(acts);
        let host = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(GAP))
            .flex()
            .justify_center();
        Some(host.child(rise(t, pane, bar, cx)).into_any_element())
    }

    fn act_button(
        &self,
        pane: PaneId,
        (act, count, detail): (Act, u64, Detail),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let spec = act.spec(count);
        let command = spec.command;
        let keys: Option<SharedString> = active(cx)
            .keys_of(command)
            .next()
            .map(|k| k.to_owned().into());
        let full = by_name(command).map(|c| tr(c.label)).unwrap_or_default();
        let tip: SharedString = match active(cx).shown_in(command, "FileList") {
            Some(shown) => t!("selection-bar-tip", label = full.as_str(), keys = shown).into(),
            None => full.into(),
        };
        let run = cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
            this.run_selection_command(pane, command, window, cx);
        });
        let t = tokens::current(cx);
        let hover = t.colors.hover;
        let is_icon = matches!(act, Act::Clear) || detail == Detail::Icons;
        let button = div()
            .id((spec.id, pane.get()))
            .role(Role::Button)
            .aria_label(tr(spec.label))
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(t.spacing.sm)
            .h(px(BUTTON))
            .min_w(px(BUTTON))
            .rounded(t.radii.lg)
            .cursor_pointer()
            .when(matches!(act, Act::Delete), |b| b.text_color(t.colors.mark))
            .hover(move |style| style.bg(hover))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(run);
        if is_icon {
            let ink = if matches!(act, Act::Delete) {
                t.colors.mark
            } else {
                t.colors.muted
            };
            return button
                .child(icon(spec.glyph, px(GLYPH), ink))
                .into_any_element();
        }
        let key = keys
            .filter(|_| detail == Detail::Keys)
            .and_then(|keys| Kbd::new(("selection-key", pane.get()), &keys));
        button
            .px(t.spacing.md)
            .font_weight(FontWeight::MEDIUM)
            .child(tr(spec.label))
            .children(key)
            .into_any_element()
    }

    /// Runs `command` on `pane`'s list, as its key would.
    fn run_selection_command(
        &mut self,
        pane: PaneId,
        command: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_pane(pane);
        if command == "files.rename" {
            // Inline rename acts on the cursor, so the cursor goes to the marked item first.
            let row = self.browser.state().active_tab().selection().marked();
            if let Some(row) = row.first().copied() {
                let to = CursorMove::Row(row);
                self.apply(&Command::PaneCursorMove { to }, window, cx);
            }
        }
        self.focus_core_pane(window, cx);
        let action = by_name(command)
            .and_then(|spec| spec.action)
            .and_then(|name| cx.build_action(name, None).ok());
        if let Some(action) = action {
            window.dispatch_action(action, cx);
        }
        cx.notify();
    }
}

/// The floating surface; it keeps clicks and hovers off the rows under it.
fn bar_face(t: &Theme, pane: PaneId) -> ObservedElement<Stateful<Div>> {
    div()
        .id(("selection-bar", pane.get()))
        .role(Role::Toolbar)
        .aria_label(tr("selection-bar-label"))
        .test_support()
        .occlude()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.xxs)
        .h(px(HEIGHT))
        .pl(t.spacing.lg)
        .pr(t.spacing.sm)
        .rounded(t.radii.pane)
        .bg(t.surfaces.sheet)
        .border_1()
        .border_color(t.panes.line_strong)
        .shadow(t.shadows.menu.clone())
        .text_color(t.colors.text)
        .text_size(t.typography.small)
        .whitespace_nowrap()
}

/// The bar rises and fades in as it appears, unless motion is reduced.
fn rise(t: &Theme, pane: PaneId, bar: ObservedElement<Stateful<Div>>, cx: &App) -> AnyElement {
    if cx.reduce_motion() {
        return bar.into_any_element();
    }
    let enter = Animation::new(t.motion.rise).with_easing(ease_out_cubic);
    bar.with_animation(("selection-rise", pane.get()), enter, |bar, delta| {
        bar.relative().top(px(RISE * (1. - delta))).opacity(delta)
    })
    .into_any_element()
}
