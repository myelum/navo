//! View rendering for the Keyboard & Shortcuts page: filter chips, list, inline conflict banner,
//! and responsive shortcut inspector split.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::{Focusable, Role, Toggled, WeakEntity, canvas};
use navo_l10n::{t, tr};

use super::inspector;
use super::model::{Line, Row, ShortcutFilter, area_label, scope_label};
use super::notice::{banner, footer, inline_conflict};
use super::page::{ShortcutsPage, Stage};
use super::{CONTEXT, Cancel, NextRow, PreviousRow, Record, Reset};
use crate::commands::shown;
use crate::prelude::*;
use crate::primitives::{Button, IconButton, IconName, Kbd, RowSemantics, TextField, VirtualList};
use crate::tokens::{self, Theme};

const ROW: f32 = 44.;
const MARK: f32 = 6.;
const CHIP: f32 = 20.;
const STACK_BELOW: f32 = 680.;
const TINT_ALPHA: f32 = 0.10;

struct Shown {
    rows: Rc<[Row]>,
    lines: Rc<[Line]>,
    selected: Option<&'static str>,
    stage: Stage,
    page: WeakEntity<ShortcutsPage>,
}

fn named(prefix: &str, name: &str) -> ElementId {
    ElementId::Name(format!("{prefix}-{name}").into())
}

fn chip(t: &Theme, text: String, is_new: bool) -> Div {
    let (edge, color) = if is_new {
        (t.colors.accent, t.colors.accent_text)
    } else {
        (t.colors.line, t.colors.muted)
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(CHIP))
        .px(t.spacing.sm)
        .rounded(t.radii.sm)
        .border_1()
        .border_color(edge)
        .font_family(t.typography.mono_font.clone())
        .text_size(t.typography.key)
        .text_color(color)
        .child(text)
}

fn quiet(t: &Theme, text: String) -> Div {
    div()
        .flex_none()
        .text_size(t.typography.small)
        .text_color(t.colors.faint)
        .child(text)
}

fn keys_of(t: &Theme, shown_page: &Shown, row: &Row) -> Vec<AnyElement> {
    let name = row.spec.name;
    if shown_page.stage == Stage::Recording(row.spec) {
        let waiting =
            chip(t, "Press a key…".to_owned(), true).font_family(t.typography.ui_font.clone());
        return vec![waiting.into_any_element()];
    }
    let proposed = shown_page
        .stage
        .pending()
        .filter(|pending| pending.spec.name == name)
        .and_then(|pending| pending.keys.clone());
    let (keys, is_new) = match proposed {
        Some(keys) => (keys, true),
        None => (row.keys.clone(), false),
    };
    if keys.is_empty() {
        return vec![quiet(t, tr("shortcuts-unbound")).into_any_element()];
    }
    keys.iter()
        .enumerate()
        .map(
            |(index, key)| match Kbd::new(("key", index), key).filter(|_| !is_new) {
                Some(kbd) => kbd.into_any_element(),
                None => {
                    chip(t, shown(key).unwrap_or_else(|| key.clone()), is_new).into_any_element()
                }
            },
        )
        .collect()
}

fn title(t: &Theme, row: &Row) -> Div {
    let name = row.spec.name;
    let mark = row.is_changed.then(|| {
        div()
            .id(named("shortcut-changed", name))
            .role(Role::Note)
            .aria_label("Changed")
            .test_support()
            .flex_none()
            .size(px(MARK))
            .rounded(t.radii.full)
            .bg(t.colors.accent)
    });
    let scope = div()
        .flex_none()
        .px(t.spacing.xs)
        .rounded(t.radii.xs)
        .border_1()
        .border_color(t.colors.line)
        .bg(t.surfaces.field)
        .text_size(t.typography.tiny)
        .text_color(t.colors.muted)
        .child(scope_label(row.spec.context));
    let label = div()
        .flex()
        .items_center()
        .gap(t.spacing.sm)
        .child(
            div()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(tr(row.spec.label)),
        )
        .child(scope)
        .children(mark);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(label)
        .child(
            div()
                .truncate()
                .font_family(t.typography.mono_font.clone())
                .text_size(t.typography.small)
                .text_color(t.colors.muted)
                .child(name),
        )
}

fn reset_button(page: &WeakEntity<ShortcutsPage>, name: &'static str) -> IconButton {
    let page = page.clone();
    IconButton::new(
        named("shortcut-reset", name),
        IconName::RotateCcw,
        "Reset to the default key",
    )
    .on_click(move |_, _, cx| {
        cx.stop_propagation();
        let _ = page.update(cx, |page, cx| {
            page.select(name, cx);
            page.reset(cx);
        });
    })
}

