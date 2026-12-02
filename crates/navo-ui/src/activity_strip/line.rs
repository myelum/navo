use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::{ObservedElement, TestSupportExt};
use gpui_kit::{RenderOnce, Role, Stateful};
use navo_l10n::{t, tr};

use super::button::{self, Face, Tone};
use super::stops::{Stop, acts_of};
use super::{FILL_ALPHA, HoverHandler, StopHandler, badge, fade_away, fade_in, fill_color, key_of};
use crate::activity::{ActivityItem, ActivityKind, percent};
use crate::prelude::*;
use crate::primitives::Kbd;
use crate::tokens::{self, Theme};

const CHIPS_SHRINK: f32 = 1000.;
const CHIPS_SHARE: f32 = 0.45;
const MIN_CHIP: f32 = 40.;
const PROGRESS_LINE: f32 = 2.;

pub type ChipsShown = Rc<Cell<Option<usize>>>;

#[derive(IntoElement)]
pub struct ActivityStrip {
    items: Vec<ActivityItem>,
    selected: Option<Stop>,
    all_key: Option<SharedString>,
    undo_key: Option<SharedString>,
    is_leaving: bool,
    is_focused: bool,
    chips_shown: Option<ChipsShown>,
    on_stop: Option<StopHandler>,
    on_hover: Option<HoverHandler>,
}

impl ActivityStrip {
    #[must_use]
    pub fn new(items: Vec<ActivityItem>) -> Self {
        Self {
            items,
            selected: None,
            all_key: None,
            undo_key: None,
            is_leaving: false,
            is_focused: false,
            chips_shown: None,
            on_stop: None,
            on_hover: None,
        }
    }

    #[must_use]
    pub fn selected(mut self, stop: Option<Stop>) -> Self {
        self.selected = stop;
        self
    }

    #[must_use]
    pub fn all_key(mut self, key: Option<&str>) -> Self {
        self.all_key = key.map(|key| key.to_owned().into());
        self
    }

    /// Shortcut key shown inside the Undo button on undoable completion items.
    #[must_use]
    pub fn undo_key(mut self, key: Option<&str>) -> Self {
        self.undo_key = key.map(|key| key.to_owned().into());
        self
    }

    #[must_use]
    pub fn focused(mut self, is_focused: bool) -> Self {
        self.is_focused = is_focused;
        self
    }

    #[must_use]
    pub fn chips_shown(mut self, shown: ChipsShown) -> Self {
        self.chips_shown = Some(shown);
        self
    }

    #[must_use]
    pub fn leaving(mut self) -> Self {
        self.is_leaving = true;
        self
    }

    #[must_use]
    pub fn on_stop(mut self, handler: impl Fn(Stop, &mut Window, &mut App) + 'static) -> Self {
        self.on_stop = Some(Rc::new(handler));
        self
    }

    #[must_use]
    pub fn on_hover(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Rc::new(handler));
        self
    }
}

fn label(id: impl Into<ElementId>, text: SharedString) -> ObservedElement<Stateful<Div>> {
    div()
        .id(id)
        .role(Role::Label)
        .aria_label(text.clone())
        .test_support()
        .min_w_0()
        .truncate()
        .child(text)
}

pub(super) fn fill(t: &Theme, item: &ActivityItem) -> Option<impl IntoElement + use<>> {
    let base = div()
        .id("activity-fill")
        .test_support()
        .absolute()
        .left_0()
        .top_0()
        .bottom_0();
    match (item.kind, item.progress) {
        (ActivityKind::Failure, _) => Some(base.right_0().bg(t.colors.warn.opacity(FILL_ALPHA))),
        (_, Some(progress)) => Some(base.w(relative(progress)).bg(fill_color(t, item))),
        (_, None) => None,
    }
}

pub(super) fn progress_bar(t: &Theme, item: &ActivityItem) -> Option<impl IntoElement + use<>> {
    let progress = item
        .progress
        .filter(|_| item.kind != ActivityKind::Failure)?;
    let ink = if item.paused {
        t.colors.faint
    } else {
        t.surfaces.progress_fill
    };
    Some(
        div()
            .id("activity-progress-bar")
            .test_support()
            .absolute()
            .left_0()
            .bottom_0()
            .h(px(PROGRESS_LINE))
            .w(relative(progress))
            .bg(ink),
    )
}

fn hides_undo_hint(item: &ActivityItem, undo_key: Option<&SharedString>) -> bool {
    if !item.can_undo {
        return false;
    }
    let Some(detail) = item.detail.as_deref() else {
        return false;
    };
    let Some(key) = undo_key
        .and_then(|key| Kbd::new("undo-check", key))
        .map(|kbd| kbd.text())
    else {
        return false;
    };
    detail == t!("activity-undo-hint", key = key)
}

