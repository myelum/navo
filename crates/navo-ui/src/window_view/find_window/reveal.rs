//! Reveal in pane, target-pane swap, 30 px footer bar, and Open as pane tab for FindWindow.

use gpui_kit::Role;
use gpui_kit::base::TestSupportExt;
use navo_core::{Location, PaneId, ProviderPath};
use navo_fs::find::search_root;
use navo_l10n::t;

use super::super::NavoWindow;
use super::FindWindow;
use crate::find_results::book::FindTab;
use crate::find_results::rows::Row;
use crate::prelude::*;
use crate::primitives::Tooltip;
use crate::tokens::Theme;

/// Fixed logical height of the results window footer bar.
const FOOTER_HEIGHT: f32 = 30.;
/// Height of inline controls inside the 30 px footer bar.
const CONTROL_HEIGHT: f32 = 20.;

/// Resolved file or folder reveal target for the cursor row.
enum RevealTarget {
    File { folder: Location, name: String },
    Folder(Location),
}

/// Active and target pane labels mirrored from the owning Navo window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PaneSides {
    pub(super) active: String,
    pub(super) target: Option<String>,
}

/// Computes the current active and target pane labels directly from `navo`.
pub(super) fn pane_sides(navo: &NavoWindow) -> PaneSides {
    let state = navo.browser.state();
    let active = state.focused_pane();
    let target = navo.browser.target_pane();
    PaneSides {
        active: pane_label(navo, active),
        target: target.map(|pane| pane_label(navo, pane)),
    }
}

impl FindWindow {
    /// Reveals the cursor row in Navo's active pane, optionally activating Navo afterward.
    pub(super) fn reveal_cursor(&mut self, activate_navo: bool, cx: &mut Context<Self>) {
        self.pane_tab_notice = None;
        let target = self.book().read(cx).active().and_then(cursor_reveal_target);
        let Some(target) = target else {
            return;
        };
        let navo = self.navo().clone();
        if activate_navo {
            let _ = cx.update_window(self.navo_window(), |_, window, cx| {
                reveal_and_activate(&navo, target, window, cx);
            });
            return;
        }
        let _ = navo.update(cx, |navo, cx| {
            apply_reveal(navo, target);
            cx.notify();
        });
    }

    /// Swaps Navo's focused/target pane without moving keyboard focus out of the Find window.
    pub(super) fn swap_target(&mut self, cx: &mut Context<Self>) {
        self.pane_tab_notice = None;
        if let Ok(sides) = self.navo().update(cx, |navo, cx| {
            let _ = navo.browser.focus_target_pane();
            cx.notify();
            pane_sides(navo)
        }) {
            self.pane_sides = sides;
        }
        cx.notify();
    }

    /// Re-runs the active single-root tab as a pane find tab in Navo, or shows a multi-root notice.
    pub(super) fn open_as_pane_tab(&mut self, cx: &mut Context<Self>) {
        let maybe_tab = self.book().read(cx).active().map(|tab| {
            let root_count = tab.roots.len().max(tab.query.within.len());
            let root = single_root_for(tab);
            (root_count, tab.query.clone(), root)
        });
        let Some((root_count, query, root)) = maybe_tab else {
            return;
        };
        if root_count > 1 {
            self.pane_tab_notice = Some(t!("find-pane-tab-one-folder").into());
            cx.notify();
            return;
        }
        self.pane_tab_notice = None;
        let navo = self.navo().clone();
        let _ = cx.update_window(self.navo_window(), |_, window, cx| {
            let _ = navo.update(cx, |navo, cx| {
                let pane = navo.browser.state().focused_pane();
                navo.browser.start_find(pane, query, root);
                window.activate_window();
                navo.focus_core_pane(window, cx);
                cx.notify();
            });
        });
    }

    /// Builds the 30 px bottom footer with cursor path, pane swap chip, and Open as pane tab.
    pub(super) fn footer(&self, t: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let (has_tab, path_text) = match self.book().read(cx).active() {
            Some(tab) => (true, cursor_path_text(tab).unwrap_or_default()),
            None => (false, String::new()),
        };
        let sides = self.pane_sides.clone();

        div()
            .id("find-footer")
            .role(Role::Group)
            .aria_label(t!("find-footer-label"))
            .test_support()
            .h(px(FOOTER_HEIGHT))
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(t.spacing.sm)
            .px(t.spacing.sm)
            .bg(t.colors.rail)
            .border_t_1()
            .border_color(t.colors.line)
            .child(footer_path(path_text, t))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(t.spacing.xs)
                    .child(self.pane_chip(sides, t, cx))
                    .child(self.pane_tab_button(has_tab, t, cx)),
            )
    }

    fn pane_chip(&self, sides: PaneSides, t: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let reveal_text = t!("find-footer-reveal-in", pane = sides.active.as_str());
        let swap_text = t!("find-footer-swap");
        let ops_text = sides
            .target
            .as_deref()
            .map(|pane| t!("find-footer-ops-to", pane = pane));
        let full_label = match &ops_text {
            Some(ops) => format!("{reveal_text} | {swap_text} | {ops}"),
            None => reveal_text.clone(),
        };
        let swap_tip: SharedString = t!("cmd-find-results-swap-target").into();
        let hover = t.colors.hover;

        div()
            .id("find-footer-pane-chip")
            .role(Role::Group)
            .aria_label(full_label)
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.spacing.xs)
            .h(px(CONTROL_HEIGHT))
            .px(t.spacing.sm)
            .rounded(t.radii.sm)
            .border_1()
            .border_color(t.colors.line)
            .bg(t.surfaces.field)
            .text_size(t.typography.tiny)
            .text_color(t.colors.muted)
            .whitespace_nowrap()
            .child(reveal_text)
            .when_some(ops_text, |chip, ops| {
                chip.child("|")
                    .child(
                        div()
                            .id("find-footer-swap")
                            .role(Role::Button)
                            .aria_label(swap_tip.clone())
                            .test_support()
                            .tab_stop(false)
                            .px(t.spacing.xxs)
                            .rounded(t.radii.xs)
                            .text_color(t.colors.accent_text)
                            .cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .tooltip(move |window, cx| {
                                Tooltip::new(swap_tip.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(|view, _, _, cx| view.swap_target(cx)))
                            .child(swap_text),
                    )
                    .child("|")
                    .child(ops)
            })
    }

    fn pane_tab_button(&self, has_tab: bool, t: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let text = t!("find-footer-open-pane-tab");
        let tip: SharedString = t!("cmd-find-results-open-as-pane-tab").into();
        let fg = if has_tab {
            t.colors.muted
        } else {
            t.colors.faint
        };
        let hover = t.colors.hover;

        div()
            .id("find-footer-pane-tab")
            .role(Role::Button)
            .aria_label(text.clone())
            .test_support()
            .tab_stop(false)
            .flex()
            .flex_none()
            .items_center()
            .h(px(CONTROL_HEIGHT))
            .px(t.spacing.sm)
            .rounded(t.radii.sm)
            .border_1()
            .border_color(t.colors.line)
            .bg(t.surfaces.field)
            .text_size(t.typography.tiny)
            .text_color(fg)
            .whitespace_nowrap()
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .when(has_tab, |el| {
                el.cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(|view, _, _, cx| view.open_as_pane_tab(cx)))
            })
            .child(text)
    }
}