fn command_line(t: &Theme, shown_page: &Shown, row: &Row) -> AnyElement {
    let name = row.spec.name;
    let is_selected = shown_page.selected == Some(name);
    let has_conflict = matches!(
        &shown_page.stage,
        Stage::Conflict(pending, _) if pending.spec.name == name
    );
    let theme = t.selected_content(is_selected && !has_conflict);
    let t = &theme;
    let page = shown_page.page.clone();
    let border = if has_conflict {
        t.colors.warn
    } else if is_selected {
        t.colors.accent
    } else {
        gpui_kit::transparent_black()
    };
    div()
        .id(named("shortcut", name))
        .role(Role::Button)
        .aria_label(tr(row.spec.label))
        .aria_selected(is_selected)
        .test_support()
        .flex()
        .items_center()
        .gap(t.spacing.lg)
        .size_full()
        .mr(t.spacing.xxl)
        .px(t.spacing.lg)
        .rounded(t.radii.md)
        .border_1()
        .border_color(border)
        .cursor_pointer()
        .when(has_conflict, |line| {
            line.bg(t.colors.warn.opacity(TINT_ALPHA))
        })
        .when(is_selected && !has_conflict, |line| {
            line.bg(t.colors.selection)
                .text_color(t.colors.on_selection)
        })
        .when(!is_selected && !has_conflict, |line| {
            line.hover(|line| line.bg(t.colors.hover))
        })
        .child(title(t, row))
        .child(
            div()
                .flex()
                .flex_none()
                .gap(t.spacing.xs)
                .children(keys_of(t, shown_page, row)),
        )
        .children(row.is_changed.then(|| reset_button(&shown_page.page, name)))
        .on_click(move |_, window, cx| {
            let _ = page.update(cx, |page, cx| {
                page.select(name, cx);
                page.start_recording(cx);
                window.focus(&page.focus_handle(cx), cx);
            });
        })
        .into_any_element()
}

fn area_line(t: &Theme, area: &str) -> AnyElement {
    div()
        .flex()
        .items_end()
        .size_full()
        .mr(t.spacing.xxl)
        .px(t.spacing.lg)
        .pb(t.spacing.xs)
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .font_weight(FontWeight::SEMIBOLD)
        .child(area_label(area))
        .into_any_element()
}

fn lines_in(shown_page: &Shown, range: Range<usize>, cx: &App) -> Vec<AnyElement> {
    let t = tokens::current(cx);
    range
        .filter_map(|index| shown_page.lines.get(index))
        .map(|line| match line {
            Line::Area(area) => area_line(t, area),
            Line::Row(row) => match shown_page.rows.get(*row) {
                Some(row) => command_line(t, shown_page, row),
                None => div().into_any_element(),
            },
        })
        .collect()
}

fn describe(shown_page: &Shown, index: usize) -> RowSemantics {
    let row = match shown_page.lines.get(index) {
        Some(Line::Row(row)) => shown_page.rows.get(*row),
        _ => None,
    };
    RowSemantics {
        label: row.map(|row| tr(row.spec.label).into()),
        is_selected: row.map(|row| shown_page.selected == Some(row.spec.name)),
        is_active_descendant: row.is_some_and(|row| shown_page.selected == Some(row.spec.name)),
    }
}

fn list(page: &ShortcutsPage, cx: &Context<ShortcutsPage>) -> VirtualList {
    let shown_page = Rc::new(Shown {
        rows: page.rows.clone(),
        lines: page.lines.clone(),
        selected: page.selected,
        stage: page.stage.clone(),
        page: cx.weak_entity(),
    });
    let described = shown_page.clone();
    VirtualList::new(
        "shortcuts-list",
        page.lines.len(),
        &page.scroll,
        move |range, _, cx| lines_in(&shown_page, range, cx),
    )
    .row_height(px(ROW))
    .label("Shortcuts")
    .describe_rows(move |index| describe(&described, index))
}

struct ChipSpec {
    id: &'static str,
    label: String,
    target: ShortcutFilter,
    show_dot: bool,
}

fn filter_chip(
    t: &Theme,
    spec: ChipSpec,
    active: ShortcutFilter,
    cx: &Context<ShortcutsPage>,
) -> AnyElement {
    let is_active = spec.target == active;
    let theme = t.selected_content(is_active);
    let (bg, edge, text_color) = if is_active {
        (
            theme.colors.selection,
            theme.colors.accent,
            theme.colors.accent_text,
        )
    } else {
        (t.surfaces.field, t.surfaces.card_edge, t.colors.muted)
    };
    let dot = spec.show_dot.then(|| {
        div()
            .flex_none()
            .size(px(MARK))
            .rounded(t.radii.full)
            .bg(theme.colors.accent)
    });
    let target = spec.target;
    div()
        .id(spec.id)
        .role(Role::Button)
        .aria_label(spec.label.clone())
        .aria_selected(is_active)
        .aria_toggled(if is_active {
            Toggled::True
        } else {
            Toggled::False
        })
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.xs)
        .px(t.spacing.md)
        .py(t.spacing.xxs)
        .rounded(t.radii.pill)
        .border_1()
        .border_color(edge)
        .bg(bg)
        .text_size(t.typography.small)
        .text_color(text_color)
        .when(is_active, |chip| chip.font_weight(FontWeight::MEDIUM))
        .cursor_pointer()
        .when(!is_active, |chip| {
            chip.hover(|chip| chip.bg(t.colors.hover).text_color(t.colors.text))
        })
        .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
            page.set_filter(target, cx);
            window.focus(&page.focus_handle(cx), cx);
        }))
        .children(dot)
        .child(spec.label)
        .into_any_element()
}

