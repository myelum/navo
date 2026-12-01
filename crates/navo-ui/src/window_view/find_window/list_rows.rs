//! Folder, file, hit-line, sticky-band row renderers and match clipping for the find results list.

use std::ops::Range;

use gpui_kit::base::TestSupportExt;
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

/// Renders one folder header row with its proportional hit bar.
pub(super) fn render_folder(
    tab: &FindTab,
    folder_id: u32,
    ctx: &RowCtx<'_>,
) -> (SharedString, AnyElement, Option<u32>) {
    let Some(folder) = tab.store.folder(folder_id) else {
        return (SharedString::default(), div().into_any_element(), None);
    };
    let name = folder_label(folder.path);
    let el = folder_contents(folder_id, &name, folder.hits, ctx.max_folder_hits, ctx.t);
    (name.into(), el.into_any_element(), None)
}

/// Renders the opaque 24 px sticky folder band pinned at the top of the list viewport.
pub(super) fn build_sticky_band(tab: &FindTab, t: &Theme) -> Option<impl IntoElement + use<>> {
    let folder_id = tab
        .mode
        .grouped
        .then(|| tab.scroll.band(&tab.rows, &tab.store))??;
    let folder = tab.store.folder(folder_id)?;
    Some(sticky_band(
        folder_id,
        folder.path,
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
        .pr(t.spacing.sm)
        .text_size(t.typography.tiny)
        .text_color(t.colors.muted)
        .child(label.clone())
        .into_any_element();
    (label, el, None)
}

fn sticky_band(
    folder_id: u32,
    path: &str,
    hits: u32,
    max_hits: u32,
    t: &Theme,
) -> impl IntoElement + use<> {
    let name = folder_label(path);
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
        .child(folder_contents(folder_id, &name, hits, max_hits, t))
}

fn folder_contents(
    folder_id: u32,
    name: &str,
    hits: u32,
    max_hits: u32,
    t: &Theme,
) -> impl IntoElement + use<> {
    let ratio = (hits as f32 / max_hits.max(1) as f32).clamp(0.0, 1.0);
    div()
        .w_full()
        .h_full()
        .flex()
        .items_center()
        .gap(t.spacing.sm)
        .px(t.spacing.sm)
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
                .child(name.to_owned()),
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
                        .id(("find-folder-bar", folder_id as usize))
                        .test_support()
                        .h_full()
                        .w(relative(ratio))
                        .bg(t.colors.accent),
                ),
        )
        .child(
            div()
                .w(px(HITS_COL))
                .flex_none()
                .flex()
                .justify_end()
                .font_family(t.typography.numbers_font.clone())
                .text_size(t.typography.tiny)
                .text_color(t.colors.muted)
                .child(hits.to_string()),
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
    let folder_hint = (!ctx.grouped && !file.folder.is_empty()).then(|| file.folder.to_owned());
    let modified = file.modified_ms.map(format::date).unwrap_or_default();

    let el = div()
        .w_full()
        .h_full()
        .flex()
        .items_center()
        .gap(t.spacing.sm)
        .pl(t.spacing.lg)
        .pr(t.spacing.sm)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(t.spacing.xs)
                .child(
                    div()
                        .truncate()
                        .text_size(t.typography.small)
                        .text_color(t.colors.text)
                        .child(file.name.to_owned()),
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
                }),
        )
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
    let mut raw_spans = Vec::new();
    if let Some(compiled) = ctx.compiled {
        compiled.spans(line.text, &mut raw_spans);
    }
    let (shown, spans) = clip_line_to_first_match(line.text, &raw_spans);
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
        .pr(t.spacing.sm)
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

/// Clips leading text with `"…"` when the first match sits far into the line and caps length.
pub(super) fn clip_line_to_first_match(
    text: &str,
    spans: &[Range<usize>],
) -> (String, Vec<Range<usize>>) {
    let (clipped, shifted) = clip_leading(text, spans);
    cap_display_len(clipped, shifted)
}

fn clip_leading(text: &str, spans: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
    let Some(first) = spans.first() else {
        return (text.to_owned(), Vec::new());
    };
    let first_chars = text
        .get(..first.start)
        .map_or(0, |prefix| prefix.chars().count());
    if first_chars <= CLIP_TRIGGER_CHARS {
        return (text.to_owned(), spans.to_vec());
    }
    let drop_chars = first_chars.saturating_sub(CLIP_LEAD_CHARS);
    let cut = text
        .char_indices()
        .nth(drop_chars)
        .map_or(0, |(offset, _)| offset);
    if cut == 0 {
        return (text.to_owned(), spans.to_vec());
    }
    let ellipsis = "…";
    let shift = ellipsis.len();
    let mut clipped = String::with_capacity(shift + text.len() - cut);
    clipped.push_str(ellipsis);
    clipped.push_str(&text[cut..]);
    let shifted = spans
        .iter()
        .filter_map(|range| {
            if range.end <= cut {
                return None;
            }
            let start = range.start.saturating_sub(cut) + shift;
            let end = range.end.saturating_sub(cut) + shift;
            (start < end && end <= clipped.len()).then_some(start..end)
        })
        .collect();
    (clipped, shifted)
}

fn cap_display_len(mut text: String, spans: Vec<Range<usize>>) -> (String, Vec<Range<usize>>) {
    let Some((cut, _)) = text.char_indices().nth(MAX_DISPLAY_CHARS) else {
        return (text, spans);
    };
    text.truncate(cut);
    text.push('…');
    let kept = spans
        .into_iter()
        .filter_map(|range| {
            if range.start >= cut {
                return None;
            }
            let end = range.end.min(cut);
            (range.start < end).then_some(range.start..end)
        })
        .collect();
    (text, kept)
}

fn folder_label(path: &str) -> String {
    if path.is_empty() {
        t!("find-root-folder")
    } else {
        path.to_owned()
    }
}