fn footer_path(path_text: String, t: &Theme) -> impl IntoElement + use<> {
    div()
        .id("find-footer-path")
        .role(Role::Status)
        .aria_label(path_text.clone())
        .test_support()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_size(t.typography.tiny)
        .text_color(t.colors.muted)
        .child(path_text)
}

fn reveal_and_activate(
    navo: &gpui_kit::WeakEntity<NavoWindow>,
    target: RevealTarget,
    window: &mut Window,
    cx: &mut App,
) {
    let _ = navo.update(cx, |navo, cx| {
        apply_reveal(navo, target);
        window.activate_window();
        navo.focus_core_pane(window, cx);
        cx.notify();
    });
}

fn apply_reveal(navo: &mut NavoWindow, target: RevealTarget) {
    match target {
        RevealTarget::File { folder, name } => {
            navo.browser.open_at(folder, name);
        }
        RevealTarget::Folder(location) => {
            navo.browser.open_location(location, true);
        }
    }
}

fn pane_label(navo: &NavoWindow, pane: PaneId) -> String {
    let state = navo.browser.state();
    let Some(window) = state.window(state.focused_window()) else {
        return t!("find-pane-left");
    };
    let layout = window.layout();
    let rects = layout.rects();
    if rects.len() == 2
        && let Some((_, rect)) = rects.iter().find(|(id, _)| *id == pane)
    {
        return if rect.x + rect.width * 0.5 <= 0.5 {
            t!("find-pane-left")
        } else {
            t!("find-pane-right")
        };
    }
    let number = layout
        .numbered()
        .iter()
        .position(|&id| id == pane)
        .map_or(1, |idx| idx + 1);
    t!("find-pane-numbered", number = number)
}

fn cursor_reveal_target(tab: &FindTab) -> Option<RevealTarget> {
    match tab.cursor? {
        Row::Folder(folder_id) => {
            let folder = tab.store.folder(folder_id)?;
            let root = root_location(tab, folder.root);
            let location = join_relative(root, folder.path)?;
            if let (Some(parent), Some(name)) = (location.parent(), location.name()) {
                Some(RevealTarget::File {
                    folder: parent,
                    name: name.display().into_owned(),
                })
            } else {
                Some(RevealTarget::Folder(location))
            }
        }
        Row::File(file_id) | Row::Line { file: file_id, .. } | Row::More { file: file_id, .. } => {
            let file = tab.store.file(file_id)?;
            let folder_rec = tab.store.folder(file.folder_id)?;
            let root = root_location(tab, folder_rec.root);
            let folder = join_relative(root, file.folder)?;
            Some(RevealTarget::File {
                folder,
                name: file.name.to_owned(),
            })
        }
    }
}

fn cursor_path_text(tab: &FindTab) -> Option<String> {
    match cursor_reveal_target(tab)? {
        RevealTarget::File { folder, name } => folder
            .join(&ProviderPath::from_text(&name))
            .ok()
            .map(|loc| loc.as_str().to_owned())
            .or_else(|| Some(folder.as_str().to_owned())),
        RevealTarget::Folder(location) => Some(location.as_str().to_owned()),
    }
}

fn root_location(tab: &FindTab, root_index: u32) -> &Location {
    tab.roots.get(root_index as usize).unwrap_or(&tab.base)
}

fn single_root_for(tab: &FindTab) -> Location {
    if let Some(root) = tab.roots.first() {
        return root.clone();
    }
    if let Some(within) = tab.query.within.first()
        && let Ok(resolved) = search_root(&tab.base, Some(within))
    {
        return resolved;
    }
    tab.base.clone()
}

fn join_relative(base: &Location, relative: &str) -> Option<Location> {
    relative
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .try_fold(base.clone(), |folder, part| {
            folder.join(&ProviderPath::from_text(part)).ok()
        })
}
