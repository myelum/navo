//! Settings page list assembly, section/group headings, status lines, and shared `Look` state.

use gpui_kit::base::TestSupportExt;
use gpui_kit::{Corners, Entity, Role, ScrollHandle};

use super::fields::{COLOR_THEMES, Choice, FIELDS, Field, Section};
use super::find::{Filter, Line, lines};
use super::git_page::GitPage;
use super::index_page;
use super::inspector::{self, Layout};
use super::row_state;
use super::search_page::{self, SearchPage};
use super::stops::InspectorStops;
use super::values::Values;
use super::{Handler, SheetEvent};
use crate::chrome_texture::{ChromeLayerSpec, ChromeSurface, chrome_layer};
use crate::commands::{CommandSpec, Keymap};
use crate::prelude::*;
use crate::primitives::Kbd;
use crate::primitives::popup_menu::PopupMenu;
use crate::shortcuts;
use crate::tokens::{ChromeTexture, Mode, Theme};
use crate::window_view::UpdateView;

pub(super) use super::rows::{row, row_frame, row_label, spoken};

const NO_MATCH: &str = "No setting matches";
pub(super) const DIMMED: f32 = 0.45;
const HERO_MIN_HEIGHT: f32 = 76.;
const HERO_SWATCH: f32 = 10.;

pub(super) struct Look<'a> {
    pub theme: &'a Theme,
    pub values: &'a Values,
    pub row: usize,
    pub filter: &'a Filter,
    pub diagnostics: &'a [super::DiagnosticRow],
    pub diagnostics_open: bool,
    pub selected_diagnostic: Option<usize>,
    pub version: &'a SharedString,
    pub update: &'a UpdateView,
    pub restart_offered: bool,
    pub rollback: &'a super::RollbackState,
    pub page: &'a SearchPage,
    pub git: &'a GitPage,
    pub index: &'a super::IndexProgress,
    pub keymap: &'a Keymap,
    pub send: Option<Handler>,
    pub summon_key_taken: bool,
    pub clipboard_key_taken: bool,
    pub automotive_restart_needed: bool,
    pub confirming_terminal_off: bool,
    pub menus: &'a [(Field, Entity<PopupMenu>)],
    pub layout: Layout,
    pub stops: &'a InspectorStops,
}

/// False for a row whose controlling setting is off, or the update check on a copy that
/// cannot update.
pub(super) fn is_row_enabled(values: &Values, update: &UpdateView, field: Field) -> bool {
    values.is_enabled(field) && !(field == Field::CheckUpdates && *update == UpdateView::Hidden)
}

impl Look<'_> {
    pub(super) fn is_enabled(&self, field: Field) -> bool {
        is_row_enabled(self.values, self.update, field)
    }

    pub(super) fn menu(&self, field: Field) -> Option<&Entity<PopupMenu>> {
        self.menus
            .iter()
            .find(|(item, _)| *item == field)
            .map(|(_, menu)| menu)
    }
}

pub(super) fn send_on_click<E: StatefulInteractiveElement>(
    element: E,
    send: Option<&Handler>,
    event: SheetEvent,
) -> E {
    let Some(send) = send.cloned() else {
        return element;
    };
    element.on_click(move |_, window, cx| send(&event, window, cx))
}

pub(super) fn select_on_click<E: StatefulInteractiveElement>(
    element: E,
    send: Option<&Handler>,
    row: usize,
) -> E {
    send_on_click(element, send, SheetEvent::Select(row))
}

pub(super) fn error_line(t: &Theme, message: SharedString) -> impl IntoElement {
    div()
        .id("settings-error")
        .role(Role::Alert)
        .aria_label(message.clone())
        .test_support()
        .flex_none()
        .mx(t.spacing.xl)
        .mt(t.spacing.md)
        .text_size(t.typography.small)
        .text_color(t.colors.mark)
        .child(message)
}

/// A neutral notice line in the sheet: muted text, not the error alert slot.
pub(super) fn notice_line(t: &Theme, message: SharedString) -> impl IntoElement {
    div()
        .id("settings-notice")
        .role(Role::Status)
        .aria_label(message.clone())
        .test_support()
        .flex_none()
        .mx(t.spacing.xl)
        .mt(t.spacing.md)
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .child(message)
}

fn group_heading(t: &Theme, label: &'static str) -> AnyElement {
    div()
        .id(SharedString::from(format!(
            "settings-group-{}",
            label.to_lowercase()
        )))
        .role(Role::Heading)
        .aria_label(label)
        .test_support()
        .flex_none()
        .pl(px(row_state::GUTTER) + t.spacing.xl)
        .pt(t.spacing.md)
        .text_size(t.typography.tiny)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.muted)
        .child(label)
        .into_any_element()
}

