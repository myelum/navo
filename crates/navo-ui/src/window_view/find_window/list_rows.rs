//! Folder, file, hit-line, sticky-band row renderers and match clipping for the find results list.

use std::ops::Range;

use gpui_kit::base::{Scrollbar, TestSupportExt};
use gpui_kit::{HighlightStyle, Role, StyledText};
use navo_core::find::Compiled;
use navo_l10n::t;

use crate::find_results::book::FindTab;
use crate::format;
use crate::prelude::*;
use crate::primitives::{IconName, icon};
use crate::tokens::Theme;

/// Fixed row height for folders, files, hit lines, and `More` rows.
pub(super) const ROW_HEIGHT: f32 = 24.;
/// Width of the right-aligned line-number gutter on hit line rows.
pub(super) const LINE_NUM_COL: f32 = 44.;
/// Width of the right-aligned Hits column on file rows.
const HITS_COL: f32 = 52.;
/// Width of the right-aligned Size column on wide file rows.
const SIZE_COL: f32 = 72.;
/// Width of the right-aligned Modified column on wide file rows.
const MODIFIED_COL: f32 = 112.;
/// Width of the proportional hit bar track on folder rows.
const FOLDER_BAR_WIDTH: f32 = 64.;
/// Height of the proportional hit bar track on folder rows.
const FOLDER_BAR_HEIGHT: f32 = 6.;
/// Leading context characters kept before the first match when clipping a long line.
const CLIP_LEAD_CHARS: usize = 20;
/// Character threshold beyond which a far-right match triggers leading `"…"` clipping.
const CLIP_TRIGGER_CHARS: usize = 40;
/// Maximum displayed characters per hit line so minified lines never stall text shaping.
const MAX_DISPLAY_CHARS: usize = 512;

/// Shared layout parameters passed to row render helpers.
pub(super) struct RowCtx<'a> {
    pub(super) t: &'a Theme,
    pub(super) tab_id: u64,
    pub(super) narrow: bool,
    pub(super) grouped: bool,
    pub(super) max_folder_hits: u32,
    pub(super) reduce_motion: bool,
    pub(super) fade_from: usize,
    pub(super) compiled: Option<&'a Compiled>,
}

/// Right padding reserving the overlay vertical scrollbar track plus inset.
fn row_right_pad(t: &Theme) -> Pixels {
    t.spacing.sm + Scrollbar::width()
}

/// Inputs for rendering a folder header row or sticky band.
struct FolderRow<'a> {
    id: u32,
    name: &'a str,
    hits: u32,
    max_hits: u32,
    is_sticky: bool,
}

/// Renders one folder header row with its proportional hit bar.
pub(super) fn render_folder(
    tab: &FindTab,
    folder_id: u32,
    ctx: &RowCtx<'_>,
) -> (SharedString, AnyElement, Option<u32>) {
    let Some(folder) = tab.store.folder(folder_id) else {
        return (SharedString::default(), div().into_any_element(), None);
    };
    let name = folder_label(tab, folder_id);
    let row = FolderRow {
        id: folder_id,
        name: &name,
        hits: folder.hits,
        max_hits: ctx.max_folder_hits,
        is_sticky: false,
    };
    let el = folder_contents(row, ctx.t);
    (name.into(), el.into_any_element(), None)
}

/// Renders the opaque 24 px sticky folder band pinned at the top of the list viewport.
pub(super) fn build_sticky_band(tab: &FindTab, t: &Theme) -> Option<impl IntoElement + use<>> {
    let folder_id = tab
        .mode
        .grouped
        .then(|| tab.scroll.band(&tab.rows, &tab.store))??;
    let folder = tab.store.folder(folder_id)?;
    let name = folder_label(tab, folder_id);
    Some(sticky_band(
        folder_id,
        name,
        folder.hits,
        tab.store.max_folder_hits(),
        t,
    ))
}

/// Renders an empty list container when no active tab exists.
pub(super) fn empty_list_shell(t: &Theme) -> AnyElement {
    div()
        .id("find-results-list")
        .role(Role::List)
        .aria_label(t!("find-results-list-label"))
        .test_support()
        .flex_1()
        .min_h_0()
        .w_full()
        .bg(t.colors.background)
        .into_any_element()
}

/// Renders the non-clickable status row when an expanded file still has unstored hits.
pub(super) fn render_not_stored(
    file: u32,
    hidden: u32,
    t: &Theme,
) -> (SharedString, AnyElement, Option<u32>) {
    let label: SharedString = t!("find-row-not-stored", count = hidden).into();
    let el = div()
        .id(("find-not-stored-row", file as usize))
        .role(Role::Status)
        .aria_label(label.clone())
        .test_support()
        .w_full()
        .h_full()
        .flex()
        .items_center()
        .pl(px(LINE_NUM_COL) + t.spacing.lg)
        .pr(row_right_pad(t))
        .text_size(t.typography.tiny)
        .text_color(t.colors.muted)
        .child(label.clone())
        .into_any_element();
    (label, el, None)
}

