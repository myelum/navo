use std::cell::RefCell;
use std::ops::Range;

use gpui_kit::base::TestSupportExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, Div, FontWeight, HighlightStyle, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, Role, SharedString, Stateful, StatefulInteractiveElement, Styled,
    StyledText, div, px,
};
use navo_fs::{EntryKind, FsEntry};

use super::cloud_badge;
use super::git_cell::{self, GitSlot};
use super::widths::ColumnWidths;
use super::{ListParts, SortBy, kind};
use crate::name_match::{Needle, Scratch};
use crate::primitives::{IconName, folder_icon, icon};
use crate::tokens::Theme;
pub(crate) use sidewise_kit::row_look::{cursor_bar, inset_ring};

const HIDDEN_ICON_OPACITY: f32 = 0.55;

pub(super) struct RowLook<'a> {
    pub theme: &'a Theme,
    pub entry: &'a FsEntry,
    pub is_cursor: bool,
    pub is_marked: bool,
    pub is_active_pane: bool,
    pub parts: ListParts,
    pub widths: ColumnWidths,
    pub is_find: bool,
    pub needle: Option<&'a Needle>,
    pub git: Option<GitSlot<'a>>,
    pub note: Option<&'a SharedString>,
    /// The entry's display name, computed once per row by the caller.
    pub display: &'a str,
    /// The frame's clock and the localised "Yesterday", for the short dates.
    pub now: (i64, &'a str),
    /// The filter's fold buffers, shared by every visible row of one frame.
    pub scratch: &'a RefCell<Scratch>,
}

fn fixed_width(look: &RowLook, by: SortBy) -> Pixels {
    look.widths.of(by).unwrap_or_default()
}

pub(super) fn check_column(t: &Theme) -> Pixels {
    t.spacing.xxl + t.spacing.xxs
}

pub(super) fn columns(t: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(t.spacing.md)
        .mx(t.spacing.xs)
        .pl(t.rows.inset)
        .pr(t.spacing.xxl)
}

fn check_cell(look: &RowLook) -> Div {
    let t = look.theme;
    div()
        .w(check_column(t))
        .flex_none()
        .flex()
        .justify_center()
        .when(look.is_marked, |d| {
            d.child(icon(
                IconName::Check,
                t.spacing.icon - px(1.),
                t.colors.accent,
            ))
        })
}

fn right_cell(column: usize, width: Pixels, text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .id(("cell", column))
        .test_support()
        .w(width)
        .flex_none()
        .flex()
        .justify_end()
        .overflow_hidden()
        .child(
            div()
                .id(("cell-text", column))
                .test_support()
                .min_w_0()
                .truncate()
                .child(text.into()),
        )
}

/// What a name cell shows: the stem, which truncates, and the extension kept beside it. The
/// tail is empty for folders and while the Ext column shows the extension.
pub(super) fn name_parts<'a>(
    (stem, extension): (&'a str, &str),
    is_folder: bool,
    has_ext_column: bool,
) -> (&'a str, String) {
    let tail = if is_folder || has_ext_column || extension.is_empty() {
        String::new()
    } else {
        format!(".{extension}")
    };
    (stem, tail)
}

/// Finds the filter's first match in the name `full` and cuts it to the shown length
/// `text_len`. None when nothing shows.
pub(super) fn found_range(
    needle: &Needle,
    full: &str,
    text_len: usize,
    scratch: &mut Scratch,
) -> Option<Range<usize>> {
    let found = needle.find(full, scratch).unwrap_or(0..0);
    let range = found.start..found.end.min(text_len);
    (!range.is_empty()).then_some(range)
}

/// The match's part inside the stem and its part inside the extension after `stem_len`.
fn split_range(
    range: &Range<usize>,
    stem_len: usize,
) -> (Option<Range<usize>>, Option<Range<usize>>) {
    let in_stem = range.start..range.end.min(stem_len);
    let in_tail = range.start.max(stem_len) - stem_len..range.end.max(stem_len) - stem_len;
    (
        (!in_stem.is_empty()).then_some(in_stem),
        (!in_tail.is_empty()).then_some(in_tail),
    )
}

