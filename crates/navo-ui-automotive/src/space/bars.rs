mod file;

use std::sync::Arc;

use gpui_kit::base::{TestSupportExt, TestTextExt};
use gpui_kit::{RenderOnce, Role, pattern_slash, relative};
use navo_automotive::space::{Kind, Region, RegionBudget, region_budget};
use navo_l10n::{t, tr};

pub use file::{FileBytes, FileBytesBar, FilePart};

use navo_ui::format;
use navo_ui::prelude::*;
use navo_ui::primitives::{IconName, icon};
use navo_ui::tokens::{self, MemKind, Theme};

const BAR_HEIGHT: f32 = 14.;
const THIN_BAR_HEIGHT: f32 = 6.;
const SWATCH: f32 = 10.;
const BADGE_ICON: f32 = 12.;
const LOW_HEADROOM_PCT: f64 = 10.;
const SHOWN_KINDS: usize = 5;

pub(super) fn percent_text(used: u64, total: u64) -> String {
    if used == 0 {
        return "0".into();
    }
    if total == 0 {
        return "100".into();
    }
    match u128::from(used) * 100 / u128::from(total) {
        0 => "<1".into(),
        whole => whole.to_string(),
    }
}

fn taken_percent_text(used: u64, reserved: u64, total: u64) -> String {
    let taken = u128::from(used) + u128::from(reserved);
    if taken == 0 {
        return "0".into();
    }
    if total == 0 {
        return "100".into();
    }
    let total_wide = u128::from(total);
    if taken > total_wide {
        let whole = taken.saturating_mul(100) / total_wide;
        return if whole <= 100 {
            ">100".into()
        } else {
            whole.to_string()
        };
    }
    match taken.saturating_mul(100) / total_wide {
        0 => "<1".into(),
        whole => whole.to_string(),
    }
}

fn sized_total(region: &Region) -> Option<u64> {
    region.total.filter(|total| *total > 0)
}

fn is_overflowing(region: &Region, budget: &RegionBudget) -> bool {
    sized_total(region).is_some() && budget.overflow
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Part {
    Kind(usize),
    Fill,
    Reserved,
}

pub(super) fn bar_parts(region: &Region) -> Vec<(Part, f64)> {
    let shown = region.by_kind[..SHOWN_KINDS]
        .iter()
        .fold(0u64, |sum, bytes| sum.saturating_add(*bytes));
    let fill = region.by_kind[Kind::Fill.index()];
    let reserved = region.reserved.filter(|_| sized_total(region).is_some());
    let reserved = reserved.unwrap_or_default();
    let taken = shown.saturating_add(fill).saturating_add(reserved);
    let whole = sized_total(region).unwrap_or(taken).max(taken).max(1) as f64;
    let kinds = (0..SHOWN_KINDS).map(|index| (Part::Kind(index), region.by_kind[index]));
    kinds
        .chain([(Part::Fill, fill), (Part::Reserved, reserved)])
        .filter(|(_, bytes)| *bytes > 0)
        .map(|(part, bytes)| (part, bytes as f64 / whole))
        .collect()
}

#[cfg(test)]
pub(super) fn usage_label(region: &Region) -> String {
    usage_label_for(region, &region_budget(region))
}

fn usage_label_for(region: &Region, budget: &RegionBudget) -> String {
    let name = region.name.clone();
    if let Some(total) = sized_total(region) {
        if budget.overflow {
            return t!(
                "space-usage-label-overflow",
                name = name,
                percent = taken_percent_text(region.used, budget.reserved, total),
                overflow = format::size(budget.overflow_bytes)
            );
        }
        if let Some(free) = budget.free {
            return t!(
                "space-usage-label",
                name = name,
                percent = percent_text(region.used, total),
                free = format::size(free)
            );
        }
    }
    if region.total == Some(0) {
        t!(
            "space-usage-label-sizeless",
            name = name,
            used = format::size(region.used)
        )
    } else {
        t!(
            "space-usage-label-unknown",
            name = name,
            used = format::size(region.used)
        )
    }
}

pub(super) fn usage_lines(region: &Region, reserved: Option<u64>) -> Vec<String> {
    let used = format::size(region.used);
    let Some(total) = sized_total(region) else {
        let used_line = t!("space-usage-used", used = used);
        return if region.total == Some(0) {
            vec![used_line]
        } else {
            vec![used_line, tr("space-usage-unknown")]
        };
    };
    let budget = region_budget(region);
    let total_text = format::size(total);
    let reserved = reserved.filter(|reserved| *reserved > 0);
    if budget.overflow {
        let overflow = format::size(budget.overflow_bytes);
        return vec![match reserved {
            Some(reserved) => t!(
                "space-usage-line-overflow-reserved",
                used = used,
                reserved = format::size(reserved),
                overflow = overflow,
                total = total_text
            ),
            None => t!(
                "space-usage-line-overflow",
                used = used,
                overflow = overflow,
                total = total_text
            ),
        }];
    }
    let free = format::size(budget.free.unwrap_or(0));
    vec![match reserved {
        Some(reserved) => t!(
            "space-usage-line-reserved",
            used = used,
            free = free,
            reserved = format::size(reserved),
            total = total_text
        ),
        None => t!(
            "space-usage-line",
            used = used,
            free = free,
            total = total_text
        ),
    }]
}

fn kind_colours(t: &Theme, index: usize) -> MemKind {
    t.mem.kinds()[index].1
}

pub(super) fn segment(share: f64, color: Hsla) -> Div {
    div()
        .h_full()
        .flex_none()
        .w(relative(share.clamp(0., 1.) as f32))
        .min_w(px(1.))
        .bg(color)
}

fn hatch(t: &Theme) -> Div {
    div()
        .size_full()
        .bg(pattern_slash(t.mem.fill.strong, 1., 3.))
}

fn fill_segment(t: &Theme, share: f64) -> Div {
    segment(share, t.mem.fill.tint).child(hatch(t))
}

fn reserved_hatch(t: &Theme) -> Div {
    div().size_full().bg(pattern_slash(t.mem.free_line, 1., 4.))
}

fn reserved_segment(t: &Theme, share: f64) -> Div {
    segment(share, t.mem.free).child(reserved_hatch(t))
}

fn overflow_badge(
    t: &Theme,
    parent: &Arc<ElementId>,
    region: &Region,
    budget: &RegionBudget,
    total: u64,
) -> AnyElement {
    let text = t!(
        "space-budget-overflow",
        overflow = format::size(budget.overflow_bytes),
        percent = taken_percent_text(region.used, budget.reserved, total)
    );
    div()
        .id(ElementId::NamedChild(Arc::clone(parent), "overflow".into()))
        .role(Role::Label)
        .aria_label(text.clone())
        .test_support()
        .flex()
        .items_center()
        .gap(t.spacing.xxs)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.mark)
        .child(icon(IconName::TriangleAlert, px(BADGE_ICON), t.colors.mark))
        .child(text.clone().test_text(text))
        .into_any_element()
}

