use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, ElementId, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Pixels, RenderOnce, Role, StatefulInteractiveElement, Styled, Window, div, px,
};
use navo_core::Location;

use super::crumb_menu::{CHEVRON, Hidden, Plan, ellipsis_crumb, hidden_menu, plan};
use super::segments::{PathSegment, path_segments};
use crate::drag::Landing;
use crate::file_list::DropPayload;
use crate::primitives::fit::Fit;
use crate::primitives::popup_menu::{PopupMenu, note_items, popup_state};
use crate::primitives::{IconName, Tooltip, icon};
use crate::tokens::{self, Theme};

const EDIT_MIN: f32 = 24.;
const EDIT_ICON: f32 = 12.;
const EDIT_BUTTON_BARE: f32 = 20.;
const EDIT_BUTTON_BOXED: f32 = 22.;
const SYNC_CHIP_ICON: f32 = 12.;
/// The height of the borderless crumbs in a pane's header line.
pub(crate) const BARE_HEIGHT: f32 = 22.;

pub(super) type NavigateHandler = Rc<dyn Fn(&Location, &mut Window, &mut App)>;
type EditHandler = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct PathBar {
    id: ElementId,
    location: Location,
    search: Option<(gpui_kit::SharedString, bool)>,
    on_navigate: Option<NavigateHandler>,
    on_edit: Option<EditHandler>,
    landing: Landing<Location>,
    menu: Option<Entity<PopupMenu>>,
    terminal_syncs_here: bool,
    is_active: bool,
    is_bare: bool,
    is_parents_only: bool,
}

impl PathBar {
    pub fn new(id: impl Into<ElementId>, location: Location) -> Self {
        Self {
            id: id.into(),
            location,
            search: None,
            on_navigate: None,
            on_edit: None,
            landing: Landing::default(),
            menu: None,
            terminal_syncs_here: false,
            is_active: true,
            is_bare: false,
            is_parents_only: false,
        }
    }

    pub(crate) fn terminal_syncs_here(mut self) -> Self {
        self.terminal_syncs_here = true;
        self
    }

    /// Highlights the current segment when this pane is focused and dims it when idle.
    #[must_use]
    pub fn active(mut self, is_active: bool) -> Self {
        self.is_active = is_active;
        self
    }

    /// Draws the crumbs without their box, small, for a pane's header line.
    #[must_use]
    pub fn bare(mut self) -> Self {
        self.is_bare = true;
        self
    }

    /// Leaves out the current folder, which the pane's title names under the crumbs.
    #[must_use]
    pub fn parents_only(mut self) -> Self {
        self.is_parents_only = true;
        self
    }
    pub(crate) fn search(mut self, text: gpui_kit::SharedString, running: bool) -> Self {
        self.search = Some((text, running));
        self
    }

    pub(crate) fn menu(mut self, state: Entity<PopupMenu>) -> Self {
        self.menu = Some(state);
        self
    }