fn match_range(look: &RowLook, text_len: usize) -> Option<Range<usize>> {
    let needle = look.needle.filter(|_| !look.is_find)?;
    let mut scratch = look.scratch.borrow_mut();
    found_range(needle, look.display, text_len, &mut scratch)
}

fn highlighted(look: &RowLook, text: String, range: Option<Range<usize>>) -> AnyElement {
    let Some(range) = range else {
        return text.into_any_element();
    };
    let style = HighlightStyle {
        color: Some(look.theme.colors.accent_text),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    StyledText::new(text)
        .with_highlights(vec![(range, style)])
        .into_any_element()
}

fn name_label(look: &RowLook, (stem, tail): (&str, String)) -> impl IntoElement {
    let t = look.theme;
    let (in_stem, in_tail) = match_range(look, stem.len() + tail.len())
        .map_or((None, None), |range| split_range(&range, stem.len()));
    let tail_color = if look.is_marked {
        t.panes.mark_text
    } else {
        t.colors.muted
    };
    div()
        .id("find-name")
        .aria_label(format!("{stem}{tail}"))
        .test_support()
        .flex()
        .min_w_0()
        .overflow_hidden()
        .when(look.entry.kind == EntryKind::Folder, |d| {
            d.font_weight(FontWeight::MEDIUM)
        })
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(highlighted(look, stem.to_owned(), in_stem)),
        )
        .when(!tail.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .text_color(tail_color)
                    .child(highlighted(look, tail, in_tail)),
            )
        })
}

/// The opaque colour under the row, which rings the git mark so it reads on the folder: the
/// pane's ground with the row's wash composited over it.
fn row_ground(look: &RowLook) -> Hsla {
    let panes = &look.theme.panes;
    let ground = if look.is_active_pane {
        panes.active
    } else {
        panes.idle
    };
    if look.is_cursor && look.is_active_pane {
        ground.blend(panes.cursor)
    } else if look.is_marked {
        ground.blend(panes.mark)
    } else {
        ground
    }
}

fn kind_mark(look: &RowLook, extension: &str) -> impl IntoElement {
    let t = look.theme;
    let entry = look.entry;
    let mark = if entry.kind == EntryKind::Folder {
        let size = t.spacing.icon + t.spacing.xxs;
        folder_icon(size, t.panes.folder, t.panes.folder_back).into_any_element()
    } else {
        let (name, color) = kind::icon(entry.kind, extension, &t.colors);
        icon(name, t.spacing.icon + px(1.), color).into_any_element()
    };
    div()
        .id("row-icon")
        .test_support()
        .flex()
        .flex_none()
        .justify_center()
        .w(check_column(t))
        .when(entry.attributes.hidden && !t.is_contrast, |d| {
            d.opacity(HIDDEN_ICON_OPACITY)
        })
        .child(mark)
}

fn name_cell(
    look: &RowLook,
    (name, extension): (&str, &str),
    (grip, zone): (Stateful<Div>, Div),
) -> impl IntoElement {
    let t = look.theme;
    let entry = look.entry;
    let is_folder = entry.kind == EntryKind::Folder;
    let shown = name_parts((name, extension), is_folder, look.parts.ext);
    let glyph = div()
        .relative()
        .flex_none()
        .child(kind_mark(look, extension))
        .children(
            look.git
                .map(|slot| git_cell::overlay(t, &slot, row_ground(look))),
        );
    div()
        .id(("cell", 0usize))
        .test_support()
        .flex()
        .items_center()
        .gap(t.spacing.md)
        .flex_1()
        .min_w_0()
        .h_full()
        .child(
            grip.test_support()
                .flex()
                .items_center()
                .gap(t.spacing.md)
                .min_w_0()
                .h_full()
                .when(look.parts.icons, |d| d.child(glyph))
                .child(name_label(look, shown))
                .children(cloud_badge::badge(t, entry))
                .children(look.note.map(|text| super::note::note(t, text))),
        )
        .child(zone.flex_1().h_full())
}

fn name_color(look: &RowLook) -> Hsla {
    let c = &look.theme.colors;
    match (look.is_marked, look.entry.attributes.hidden) {
        (true, _) => look.theme.panes.mark_text,
        (false, true) => c.muted,
        (false, false) => c.text,
    }
}

