//! A pane's header: the tab row (two tabs or more), a line with the history buttons and
//! breadcrumbs, and a title line with the folder's name, Git state and totals.

use gpui_kit::base::TestSupportExt;
use gpui_kit::{Background, Corners, Role, linear_color_stop, linear_gradient, transparent_black};
use navo_core::{Command, PaneId};
use navo_l10n::{t, tr};

use super::NavoWindow;
use crate::chrome_texture::{ChromeLayerSpec, ChromeSurface, chrome_layer_owned};
use crate::pane_chrome::{PaneMarks, number_badge, path_segments, target_pill};
use crate::prelude::*;
use crate::primitives::{IconName, Tooltip, icon};
use crate::settings::WindowParts;
use crate::status_bar::StatusBar;
use crate::tokens::{self, Theme};

const CRUMB_LINE: f32 = 22.;
const NAV_SIZE: f32 = 22.;
const NAV_GLYPH: f32 = 14.;
const DISABLED_NAV: f32 = 0.35;

/// What the pane built before its header.
pub(super) struct HeaderParts {
    pub marks: PaneMarks,
    pub path: Option<AnyElement>,
    pub status: Option<StatusBar>,
}

#[derive(Clone, Copy)]
enum Nav {
    Back,
    Forward,
    Up,
}

impl Nav {
    /// The element id, glyph, label key and command id of this button.
    fn spec(self) -> (&'static str, IconName, &'static str, &'static str) {
        match self {
            Self::Back => (
                "pane-back",
                IconName::ArrowLeft,
                "pane-nav-back",
                "pane.go_back",
            ),
            Self::Forward => (
                "pane-forward",
                IconName::ArrowRight,
                "pane-nav-forward",
                "pane.go_forward",
            ),
            Self::Up => (
                "pane-up",
                IconName::ArrowUp,
                "pane-nav-up",
                "files.open_parent",
            ),
        }
    }
}

/// The accent wash that falls from the top of the focused pane.
fn lift(t: &Theme) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(t.panes.lift, 0.),
        linear_color_stop(t.panes.lift.opacity(0.), 1.),
    )
}

/// Builds the corner-clipped textured chrome layer for the focused pane header.
fn active_header_texture(
    pane: PaneId,
    top_radius: Pixels,
    window: &Window,
    cx: &mut Context<NavoWindow>,
) -> Option<AnyElement> {
    let corners = Corners {
        top_left: top_radius,
        top_right: top_radius,
        bottom_left: px(0.),
        bottom_right: px(0.),
    };
    chrome_layer_owned(
        ChromeLayerSpec {
            surface: ChromeSurface::ActivePaneHeader,
            base_fill: transparent_black(),
            corners,
        },
        pane.get(),
        window,
        cx,
    )
}

impl NavoWindow {
    pub(super) fn pane_marks(&self, pane: PaneId, window: &Window) -> PaneMarks {
        let number = self
            .tiles_layout()
            .numbered()
            .iter()
            .position(|p| *p == pane);
        let is_target = self.browser.target_pane() == Some(pane);
        let shown = self.shown_panes(window).len();
        PaneMarks::new(shown, number.map_or(0, |n| n + 1), is_target)
    }

    pub(super) fn pane_header(
        &self,
        pane: PaneId,
        parts: HeaderParts,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = tokens::current(cx).clone();
        let is_active = self.browser.state().focused_pane() == pane;
        let tabs = self.tab_row(pane, cx);
        let has_tabs = tabs.is_some();
        let crumbs = self.crumb_line(pane, (parts.marks, parts.path), cx);
        let title = self.title_line(pane, parts.status, cx);
        let top_radius = if has_tabs {
            px(0.)
        } else {
            t.radii.pane - px(2.)
        };
        let texture = is_active
            .then(|| active_header_texture(pane, top_radius, window, cx))
            .flatten();
        let head = div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .gap(t.spacing.xxs)
            .pt(t.spacing.sm)
            .pb(t.spacing.sm)
            .pl(t.spacing.md)
            .pr(t.spacing.lg)
            .when(!has_tabs, |head| head.rounded_t(top_radius))
            .when(is_active, |head| head.bg(lift(&t)))
            .children(texture)
            .child(crumbs)
            .child(title);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .children(tabs)
            .child(head)
    }