pub(super) fn section_heading(t: &Theme, section: Section) -> AnyElement {
    div()
        .flex_none()
        .pl(px(row_state::GUTTER) + t.spacing.xl)
        .pt(t.spacing.lg)
        .pb(t.spacing.xs)
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .font_weight(FontWeight::SEMIBOLD)
        .child(section_label(section))
        .into_any_element()
}

fn no_match(t: &Theme) -> AnyElement {
    div()
        .id("settings-no-match")
        .role(Role::Status)
        .aria_label(NO_MATCH)
        .test_support()
        .flex_none()
        .px(t.spacing.xl)
        .py(t.spacing.lg)
        .text_color(t.colors.muted)
        .child(NO_MATCH)
        .into_any_element()
}

fn shortcut_line(look: &Look, rows: &[shortcuts::Row], spec: CommandSpec) -> AnyElement {
    let t = look.theme;
    let title: SharedString = navo_l10n::tr(spec.label).into();
    let kbd = rows
        .iter()
        .find(|row| row.spec.name == spec.name)
        .and_then(|row| row.keys.first())
        .and_then(|key| {
            Kbd::new(
                ElementId::Name(format!("settings-shortcut-key-{}", spec.name).into()),
                key,
            )
        });
    let line = row_frame(t, false)
        .id(ElementId::Name(
            format!("settings-shortcut-hit-{}", spec.name).into(),
        ))
        .role(Role::Button)
        .aria_label(title.clone())
        .test_support()
        .focusable()
        .cursor_pointer()
        .focus_visible(|row| row.border_color(t.colors.accent))
        .flex()
        .items_center()
        .gap_x(t.spacing.xl)
        .child(div().flex_none().w(px(row_state::GUTTER)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(row_label(t, look.filter, title)),
        )
        .children(kbd);
    send_on_click(line, look.send.as_ref(), SheetEvent::Shortcut(spec.name)).into_any_element()
}

fn push_row(
    rows: &mut Vec<AnyElement>,
    look: &Look,
    index: usize,
    inline: &mut Option<AnyElement>,
    cx: &App,
) {
    let Some(spec) = FIELDS.get(index) else {
        return;
    };
    rows.push(row(look, index, spec, cx));
    if index == look.row
        && let Some(card) = inline.take()
    {
        rows.push(card);
    }
}

/// Builds the local textured preview hero shown only on the Appearance page.
pub(super) fn appearance_hero(
    t: &Theme,
    layout: Layout,
    window: &Window,
    cx: &mut App,
) -> AnyElement {
    let inner_radius = (t.radii.card - px(1.)).max(px(0.));
    let texture = chrome_layer(
        ChromeLayerSpec {
            surface: ChromeSurface::SettingsHero,
            base_fill: t.surfaces.card,
            corners: Corners::all(inner_radius),
        },
        window,
        cx,
    );
    let (palette, summary, aria) = hero_labels(t);
    let is_narrow = layout == Layout::Narrow;
    let body = div()
        .relative()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(t.spacing.sm)
        .min_w_0()
        .min_h(px(HERO_MIN_HEIGHT))
        .when(is_narrow, |d| d.p(t.spacing.md))
        .when(!is_narrow, |d| d.p(t.spacing.lg))
        .child(hero_scrim(t, palette, summary))
        .child(hero_swatches(t));
    div()
        .id("settings-appearance-hero")
        .role(Role::Region)
        .aria_label(aria)
        .test_support()
        .relative()
        .flex_none()
        .min_w_0()
        .mt(t.spacing.sm)
        .mb(t.spacing.xs)
        .when(is_narrow, |d| d.mx(t.spacing.xs))
        .when(!is_narrow, |d| {
            d.ml(px(row_state::GUTTER) + t.spacing.xl).mr(t.spacing.xl)
        })
        .rounded(t.radii.card)
        .border_1()
        .border_color(t.surfaces.card_edge)
        .bg(t.surfaces.card)
        .overflow_hidden()
        .children(texture)
        .child(body)
        .into_any_element()
}

fn hero_labels(t: &Theme) -> (SharedString, SharedString, SharedString) {
    let palette = COLOR_THEMES
        .iter()
        .find(|choice| choice.toml == t.color_theme.toml())
        .map_or_else(|| SharedString::from(t.color_theme.toml()), Choice::text);
    let mode = navo_l10n::tr(match t.mode {
        Mode::Light => "settings-appearance-mode-light",
        Mode::Dark => "settings-appearance-mode-dark",
    });
    let texture = navo_l10n::tr(match t.chrome_texture.strength {
        ChromeTexture::Off => "settings-chrome-texture-off",
        ChromeTexture::Subtle => "settings-chrome-texture-subtle",
        ChromeTexture::Rich => "settings-chrome-texture-rich",
    });
    let summary = navo_l10n::t!(
        "settings-appearance-hero-summary",
        mode = mode.as_str(),
        texture = texture.as_str()
    );
    let aria = navo_l10n::t!(
        "settings-appearance-hero-label",
        palette = palette.as_ref(),
        summary = summary.as_str()
    );
    (palette, summary.into(), aria.into())
}

fn hero_scrim(t: &Theme, palette: SharedString, summary: SharedString) -> impl IntoElement {
    div()
        .id("settings-appearance-hero-scrim")
        .flex()
        .flex_col()
        .min_w_0()
        .max_w_full()
        .gap(t.spacing.xxs)
        .px(t.spacing.md)
        .py(t.spacing.sm)
        .rounded(t.radii.md)
        .bg(t.surfaces.card)
        .border_1()
        .border_color(t.surfaces.card_edge)
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(t.typography.brand_font.clone())
                .text_size(t.typography.body)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text)
                .child(palette),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(t.typography.small)
                .text_color(t.colors.muted)
                .child(summary),
        )
}