    pub fn on_navigate(
        mut self,
        handler: impl Fn(&Location, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_navigate = Some(Rc::new(handler));
        self
    }

    pub fn on_drop(
        mut self,
        handler: impl Fn(&Location, &DropPayload, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.landing.on_drop(handler);
        self
    }

    pub fn on_hover(
        mut self,
        handler: impl Fn(&Location, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.landing.on_hover(handler);
        self
    }

    pub fn on_edit(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_edit = Some(Rc::new(handler));
        self
    }
}

struct SegmentProps<'a> {
    theme: &'a Theme,
    index: usize,
    /// The last crumb shown, which gives way when the line is short.
    is_last: bool,
    /// The crumb of the folder the pane shows.
    is_current: bool,
    /// Whether the pane owning this path bar has focus.
    is_active: bool,
    on_navigate: Option<NavigateHandler>,
    landing: Landing<Location>,
}

fn segment(item: PathSegment, props: SegmentProps) -> AnyElement {
    let t = props.theme;
    let c = &t.colors;
    let target = item.location.clone();
    let tip: gpui_kit::SharedString = item.location.as_str().to_owned().into();
    let (ink, weight) = match (props.is_current, props.is_active) {
        (true, true) => (c.text, FontWeight::SEMIBOLD),
        (true, false) => (c.muted, FontWeight::MEDIUM),
        (false, _) => (c.muted, FontWeight::NORMAL),
    };
    let crumb = div()
        .id(("segment", props.index))
        .role(Role::Button)
        .aria_label(item.label.clone())
        .test_support()
        .when(!props.is_last, |d| d.flex_none())
        .when(props.is_last, |d| {
            d.min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
        })
        .font_weight(weight)
        .px(t.spacing.xs)
        .rounded(t.radii.xs)
        .cursor_pointer()
        .text_color(ink)
        .hover(|style| style.bg(c.hover).text_color(c.text))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .when_some(props.on_navigate, |d, handler| {
            d.on_click(move |_, window, cx| handler(&target, window, cx))
        })
        .child(item.label);
    props
        .landing
        .accept(crumb, (item.location, c.accent))
        .into_any_element()
}

fn edit_area(on_edit: Option<EditHandler>) -> impl IntoElement {
    div()
        .id("path-edit")
        .role(Role::Button)
        .aria_label(navo_l10n::tr("path-edit-label"))
        .test_support()
        .flex_1()
        .h_full()
        .min_w(px(24.))
        .cursor_text()
        .when_some(on_edit, |d, handler| {
            d.on_click(move |_, window, cx| handler(window, cx))
        })
}

fn edit_button(t: &Theme, is_bare: bool, handler: EditHandler, cx: &App) -> AnyElement {
    let label = navo_l10n::tr("path-edit-label");
    let tip: gpui_kit::SharedString =
        match crate::commands::active(cx).shown_in("pane.edit_path", "Pane") {
            Some(keys) => navo_l10n::t!("path-edit-tip", keys = keys).into(),
            None => label.clone().into(),
        };
    let size = px(if is_bare {
        EDIT_BUTTON_BARE
    } else {
        EDIT_BUTTON_BOXED
    });
    let hover = t.colors.hover;
    div()
        .id("path-edit-button")
        .role(Role::Button)
        .aria_label(label)
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(t.radii.xs)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(move |_, window, cx| handler(window, cx))
        .child(icon(IconName::Pencil, px(EDIT_ICON), t.colors.muted))
        .into_any_element()
}

impl PathBar {
    fn crumbs(
        &self,
        (plan, shows_current): (Plan, bool),
        t: &Theme,
        state: &Entity<PopupMenu>,
        cx: &App,
    ) -> Vec<AnyElement> {
        let open = state.read(cx).is_open;
        let c = &t.colors;
        let Plan { segments, hidden } = plan;
        let last = segments.len().saturating_sub(1);
        let mut items = Vec::with_capacity(segments.len() * 2 + 2);
        let mut hidden_items = Vec::new();
        for (index, item) in segments.into_iter().enumerate() {
            if hidden.contains(&index) {
                hidden_items.push((index, item));
                continue;
            }
            if index > 0 {
                items.push(icon(IconName::ChevronRight, px(CHEVRON), c.faint).into_any_element());
            }
            if index == hidden.end && !hidden.is_empty() {
                let hidden = Hidden {
                    items: std::mem::take(&mut hidden_items),
                    on_navigate: self.on_navigate.clone(),
                    state: state.clone(),
                };
                let menu = open.then(|| hidden_menu(hidden, t, cx));
                items.push(ellipsis_crumb(t, state, menu, cx));
                items.push(icon(IconName::ChevronRight, px(CHEVRON), c.faint).into_any_element());
            }
            let props = SegmentProps {
                theme: t,
                index,
                is_last: index == last,
                is_current: shows_current && index == last,
                is_active: self.is_active,
                on_navigate: self.on_navigate.clone(),
                landing: self.landing.clone(),
            };
            items.push(segment(item, props));
        }
        items
    }

    fn crumb_row(
        self,
        (width, state): (Pixels, Entity<PopupMenu>),
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let mut t = tokens::current(cx).clone();
        if self.is_bare {
            // The crumbs are measured and drawn at the small size.
            t.typography.body = t.typography.small;
        }
        let mut available = f32::from(width) - EDIT_MIN;
        let mut segments = path_segments(&self.location);
        // A root has no parent, so it stays as the current folder.
        let is_trimmed = self.is_parents_only && segments.len() > 1;
        if is_trimmed {
            segments.pop();
            available -= separator_width(&t);
        }
        let plan = plan(segments, window, &t, available);
        note_items(&state, !plan.hidden.is_empty(), cx);
        let mut items = self.crumbs((plan, !is_trimmed), &t, &state, cx);
        if is_trimmed {
            items
                .push(icon(IconName::ChevronRight, px(CHEVRON), t.colors.faint).into_any_element());
        }
        div()
            .flex()
            .items_center()
            .gap(t.spacing.xxs)
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .children(items)
            .child(edit_area(self.on_edit))
            .into_any_element()
    }
}

impl RenderOnce for PathBar {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if let Some((text, running)) = self.search.take() {
            return super::search_path::render(self.id, (text, running, self.is_bare), window, cx);
        }
        let t = tokens::current(cx).clone();
        let c = &t.colors;
        let id = self.id.clone();
        let state = match self.menu.take() {
            Some(state) => state,
            None => popup_state((id.clone(), "crumbs"), window, cx),
        };
        let is_bare = self.is_bare;
        let height = if is_bare {
            px(BARE_HEIGHT)
        } else {
            bar_height(&t)
        };
        let edit_btn = self
            .on_edit
            .clone()
            .map(|handler| edit_button(&t, is_bare, handler, cx));
        let sync_chip = self.terminal_syncs_here.then(|| terminal_sync_chip(&t));
        div()
            .id(id)
            .role(Role::Navigation)
            .aria_label(navo_l10n::tr("path-bar-label"))
            .test_support()
            .flex()
            .items_center()
            .gap(t.spacing.xs)
            .flex_none()
            .h(height)
            .text_color(c.muted)
            .map(|bar| {
                if is_bare {
                    return bar.text_size(t.typography.small);
                }
                bar.mx(t.spacing.md)
                    .mb(t.spacing.sm)
                    .px(t.spacing.xs)
                    .rounded(t.radii.md)
                    .bg(t.surfaces.field)
                    .border_1()
                    .border_color(c.line)
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(Fit::new(height, move |width, window, cx| {
                        self.crumb_row((width, state), window, cx)
                    })),
            )
            .children(edit_btn)
            .children(sync_chip)
            .into_any_element()
    }
}

fn terminal_sync_chip(t: &Theme) -> AnyElement {
    let label = gpui_kit::SharedString::from(navo_l10n::tr("terminal-pane-syncs-here"));
    let tip = gpui_kit::SharedString::from(navo_l10n::tr("terminal-pane-syncs-here-tip"));
    div()
        .id("terminal-syncs-here")
        .role(Role::Label)
        .aria_label(label.clone())
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.xs)
        .px(t.spacing.sm)
        .rounded_full()
        .whitespace_nowrap()
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(icon(
            IconName::RefreshCw,
            px(SYNC_CHIP_ICON),
            t.colors.accent_text,
        ))
        .child(label)
        .into_any_element()
}

/// What one chevron between two crumbs takes, with its gaps.
pub(super) fn separator_width(t: &Theme) -> f32 {
    CHEVRON + f32::from(t.spacing.xxs) * 2.
}
pub(super) fn bar_height(t: &Theme) -> Pixels {
    t.spacing.path_height + t.spacing.xxs
}