fn numbers(look: &RowLook) -> Div {
    let t = look.theme;
    let entry = look.entry;
    let number_color = if look.is_marked {
        t.panes.mark_text
    } else {
        t.colors.muted
    };
    let (now_ms, yesterday) = look.now;
    div()
        .flex()
        .items_center()
        .gap(t.spacing.md)
        .flex_none()
        .font_family(t.typography.numbers_font.clone())
        .font_features(t.typography.numbers_font_features.clone())
        .text_size(t.typography.small)
        .text_color(number_color)
        .when(look.parts.size, |d| {
            d.child(right_cell(
                2,
                fixed_width(look, SortBy::Size),
                kind::size_text(entry),
            ))
        })
        .when(look.parts.date, |d| {
            d.child(right_cell(
                3,
                fixed_width(look, SortBy::Date),
                kind::date_text(entry, now_ms, yesterday),
            ))
        })
}

fn ext_cell(look: &RowLook, extension: &str) -> impl IntoElement {
    let t = look.theme;
    div()
        .id(("cell", 1usize))
        .test_support()
        .w(fixed_width(look, SortBy::Ext))
        .flex_none()
        .truncate()
        .text_color(if look.is_marked {
            t.panes.mark_text
        } else {
            t.colors.muted
        })
        .child(extension.to_owned())
}

/// The ring around the focused pane's cursor row, over its wash. An idle pane's cursor is
/// only a quiet inset ring.
fn cursor_ring(t: &Theme) -> impl IntoElement {
    div()
        .id("cursor-ring")
        .test_support()
        .absolute()
        .inset_0()
        .rounded(t.radii.lg)
        .border_1()
        .border_color(t.panes.cursor_edge)
}

pub(super) fn cells(look: &RowLook, zones: (Stateful<Div>, Div)) -> Div {
    let theme = look
        .theme
        .selected_content(look.is_cursor && look.is_active_pane);
    let look = &RowLook {
        theme: &theme,
        ..*look
    };
    let t = look.theme;
    let entry = look.entry;
    let (display, folder) = if look.is_find {
        super::find::split(look.display)
    } else {
        (look.display, "")
    };
    let (name, extension) = kind::split_name(display, entry.kind);
    let is_active_cursor = look.is_cursor && look.is_active_pane;
    let is_idle_cursor = look.is_cursor && !look.is_active_pane;
    columns(t)
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .rounded(t.radii.lg)
        .text_color(name_color(look))
        // No hover tint: moving the pointer over the list must not redraw anything.
        .when(look.is_marked, |d| d.bg(t.panes.mark))
        .when(is_active_cursor, |d| {
            d.bg(t.panes.cursor).child(cursor_ring(t))
        })
        .when(is_idle_cursor, |d| {
            d.shadow(inset_ring(t.panes.line_strong))
        })
        .child(check_cell(look))
        .child(name_cell(look, (name, extension), zones))
        .when(look.is_find, |d| {
            d.child(super::find::folder_cell("find-folder", folder, t))
        })
        .when(look.parts.ext, |d| d.child(ext_cell(look, extension)))
        .when(look.parts.size || look.parts.date, |d| {
            d.child(numbers(look))
        })
}

/// Renders the inline type-to-filter status bar with the active query and match count.
pub fn filter_bar(t: &Theme, text: SharedString, shown: usize) -> impl IntoElement {
    let c = &t.colors;
    let count = crate::format::count(u64::try_from(shown).unwrap_or(u64::MAX), "item", "items");
    let spoken: SharedString = format!("Filter {text}, {count}").into();
    div()
        .id("filter")
        .role(Role::Status)
        .aria_label(spoken)
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.sm)
        .h(t.spacing.row_height)
        .px(t.spacing.xl)
        .bg(c.accent.opacity(0.12))
        .border_t_1()
        .border_color(c.accent)
        .text_size(t.typography.small)
        .child(icon(IconName::Search, px(12.), c.accent_text))
        .child(
            div()
                .font_family(t.typography.mono_font.clone())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text)
                .child(text),
        )
        .child(div().text_color(c.muted).child(count))
        .child(div().flex_1())
        .child(div().text_color(c.faint).child("Esc clears"))
}