fn hero_swatches(t: &Theme) -> Div {
    let tokens = [t.colors.accent, t.colors.ok, t.colors.warn, t.colors.mark];
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.xs)
        .px(t.spacing.sm)
        .py(t.spacing.xs)
        .rounded(t.radii.md)
        .bg(t.surfaces.card)
        .border_1()
        .border_color(t.surfaces.card_edge)
        .children(
            tokens
                .into_iter()
                .map(|color| div().size(px(HERO_SWATCH)).rounded_full().bg(color)),
        )
}

pub(super) fn content(
    look: &Look,
    section: Section,
    mut hero: Option<AnyElement>,
    scroll: Option<&ScrollHandle>,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<> {
    let t = look.theme;
    let send = look.send.as_ref();
    let shown_lines = lines(look.filter, section);
    let shortcut_rows = if shown_lines
        .iter()
        .any(|line| matches!(line, Line::Shortcut(_)))
    {
        shortcuts::rows(look.keymap)
    } else {
        Vec::new()
    };
    let mut inline_inspector = (look.layout == Layout::Narrow)
        .then(|| inspector::details(look, window).map(|inner| inspector::inline_frame(t, inner)))
        .flatten();
    let mut rows: Vec<AnyElement> = Vec::new();
    for line in shown_lines {
        match line {
            Line::Section(page) => {
                rows.push(section_heading(t, page));
                if page == Section::Appearance
                    && let Some(banner) = hero.take()
                {
                    rows.push(banner);
                }
            }
            Line::Group(label) => rows.push(group_heading(t, label)),
            Line::Row(index) => push_row(&mut rows, look, index, &mut inline_inspector, cx),
            Line::Fold(fold) => {
                rows.push(super::fold::fold_line(look, fold));
                if fold == look.row
                    && let Some(card) = inline_inspector.take()
                {
                    rows.push(card);
                }
            }
            Line::Progress => rows.extend(index_page::progress_block(t, look.index, send)),
            Line::Service => rows.extend(search_page::service_block(t, *look.page, send)),
            Line::History => rows.extend(search_page::history_block(t, *look.page, send)),
            Line::Shortcut(spec) => rows.push(shortcut_line(look, &shortcut_rows, spec)),
        }
    }
    if is_page_shown(look, section, Section::Help) {
        rows.extend(super::help_page::render(look, cx));
    }
    if is_page_shown(look, section, Section::Diagnostics) {
        rows.extend(super::diagnostics_page::render(look));
    }
    if let Some(card) = inline_inspector.take() {
        rows.push(card);
    }
    if rows.is_empty() {
        rows.push(no_match(t));
    }
    let list = div()
        .id("settings-rows")
        .test_support()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .gap(t.spacing.xxs)
        .px(t.spacing.md)
        .pb(t.spacing.md)
        .overflow_y_scroll()
        .when_some(scroll, |list, scroll| list.track_scroll(scroll))
        .children(rows);
    inspector::Split {
        layout: look.layout,
        rows: list.into_any_element(),
        inspector: (look.layout != Layout::Narrow)
            .then(|| inspector::details(look, window))
            .flatten(),
    }
}

fn is_page_shown(look: &Look, section: Section, page: Section) -> bool {
    section == page || (!look.filter.is_empty() && look.filter.first_in(page).is_some())
}

pub(super) fn section_label(section: Section) -> SharedString {
    if section.is_translated() {
        navo_l10n::tr(section.label()).into()
    } else {
        section.label().into()
    }
}