fn sticky_band(
    folder_id: u32,
    name: String,
    hits: u32,
    max_hits: u32,
    t: &Theme,
) -> impl IntoElement + use<> {
    div()
        .id("find-sticky-band")
        .role(Role::Heading)
        .aria_label(name.clone())
        .test_support()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(ROW_HEIGHT))
        .bg(t.colors.surface)
        .border_b_1()
        .border_color(t.colors.line)
        .child(folder_contents(
            FolderRow {
                id: folder_id,
                name: &name,
                hits,
                max_hits,
                is_sticky: true,
            },
            t,
        ))
}

fn folder_contents(row: FolderRow<'_>, t: &Theme) -> impl IntoElement + use<> {
    let ratio = (row.hits as f32 / row.max_hits.max(1) as f32).clamp(0.0, 1.0);
    let hits_id = if row.is_sticky {
        ("find-sticky-hits", row.id as usize)
    } else {
        ("find-folder-hits", row.id as usize)
    };
    div()
        .w_full()
        .h_full()
        .flex()
        .items_center()
        .gap(t.spacing.sm)
        .pl(t.spacing.sm)
        .pr(row_right_pad(t))
        .bg(t.colors.surface)
        .child(icon(IconName::Folder, t.spacing.icon, t.colors.folder))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(t.typography.small)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text)
                .child(row.name.to_owned()),
        )
        .child(
            div()
                .w(px(FOLDER_BAR_WIDTH))
                .h(px(FOLDER_BAR_HEIGHT))
                .flex_none()
                .rounded(px(FOLDER_BAR_HEIGHT / 2.))
                .overflow_hidden()
                .bg(t.surfaces.progress_track)
                .child(
                    div()
                        .id(("find-folder-bar", row.id as usize))
                        .test_support()
                        .h_full()
                        .w(relative(ratio))
                        .bg(t.colors.accent),
                ),
        )
        .child(
            div()
                .id(hits_id)
                .test_support()
                .w(px(HITS_COL))
                .flex_none()
                .flex()
                .justify_end()
                .font_family(t.typography.numbers_font.clone())
                .text_size(t.typography.tiny)
                .text_color(t.colors.muted)
                .child(row.hits.to_string()),
        )
}

/// Renders one file row with aligned Hits, Size, and Modified columns (narrow hides Size/Modified).
pub(super) fn render_file(
    tab: &FindTab,
    file_id: u32,
    ctx: &RowCtx<'_>,
) -> (SharedString, AnyElement, Option<u32>) {
    let Some(file) = tab.store.file(file_id) else {
        return (SharedString::default(), div().into_any_element(), None);
    };
    let t = ctx.t;
    let id = file_id as usize;
    let fade = (id >= ctx.fade_from).then_some(file_id);
    let label: SharedString = file.name.to_owned().into();
    let marked = tab.marks.contains(&file_id);
    let folder_hint = if ctx.grouped {
        None
    } else if tab.is_multi_root() {
        tab.folder_display(file.folder_id)
    } else {
        (!file.folder.is_empty()).then(|| file.folder.to_owned())
    };
    let modified = file.modified_ms.map(format::date).unwrap_or_default();

    let el = div()
        .w_full()
        .h_full()
        .flex()
        .items_center()
        .gap(t.spacing.sm)
        .pl(t.spacing.lg)
        .pr(row_right_pad(t))
        .when(marked, |el| el.border_l_2().border_color(t.colors.accent))
        .child(file_name_cell(
            NameCell {
                id,
                name: file.name,
                folder_hint,
                marked,
            },
            t,
        ))
        .child(file_column(
            ("find-file-hits", id),
            HITS_COL,
            file.hits.to_string(),
            t,
        ))
        .when(!ctx.narrow, |el| {
            el.child(file_column(
                ("find-file-size", id),
                SIZE_COL,
                format::size(file.size),
                t,
            ))
            .child(file_column(
                ("find-file-modified", id),
                MODIFIED_COL,
                modified,
                t,
            ))
        })
        .into_any_element();
    (label, el, fade)
}

/// What the name column of one file row shows.
struct NameCell<'a> {
    id: usize,
    name: &'a str,
    folder_hint: Option<String>,
    marked: bool,
}

fn file_name_cell(cell: NameCell<'_>, t: &Theme) -> impl IntoElement + use<> {
    let NameCell {
        id,
        name,
        folder_hint,
        marked,
    } = cell;
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(t.spacing.xs)
        .when(marked, |el| {
            el.child(
                div()
                    .id(("find-file-mark", id))
                    .test_support()
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(icon(
                        IconName::CircleCheck,
                        t.spacing.icon - px(2.),
                        t.colors.accent,
                    )),
            )
        })
        .child(
            div()
                .truncate()
                .text_size(t.typography.small)
                .when(marked, |el| el.font_weight(FontWeight::SEMIBOLD))
                .text_color(if marked {
                    t.colors.accent_text
                } else {
                    t.colors.text
                })
                .child(name.to_owned()),
        )
        .when_some(folder_hint, |el, folder| {
            el.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(t.typography.tiny)
                    .text_color(t.colors.muted)
                    .child(folder),
            )
        })
}