fn filter_bar(t: &Theme, page: &ShortcutsPage, cx: &Context<ShortcutsPage>) -> Div {
    let counts = page.filter_counts();
    let specs = [
        ChipSpec {
            id: "shortcuts-filter-all",
            label: t!("shortcuts-filter-all", count = counts.all as i64),
            target: ShortcutFilter::All,
            show_dot: false,
        },
        ChipSpec {
            id: "shortcuts-filter-customised",
            label: t!(
                "shortcuts-filter-customised",
                count = counts.customised as i64
            ),
            target: ShortcutFilter::Customised,
            show_dot: true,
        },
        ChipSpec {
            id: "shortcuts-filter-unbound",
            label: t!("shortcuts-filter-unbound", count = counts.unbound as i64),
            target: ShortcutFilter::Unbound,
            show_dot: false,
        },
    ];
    let chips = div()
        .id("shortcuts-filter-bar")
        .role(Role::Group)
        .aria_label(tr("shortcuts-filter-group"))
        .test_support()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(t.spacing.xs)
        .children(
            specs
                .into_iter()
                .map(|spec| filter_chip(t, spec, page.filter, cx)),
        );
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(t.spacing.sm)
        .px(t.spacing.xl)
        .pt(t.spacing.lg)
        .pb(t.spacing.md)
        .child(TextField::new(
            "shortcuts-search",
            &page.search,
            "Search shortcuts",
        ))
        .child(chips)
}

fn empty_state(t: &Theme, cx: &Context<ShortcutsPage>) -> AnyElement {
    let clear = Button::new("shortcuts-clear-filter", tr("shortcuts-clear-filter")).on_click(
        cx.listener(|page, _: &ClickEvent, window, cx| {
            page.clear_filter(window, cx);
            window.focus(&page.focus_handle(cx), cx);
        }),
    );
    div()
        .id("shortcuts-empty")
        .role(Role::Status)
        .aria_label(tr("shortcuts-empty-filter"))
        .test_support()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(t.spacing.md)
        .p(t.spacing.xxl)
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .child(tr("shortcuts-empty-filter"))
        .child(clear)
        .into_any_element()
}

pub(super) fn render(
    page: &ShortcutsPage,
    window: &mut Window,
    cx: &mut Context<ShortcutsPage>,
) -> impl IntoElement + use<> {
    let t = tokens::current(cx).clone();
    let can_cancel = matches!(page.stage, Stage::Recording(_) | Stage::Conflict(..));
    let width = window.use_keyed_state("shortcuts-split", cx, |window, _| {
        window.viewport_size().width
    });
    let is_stacked = *width.read(cx) < px(STACK_BELOW);
    let measure = canvas(
        move |bounds, window, cx| {
            let now = bounds.size.width;
            let flips = (now < px(STACK_BELOW)) != is_stacked;
            width.update(cx, |w, _| *w = now);
            if flips {
                window.refresh();
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_full();
    let conflict = match &page.stage {
        Stage::Conflict(_, conflict) => Some(inline_conflict(&t, conflict, cx)),
        _ => None,
    };
    let list_body = if page.lines.is_empty() {
        empty_state(&t, cx)
    } else {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px(t.spacing.md)
            .child(list(page, cx))
            .into_any_element()
    };
    let left_column = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .children(page.problem.as_ref().map(|problem| banner(&t, problem, cx)))
        .child(filter_bar(&t, page, cx))
        .children(conflict)
        .child(list_body)
        .children(footer(&t, &page.stage, cx));
    div()
        .id("shortcuts-page")
        .key_context(CONTEXT)
        .role(Role::Group)
        .aria_label("Shortcuts")
        .test_support()
        .on_action(cx.listener(|page, _: &PreviousRow, _, cx| page.step(false, cx)))
        .on_action(cx.listener(|page, _: &NextRow, _, cx| page.step(true, cx)))
        .on_action(cx.listener(|page, _: &Record, _, cx| page.confirm(cx)))
        .on_action(cx.listener(|page, _: &Reset, _, cx| page.reset(cx)))
        .when(can_cancel, |root| {
            root.on_action(cx.listener(|page, _: &Cancel, _, cx| page.cancel(cx)))
        })
        .relative()
        .flex()
        .when(is_stacked, |root| root.flex_col())
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(measure)
        .child(left_column)
        .children(inspector::panel(page, &t, is_stacked, cx))
}