fn headroom_note(
    t: &Theme,
    parent: &Arc<ElementId>,
    budget: &RegionBudget,
    total: u64,
) -> AnyElement {
    let free = budget.free.unwrap_or(0);
    let text = t!(
        "space-budget-headroom",
        free = format::size(free),
        percent = percent_text(free, total)
    );
    let color = if budget.free_pct.is_some_and(|pct| pct < LOW_HEADROOM_PCT) {
        t.colors.warn
    } else {
        t.colors.muted
    };
    div()
        .id(ElementId::NamedChild(Arc::clone(parent), "headroom".into()))
        .role(Role::Label)
        .aria_label(text.clone())
        .test_support()
        .text_color(color)
        .child(text.clone().test_text(text))
        .into_any_element()
}

fn gap_note(t: &Theme, parent: &Arc<ElementId>, budget: &RegionBudget) -> Option<AnyElement> {
    let span = (budget.gap_count > 0)
        .then_some(budget.largest_free_span)
        .flatten()?;
    let text = t!(
        "space-budget-largest-gap",
        size = format::size(span.size),
        count = budget.gap_count as i64
    );
    Some(
        div()
            .id(ElementId::NamedChild(Arc::clone(parent), "gap".into()))
            .role(Role::Label)
            .aria_label(text.clone())
            .test_support()
            .text_color(t.colors.muted)
            .child(text.clone().test_text(text))
            .into_any_element(),
    )
}

fn budget_metrics(
    t: &Theme,
    parent_id: &ElementId,
    region: &Region,
    budget: &RegionBudget,
) -> Option<Div> {
    let mut items: Vec<AnyElement> = Vec::new();
    let parent = Arc::new(parent_id.clone());
    if let Some(total) = sized_total(region) {
        items.push(if budget.overflow {
            overflow_badge(t, &parent, region, budget, total)
        } else {
            headroom_note(t, &parent, budget, total)
        });
    }
    if let Some(gap) = gap_note(t, &parent, budget) {
        items.push(gap);
    }
    (!items.is_empty()).then(|| {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(t.spacing.md)
            .gap_y(t.spacing.xxs)
            .text_size(t.typography.tiny)
            .children(items)
    })
}

#[derive(IntoElement)]
pub struct UsageBar {
    id: ElementId,
    region: Region,
    budget: RegionBudget,
}

impl UsageBar {
    pub fn new(id: impl Into<ElementId>, region: &Region) -> Self {
        let budget = region_budget(region);
        Self {
            id: id.into(),
            region: Region {
                blocks: Vec::new(),
                ..region.clone()
            },
            budget,
        }
    }
}