fn file_column(
    id: (&'static str, usize),
    width: f32,
    text: String,
    t: &Theme,
) -> impl IntoElement + use<> {
    div()
        .id(id)
        .test_support()
        .w(px(width))
        .flex_none()
        .flex()
        .justify_end()
        .overflow_hidden()
        .font_family(t.typography.numbers_font.clone())
        .text_size(t.typography.tiny)
        .text_color(t.colors.muted)
        .child(text)
}

/// Renders one monospace hit-line row with a 44 px line number and `theme.find.hit` match spans.
pub(super) fn render_line(
    tab: &FindTab,
    file_id: u32,
    nth: u16,
    ctx: &RowCtx<'_>,
) -> (SharedString, AnyElement, Option<u32>) {
    let Some(file) = tab.store.file(file_id) else {
        return (SharedString::default(), div().into_any_element(), None);
    };
    let Some(line) = file.lines().nth(usize::from(nth)) else {
        return (SharedString::default(), div().into_any_element(), None);
    };
    let t = ctx.t;
    let (shown, spans) = highlight_display_line(line.text, ctx.compiled);
    let style = HighlightStyle {
        background_color: Some(t.find.hit),
        color: Some(t.find.hit_text),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    let runs: Vec<(Range<usize>, HighlightStyle)> =
        spans.into_iter().map(|range| (range, style)).collect();
    let label: SharedString = format!("{}: {shown}", line.line).into();

    let el = div()
        .w_full()
        .h_full()
        .flex()
        .items_center()
        .gap(t.spacing.sm)
        .pl(t.spacing.lg)
        .pr(row_right_pad(t))
        .font_family(t.typography.mono_font.clone())
        .text_size(t.typography.tiny)
        .child(
            div()
                .w(px(LINE_NUM_COL))
                .flex_none()
                .flex()
                .justify_end()
                .text_color(t.colors.muted)
                .child(line.line.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(t.colors.text)
                .child(StyledText::new(shown).with_highlights(runs)),
        )
        .into_any_element();
    (label, el, None)
}

/// Computes the bounded display window around the first match and collects highlight spans
/// only inside that bounded slice so very long lines stay within the frame budget.
pub(in crate::window_view) fn highlight_display_line(
    text: &str,
    compiled: Option<&Compiled>,
) -> (String, Vec<Range<usize>>) {
    let first = compiled.and_then(|matcher| matcher.first_span(text));
    let cut = first
        .as_ref()
        .map_or(0, |range| leading_clip_offset(text, range.start));
    let leading = cut > 0;
    let budget = if leading {
        MAX_DISPLAY_CHARS.saturating_sub(1)
    } else {
        MAX_DISPLAY_CHARS
    };
    let tail = &text[cut..];
    let (window_end, truncated) = match tail.char_indices().nth(budget) {
        Some((offset, _)) => (offset, true),
        None => (tail.len(), false),
    };
    let window = &tail[..window_end];
    let ellipsis = "…";
    let shift = if leading { ellipsis.len() } else { 0 };
    let extra = shift + if truncated { ellipsis.len() } else { 0 };
    let mut shown = String::with_capacity(window.len() + extra);
    if leading {
        shown.push_str(ellipsis);
    }
    shown.push_str(window);
    if truncated {
        shown.push_str(ellipsis);
    }
    let Some(matcher) = compiled else {
        return (shown, Vec::new());
    };
    let min_rel = if leading {
        first.as_ref().map_or(0, |range| range.start - cut)
    } else {
        0
    };
    let mut spans = Vec::new();
    matcher.spans(window, &mut spans);
    spans.retain_mut(|range| {
        if range.start < min_rel {
            return false;
        }
        range.start += shift;
        range.end += shift;
        range.start < range.end && range.end <= shown.len()
    });
    (shown, spans)
}

fn leading_clip_offset(text: &str, first_start: usize) -> usize {
    let Some(prefix) = text.get(..first_start) else {
        return 0;
    };
    if prefix.chars().nth(CLIP_TRIGGER_CHARS).is_none() {
        return 0;
    }
    prefix
        .char_indices()
        .rev()
        .nth(CLIP_LEAD_CHARS.saturating_sub(1))
        .map_or(0, |(offset, _)| offset)
}

fn folder_label(tab: &FindTab, folder_id: u32) -> String {
    match tab.folder_display(folder_id) {
        Some(path) if !path.is_empty() => path,
        _ => t!("find-root-folder"),
    }
}
