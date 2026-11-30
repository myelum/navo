//! The workspace pills in the title bar: one per workspace and "+" for a new one. A click on
//! another pill switches to it; a click on the current one, or a right click on any, opens the
//! workspace cards (rename, reorder, save, delete).

use gpui_kit::base::TestSupportExt;
use gpui_kit::{ClickEvent, FontWeight, MouseButton, MouseDownEvent, Role};
use navo_core::Command;
use navo_l10n::{t, tr};

use super::NavoWindow;
use crate::prelude::*;
use crate::primitives::{IconButton, IconName, Tooltip};
use crate::tokens;

const PILL_HEIGHT: f32 = 28.;
const PILL_MAX_WIDTH: f32 = 140.;
/// Below this window width only the current workspace keeps its pill.
const NARROW_WIDTH: f32 = 900.;

/// What one pill shows.
struct Pill {
    n: usize,
    total: usize,
    name: SharedString,
    is_active: bool,
}

/// The tooltip of a pill: what a click does, with the Alt+number key where there is one.
fn pill_tip(pill: &Pill, cx: &App) -> SharedString {
    if pill.is_active {
        return tr("title-workspace-cards-tip").into();
    }
    let keys = preview_command(pill.n)
        .and_then(|command| crate::commands::active(cx).shown_in(command, "FileList"));
    let name = pill.name.to_string();
    match keys {
        Some(keys) => t!("title-workspace-switch-tip", name = name, keys = keys).into(),
        None => t!("title-workspace-switch-tip-plain", name = name).into(),
    }
}

fn preview_command(n: usize) -> Option<&'static str> {
    const COMMANDS: [&str; 9] = [
        "workspace.preview_first",
        "workspace.preview_second",
        "workspace.preview_third",
        "workspace.preview_fourth",
        "workspace.preview_fifth",
        "workspace.preview_sixth",
        "workspace.preview_seventh",
        "workspace.preview_eighth",
        "workspace.preview_ninth",
    ];
    COMMANDS.get(n.checked_sub(1)?).copied()
}

impl NavoWindow {
    /// The pills of the focused window's workspaces and the "+" button.
    pub(super) fn title_workspaces(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.browser.state();
        let core = state.window(state.focused_window())?;
        let (active, total) = (core.active_workspace(), core.workspaces().len());
        let is_narrow = window.viewport_size().width < px(NARROW_WIDTH);
        let pills: Vec<Pill> = core
            .workspaces()
            .iter()
            .enumerate()
            .filter(|(index, _)| !is_narrow || *index == active)
            .map(|(index, workspace)| Pill {
                n: index + 1,
                total,
                name: workspace.name.clone().into(),
                is_active: index == active,
            })
            .collect();
        let pills: Vec<AnyElement> = pills
            .into_iter()
            .map(|pill| self.workspace_pill(pill, cx))
            .collect();
        let new = self.new_workspace_button(cx);
        let t = tokens::current(cx);
        Some(
            div()
                .id("title-workspaces")
                .role(Role::TabList)
                .aria_label(tr("title-workspaces"))
                .test_support()
                .flex()
                .items_center()
                .min_w_0()
                .gap(t.spacing.xxs)
                .ml(t.spacing.lg)
                .children(pills)
                .child(new)
                .into_any_element(),
        )
    }

    fn workspace_pill(&self, pill: Pill, cx: &mut Context<Self>) -> AnyElement {
        let tip = pill_tip(&pill, cx);
        let label: SharedString = t!(
            "title-workspace-label",
            name = pill.name.to_string(),
            n = pill.n,
            total = pill.total
        )
        .into();
        let Pill {
            n, name, is_active, ..
        } = pill;
        let click = cx.listener(move |view: &mut Self, _: &ClickEvent, window, cx| {
            if is_active {
                view.toggle_workspace_pin(window, cx);
            } else {
                view.choose_workspace(Command::WorkspaceSwitch { n }, window, cx);
            }
        });
        let cards = cx.listener(|view: &mut Self, _: &MouseDownEvent, window, cx| {
            view.pin_workspaces(window, cx);
        });
        let is_pinned = is_active && self.workspace_keys.pinned;
        let t = tokens::current(cx);
        let (hover, edge) = (t.colors.hover, t.colors.line);
        let outline = if is_pinned { t.colors.accent } else { edge };
        div()
            .id(("title-workspace", n))
            .role(Role::Tab)
            .aria_label(label)
            .aria_selected(is_active)
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .h(px(PILL_HEIGHT))
            .max_w(px(PILL_MAX_WIDTH))
            .px(t.spacing.lg)
            .rounded(t.radii.lg)
            .border_1()
            .text_size(t.typography.small)
            .font_weight(FontWeight::MEDIUM)
            .when(is_active, |d| {
                d.bg(t.panes.active)
                    .border_color(outline)
                    .text_color(t.colors.text)
            })
            .when(!is_active, |d| {
                d.border_color(t.colors.line.opacity(0.))
                    .text_color(t.colors.muted)
                    .hover(move |style| style.bg(hover))
            })
            .cursor_pointer()
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(click)
            .on_mouse_down(MouseButton::Right, cards)
            .child(div().min_w_0().truncate().child(name))
            .into_any_element()
    }

    fn new_workspace_button(&self, cx: &mut Context<Self>) -> IconButton {
        let label: SharedString =
            match crate::commands::active(cx).shown_in("workspace.new", "FileList") {
                Some(keys) => t!("title-workspace-new-tip", keys = keys).into(),
                None => tr("title-workspace-new").into(),
            };
        let create = cx.listener(|view: &mut Self, _: &ClickEvent, window, cx| {
            view.workspace_keys.cancel();
            view.create_workspace(window, cx);
        });
        IconButton::new("title-workspace-new", IconName::Plus, label)
            .tab_stop(false)
            .on_click(create)
    }
}