    /// The tab row, drawn only with two tabs or more unless the window asks for one too.
    fn tab_row(&self, pane: PaneId, cx: &mut Context<Self>) -> Option<Div> {
        let parts = WindowParts::of(&self.values);
        let state = self.browser.state().pane(pane)?;
        if !parts.tabs_with_one && state.tabs().len() < 2 {
            return None;
        }
        let titles: Vec<SharedString> =
            state.tabs().iter().map(|tab| self.tab_title(tab)).collect();
        let active = state.active_index();
        let pinned = state
            .tabs()
            .iter()
            .enumerate()
            .filter_map(|(index, tab)| tab.is_pinned().then_some(index))
            .collect();
        let is_active = self.browser.state().focused_pane() == pane;
        let menu = self.chrome.get(pane).map(|chrome| chrome.tabs.clone());
        let tabs = Self::tabs(pane, titles, active, cx)
            .search_tabs(self.search_tabs(pane))
            .pinned_tabs(pinned)
            .highlighted(is_active)
            .when_some(menu, |tabs, menu| tabs.menu(menu));
        let t = tokens::current(cx);
        Some(
            div()
                .flex()
                .flex_none()
                .min_w_0()
                .px(t.spacing.sm)
                .pt(t.spacing.sm)
                .child(div().flex_1().min_w_0().child(tabs)),
        )
    }

    fn crumb_line(
        &self,
        pane: PaneId,
        (marks, path): (PaneMarks, Option<AnyElement>),
        cx: &mut Context<Self>,
    ) -> Div {
        let parts = WindowParts::of(&self.values);
        let navs = [Nav::Back, Nav::Forward, Nav::Up].map(|nav| self.nav_button(pane, nav, cx));
        // The crumbs start at the drive, so the button beside them needs no name. A search
        // or a hidden path bar does not show it.
        let is_search = self
            .browser
            .state()
            .pane(pane)
            .is_some_and(|p| self.browser.find_results(p.active().id()).is_some());
        let is_named = path.is_none() || is_search;
        let drive = self.drive_pill(pane, (parts.drive_button, is_named), cx);
        let pill = marks
            .is_target
            .then(|| target_pill(tokens::current(cx), pane.get(), cx));
        let t = tokens::current(cx);
        div()
            .flex()
            .items_center()
            .gap(t.spacing.xxs)
            .min_w_0()
            .min_h(px(CRUMB_LINE))
            .children(navs)
            .child(drive)
            .child(div().flex_1().min_w_0().ml(t.spacing.xs).children(path))
            .children(marks.number.map(|number| {
                div()
                    .ml(t.spacing.sm)
                    .child(number_badge(t, pane.get(), number))
            }))
            .children(pill.map(|pill| div().ml(t.spacing.sm).child(pill)))
    }

    fn nav_button(&self, pane: PaneId, nav: Nav, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.can_go(pane, nav);
        let (id, glyph, label, command) = nav.spec();
        let name = tr(label);
        let tip: SharedString = match crate::commands::active(cx).shown_in(command, "FileList") {
            Some(keys) => t!("pane-nav-tip", label = name.as_str(), keys = keys).into(),
            None => name.clone().into(),
        };
        let go = cx.listener(move |this: &mut Self, _, window, cx| this.go(pane, nav, window, cx));
        let t = tokens::current(cx);
        let hover = t.colors.hover;
        div()
            .id((id, pane.get()))
            .role(Role::Button)
            .aria_label(name)
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(NAV_SIZE))
            .rounded(t.radii.md)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .when(!enabled, |button| button.opacity(DISABLED_NAV))
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(go)
            })
            .child(icon(glyph, px(NAV_GLYPH), t.colors.muted))
            .into_any_element()
    }

    fn can_go(&self, pane: PaneId, nav: Nav) -> bool {
        let Some(tab) = self.browser.state().pane(pane).map(|p| p.active()) else {
            return false;
        };
        match nav {
            Nav::Back => !tab.history().back().is_empty(),
            Nav::Forward => !tab.history().forward().is_empty(),
            Nav::Up => path_segments(tab.location()).len() > 1,
        }
    }

    fn go(&mut self, pane: PaneId, nav: Nav, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_pane(pane);
        match nav {
            Nav::Back => self.apply(&Command::PaneBack, window, cx),
            Nav::Forward => self.apply(&Command::PaneForward, window, cx),
            Nav::Up => {
                self.browser.go_up();
            }
        }
        self.focus_core_pane(window, cx);
        cx.notify();
    }
}