impl RenderOnce for UsageBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let region = &self.region;
        let known = sized_total(region).is_some();
        let overflow = is_overflowing(region, &self.budget);
        let track = div()
            .id(self.id.clone())
            .role(Role::ProgressIndicator)
            .aria_label(usage_label_for(region, &self.budget))
            .test_support()
            .flex()
            .w_full()
            .overflow_hidden()
            .rounded(t.radii.xs);
        let track = if known {
            track
                .h(px(BAR_HEIGHT))
                .border_1()
                .border_color(if overflow {
                    t.colors.mark
                } else {
                    t.mem.free_line
                })
                .bg(t.mem.free)
        } else {
            track.h(px(THIN_BAR_HEIGHT))
        };
        let track = bar_parts(region)
            .into_iter()
            .fold(track, |bar, (part, share)| match part {
                Part::Kind(index) => bar.child(segment(share, kind_colours(&t, index).strong)),
                Part::Fill => bar.child(fill_segment(&t, share)),
                Part::Reserved => bar.child(reserved_segment(&t, share)),
            });
        let metrics = budget_metrics(&t, &self.id, region, &self.budget);
        div()
            .flex()
            .flex_col()
            .gap(t.spacing.xxs)
            .child(track)
            .children(metrics)
    }
}

#[derive(IntoElement)]
pub struct UsageLine {
    lines: Vec<String>,
}

impl UsageLine {
    pub fn new(region: &Region, reserved: Option<u64>) -> Self {
        Self {
            lines: usage_lines(region, reserved),
        }
    }
}

impl RenderOnce for UsageLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        div()
            .flex()
            .flex_col()
            .text_size(t.typography.small)
            .text_color(t.colors.muted)
            .children(self.lines.into_iter().map(|line| div().child(line)))
    }
}

#[derive(IntoElement)]
pub struct RegionHead {
    name: SharedString,
    figure: String,
    overflow: bool,
}

impl RegionHead {
    pub fn new(region: &Region) -> Self {
        let budget = region_budget(region);
        let overflow = is_overflowing(region, &budget);
        let figure = match sized_total(region) {
            Some(total) if overflow => t!(
                "viewer-space-share",
                percent = taken_percent_text(region.used, budget.reserved, total)
            ),
            Some(total) => t!(
                "viewer-space-share",
                percent = percent_text(region.used, total)
            ),
            None => format::size(region.used),
        };
        Self {
            name: region.name.clone().into(),
            figure,
            overflow,
        }
    }
}

impl RenderOnce for RegionHead {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .truncate()
                    .text_size(t.typography.small)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.name),
            )
            .child(
                div()
                    .text_size(t.typography.body * 2.)
                    .font_family(t.typography.numbers_font.clone())
                    .font_features(t.typography.numbers_font_features)
                    .when(self.overflow, |el| el.text_color(t.colors.mark))
                    .child(self.figure),
            )
    }
}

pub(super) fn swatch(t: &Theme, color: Hsla, outlined: bool) -> Div {
    let dot = div()
        .flex_none()
        .size(px(SWATCH))
        .rounded(t.radii.xs)
        .bg(color);
    if outlined {
        dot.border_1().border_color(t.mem.free_line)
    } else {
        dot
    }
}

#[derive(IntoElement, Default)]
pub struct Legend {
    fill: bool,
    reserved: bool,
}

impl Legend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_fill(mut self, fill: bool) -> Self {
        self.fill = fill;
        self
    }

    pub fn with_reserved(mut self, reserved: bool) -> Self {
        self.reserved = reserved;
        self
    }
}

const KIND_TEXTS: [&str; 6] = [
    "space-kind-code",
    "space-kind-rodata",
    "space-kind-data",
    "space-kind-bss",
    "space-kind-other",
    "space-kind-fill",
];

impl RenderOnce for Legend {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let entry = |dot: Div, text: &str| {
            div()
                .flex()
                .items_center()
                .gap(t.spacing.xs)
                .child(dot)
                .child(tr(text))
        };
        let kinds = (0..SHOWN_KINDS).map(|index| {
            entry(
                swatch(&t, kind_colours(&t, index).strong, false),
                KIND_TEXTS[index],
            )
        });
        div()
            .id("space-legend")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(t.spacing.lg)
            .gap_y(t.spacing.xs)
            .text_size(t.typography.small)
            .text_color(t.colors.muted)
            .children(kinds)
            .when(self.fill, |row| {
                let dot = swatch(&t, t.mem.fill.tint, true)
                    .overflow_hidden()
                    .child(hatch(&t));
                row.child(entry(dot, KIND_TEXTS[Kind::Fill.index()]))
            })
            .when(self.reserved, |row| {
                let dot = swatch(&t, t.mem.free, true)
                    .overflow_hidden()
                    .child(reserved_hatch(&t));
                row.child(entry(dot, "space-kind-reserved"))
            })
            .child(entry(swatch(&t, t.mem.free, true), "space-kind-free"))
    }
}

#[cfg(test)]
mod tests;