impl ActivityStrip {
    fn primary_children(&self, t: &Theme, item: &ActivityItem) -> Vec<AnyElement> {
        let key = key_of(item.id);
        let mut children = Vec::with_capacity(8);
        children.push(fade_in(badge(t, item), ("activity-line-badge", key), t));
        children.push(fade_in(
            label(("activity-title", key), item.title.clone()).font_weight(FontWeight::MEDIUM),
            ("activity-line-title", key),
            t,
        ));
        if let Some(progress) = item.progress.filter(|_| item.kind != ActivityKind::Failure) {
            let pct = label(("activity-percent", key), percent(progress).into())
                .flex_none()
                .font_family(t.typography.numbers_font.clone())
                .font_features(t.typography.numbers_font_features.clone())
                .font_weight(FontWeight::SEMIBOLD);
            children.push(fade_in(pct, ("activity-line-percent", key), t));
        }
        if let Some(detail) = item
            .detail
            .clone()
            .filter(|_| !hides_undo_hint(item, self.undo_key.as_ref()))
        {
            let detail = label(("activity-detail", key), detail)
                .flex_1()
                .font_features(t.typography.numbers_font_features.clone())
                .text_size(t.typography.small)
                .text_color(t.colors.muted);
            children.push(fade_in(detail, ("activity-line-detail", key), t));
        } else {
            children.push(div().flex_1().min_w_0().into_any_element());
        }
        let buttons: Vec<_> = acts_of(item)
            .into_iter()
            .map(|act| {
                let face = button::act_button(
                    item,
                    act,
                    (self.selected, self.is_focused),
                    self.undo_key.as_ref(),
                );
                button::render(t, face, Stop::Button(item.id, act), self.on_stop.as_ref())
            })
            .collect();
        if !buttons.is_empty() {
            let group = div()
                .flex()
                .flex_none()
                .items_center()
                .gap(t.spacing.md)
                .children(buttons);
            children.push(fade_in(group, ("activity-line-actions", key), t));
        }
        children
    }

    fn chips(&self, t: &Theme) -> Div {
        let chips = self.items.iter().skip(1).map(|item| {
            let face = button::chip(item, self.selected);
            let chip = div()
                .relative()
                .flex()
                .flex_initial()
                .min_w_0()
                .max_w_full()
                .child(button::render(
                    t,
                    face,
                    Stop::Chip(item.id),
                    self.on_stop.as_ref(),
                ));
            fade_in(chip, ("activity-chip-enter", key_of(item.id)), t)
        });
        let shown = self.chips_shown.clone();
        div()
            .flex()
            .flex_wrap()
            .flex_shrink(CHIPS_SHRINK)
            .min_w_0()
            .max_w(relative(CHIPS_SHARE))
            .h(px(button::BUTTON_HEIGHT))
            .overflow_hidden()
            .items_center()
            .gap(t.spacing.xs)
            .children(chips)
            .when_some(shown, |chips, shown| {
                chips.on_children_prepainted(move |bounds, _, _| {
                    shown.set(Some(fitting(&bounds)));
                })
            })
    }

    fn all_button(&self, t: &Theme) -> Option<impl IntoElement + use<>> {
        let count = self.items.len();
        (count >= 2).then(|| {
            let face = Face {
                id: "activity-all".into(),
                label: t!("activity-all", count = count).into(),
                glyph: None,
                key: self.all_key.clone(),
                is_selected: self.selected == Some(Stop::All),
                is_chip: false,
                tone: Tone::Neutral,
            };
            button::render(t, face, Stop::All, self.on_stop.as_ref())
        })
    }
}

fn fitting(bounds: &[Bounds<Pixels>]) -> usize {
    let Some(first) = bounds.first() else {
        return 0;
    };
    bounds
        .iter()
        .take_while(|chip| {
            chip.top() < first.top() + chip.size.height / 2. && chip.size.width >= px(MIN_CHIP)
        })
        .count()
}

impl ActivityStrip {
    fn band(&self, t: &Theme, primary: &ActivityItem) -> impl IntoElement + use<> {
        let primary_children = self.primary_children(t, primary);
        let chips = if self.items.len() > 1 {
            Some(self.chips(t))
        } else {
            if let Some(shown) = &self.chips_shown {
                shown.set(Some(0));
            }
            None
        };
        let is_ringed = self.is_focused && self.selected.is_none();
        let band = div()
            .id("activity-band")
            .aria_selected(is_ringed)
            .test_support()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(t.spacing.md)
            .px(t.spacing.md)
            .rounded(t.radii.lg)
            .border_1()
            .border_color(t.surfaces.card_edge)
            .bg(t.surfaces.card)
            .overflow_hidden()
            .children(fill(t, primary))
            .children(progress_bar(t, primary))
            .children(primary_children)
            .children(chips)
            .children(self.all_button(t));
        button::ring(t, band, is_ringed)
    }
}

impl RenderOnce for ActivityStrip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let Some(primary) = self.items.first().cloned() else {
            return div().into_any_element();
        };
        let band = self.band(&t, &primary);
        let id = if self.is_leaving {
            "activity-strip-leaving"
        } else {
            "activity-strip"
        };
        let row = div()
            .id(id)
            .role(Role::Group)
            .aria_label(tr("activity-strip"))
            .test_support()
            .relative()
            .flex()
            .flex_none()
            .h(t.spacing.fkey_height)
            .px(t.spacing.xs * 2.)
            .py(t.spacing.xs)
            .text_size(t.typography.body)
            .text_color(t.colors.text)
            .when_some(self.on_hover, |row, handler| {
                row.on_hover(move |is_hovered, window, cx| handler(*is_hovered, window, cx))
            })
            .child(band);
        if self.is_leaving {
            fade_away(row, "activity-strip-leave", &t)
        } else {
            fade_in(row, "activity-strip-enter", &t)
        }
    }
}
