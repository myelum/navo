//! Multi-cursor occurrence selection and single-undo line operations for the F3 editor:
//! select next/all occurrences (`Ctrl+D` / `Ctrl+Alt+D`), move line up/down (`Alt+Up`/`Alt+Down`),
//! duplicate line (`Ctrl+Shift+D`), and toggle line comment (`Ctrl+/`).

use std::ops::Range;

use gpui_kit::base::input::{Rope, RopeExt};
use gpui_kit::component::input::EditorState;
use sidewise_kit::languages::{CommentToken, line_comment};

use super::EditorView;
use crate::prelude::*;

/// Caps multi-selection count on huge files so Select All Occurrences stays responsive.
const MAX_MULTI_SELECTIONS: usize = 10_000;

/// Tracks an active `Ctrl+D` occurrence-selection sequence because `EditorState` exposes
/// `add_selection` without a getter for secondary selections.
pub(super) struct OccurrenceSession {
    revision: u64,
    anchor: Range<usize>,
    query: String,
    whole_word: bool,
    selected: Vec<Range<usize>>,
    cursor: usize,
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_whole_word(text: &str, range: &Range<usize>) -> bool {
    let before = text[..range.start].chars().next_back();
    let after = text[range.end..].chars().next();
    !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
}

fn word_at_cursor(state: &EditorState) -> Option<Range<usize>> {
    let text = state.text();
    let cursor = state.cursor();
    text.word_range(cursor)
        .or_else(|| cursor.checked_sub(1).and_then(|at| text.word_range(at)))
}

fn matches_in_slice<'a>(
    text: &'a str,
    offset: usize,
    query: &'a str,
    whole_word: bool,
) -> impl Iterator<Item = Range<usize>> + 'a {
    text[offset..]
        .match_indices(query)
        .map(move |(rel, _)| (offset + rel)..(offset + rel + query.len()))
        .filter(move |range| !whole_word || is_whole_word(text, range))
}

fn find_next_occurrence(
    text: &str,
    query: &str,
    whole_word: bool,
    from: usize,
    selected: &[Range<usize>],
) -> Option<Range<usize>> {
    let from = from.min(text.len());
    let after =
        matches_in_slice(text, from, query, whole_word).find(|range| !selected.contains(range));
    after.or_else(|| {
        matches_in_slice(text, 0, query, whole_word).find(|range| !selected.contains(range))
    })
}

fn find_all_occurrences(text: &str, query: &str, whole_word: bool) -> Vec<Range<usize>> {
    matches_in_slice(text, 0, query, whole_word)
        .take(MAX_MULTI_SELECTIONS)
        .collect()
}

/// First and last 0-based line rows covered by `range` (a selection ending at column 0 stops
/// on the preceding line).
fn selected_rows(rope: &Rope, range: &Range<usize>) -> (usize, usize) {
    let start_row = rope.offset_to_point(range.start).row;
    let end_row = if range.is_empty() {
        start_row
    } else {
        rope.offset_to_point(range.end.saturating_sub(1)).row
    };
    (start_row, end_row.max(start_row))
}

/// The last movable content row: ignores the empty slot after a trailing `\n`.
fn last_content_row(rope: &Rope) -> usize {
    let ends_nl = rope.len() > 0 && rope.slice(rope.len() - 1..).chunks().next() == Some("\n");
    let subtract = if ends_nl { 2 } else { 1 };
    rope.lines_len().saturating_sub(subtract)
}

fn leading_ws_bytes(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

fn split_cr(line: &str) -> (&str, &str) {
    match line.strip_suffix('\r') {
        Some(body) => (body, "\r"),
        None => (line, ""),
    }
}

fn toggle_line_prefix(lines: &[&str], prefix: &str) -> String {
    let non_blank: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| !split_cr(line).0.trim().is_empty())
        .collect();
    let uncomment = !non_blank.is_empty()
        && non_blank
            .iter()
            .all(|line| split_cr(line).0.trim_start().starts_with(prefix));
    let indent = non_blank
        .iter()
        .map(|line| leading_ws_bytes(split_cr(line).0))
        .min()
        .unwrap_or(0);
    let mut out = String::new();
    for (index, raw) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let (body, cr) = split_cr(raw);
        if uncomment {
            uncomment_prefix_line(&mut out, body, prefix);
        } else if non_blank.is_empty() || !body.trim().is_empty() {
            let at = indent.min(body.len());
            out.push_str(&body[..at]);
            out.push_str(prefix);
            out.push(' ');
            out.push_str(&body[at..]);
        } else {
            out.push_str(body);
        }
        out.push_str(cr);
    }
    out
}

fn uncomment_prefix_line(out: &mut String, body: &str, prefix: &str) {
    if body.trim().is_empty() {
        return out.push_str(body);
    }
    let ws = leading_ws_bytes(body);
    out.push_str(&body[..ws]);
    let rest = &body[ws..];
    let stripped = rest.strip_prefix(prefix).unwrap_or(rest);
    let stripped = stripped.strip_prefix(' ').unwrap_or(stripped);
    out.push_str(stripped);
}

fn is_wrapped(body: &str, open: &str, close: &str) -> bool {
    let trimmed = body.trim();
    trimmed.len() >= open.len() + close.len()
        && trimmed.starts_with(open)
        && trimmed.ends_with(close)
}

fn toggle_wrap_comment(lines: &[&str], open: &str, close: &str) -> String {
    let non_blank: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| !split_cr(line).0.trim().is_empty())
        .collect();
    let uncomment = !non_blank.is_empty()
        && non_blank
            .iter()
            .all(|line| is_wrapped(split_cr(line).0, open, close));
    let mut out = String::new();
    for (index, raw) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let (body, cr) = split_cr(raw);
        if uncomment {
            uncomment_wrap_line(&mut out, body, open, close);
        } else if non_blank.is_empty() || !body.trim().is_empty() {
            wrap_comment_line(&mut out, body, open, close);
        } else {
            out.push_str(body);
        }
        out.push_str(cr);
    }
    out
}

fn uncomment_wrap_line(out: &mut String, body: &str, open: &str, close: &str) {
    if body.trim().is_empty() {
        return out.push_str(body);
    }
    let ws = leading_ws_bytes(body);
    let trailing = body.len() - body.trim_end_matches([' ', '\t']).len();
    let inner = &body[ws..body.len() - trailing];
    let inner = inner.strip_prefix(open).unwrap_or(inner);
    let inner = inner.strip_suffix(close).unwrap_or(inner);
    let inner = inner.strip_prefix(' ').unwrap_or(inner);
    let inner = inner.strip_suffix(' ').unwrap_or(inner);
    out.push_str(&body[..ws]);
    out.push_str(inner);
    out.push_str(&body[body.len() - trailing..]);
}

fn wrap_comment_line(out: &mut String, body: &str, open: &str, close: &str) {
    let ws = leading_ws_bytes(body);
    let trimmed = body[ws..].trim_end_matches([' ', '\t']);
    out.push_str(&body[..ws]);
    out.push_str(open);
    out.push(' ');
    if !trimmed.is_empty() {
        out.push_str(trimmed);
        out.push(' ');
    }
    out.push_str(close);
}

fn comment_block(block: &str, token: CommentToken) -> String {
    let lines: Vec<&str> = block.split('\n').collect();
    match token {
        CommentToken::Line(prefix) => toggle_line_prefix(&lines, prefix),
        CommentToken::Wrap(open, close) => toggle_wrap_comment(&lines, open, close),
    }
}

/// Returns the two adjacent row blocks `(upper, lower)` to swap when moving `start_row..=end_row`.
fn swap_blocks(
    rope: &Rope,
    start_row: usize,
    end_row: usize,
    up: bool,
) -> Option<((usize, usize), (usize, usize))> {
    if up {
        let prev = start_row.checked_sub(1)?;
        Some(((prev, prev), (start_row, end_row)))
    } else if end_row < last_content_row(rope) {
        Some(((start_row, end_row), (end_row + 1, end_row + 1)))
    } else {
        None
    }
}

/// Replaces `span` with `next` as one undoable edit and sets the final selection to `final_sel`.
pub(super) fn apply_single_edit(
    state: &mut EditorState,
    span: Range<usize>,
    next: String,
    final_sel: Range<usize>,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) {
    state.set_selected_range(span, cx);
    state.replace(next, window, cx);
    state.set_selected_range(final_sel, cx);
}

impl EditorView {
    /// Selects the word under the cursor if nothing is selected, or adds the next matching
    /// occurrence as an additional cursor selection.
    pub(super) fn select_next_occurrence(&mut self, cx: &mut Context<Self>) {
        let active = self.editor.read(cx).selected_range();
        if active.is_empty() {
            return self.seed_occurrence_word(cx);
        }
        let same_session = self
            .occurrences
            .as_ref()
            .is_some_and(|s| s.revision == self.revision && s.anchor == active);
        if !same_session {
            let query = self
                .editor
                .read(cx)
                .text()
                .slice(active.clone())
                .to_string();
            if query.is_empty() {
                return;
            }
            self.occurrences = Some(OccurrenceSession {
                revision: self.revision,
                anchor: active.clone(),
                query,
                whole_word: false,
                selected: vec![active.clone()],
                cursor: active.end,
            });
        }
        let text = self.editor.read(cx).text().to_string();
        let next = self.occurrences.as_ref().and_then(|session| {
            find_next_occurrence(
                &text,
                &session.query,
                session.whole_word,
                session.cursor,
                &session.selected,
            )
        });
        if let (Some(range), Some(session)) = (next, self.occurrences.as_mut()) {
            session.cursor = range.end;
            session.selected.push(range.clone());
            self.editor
                .update(cx, |state, cx| state.add_selection(range, cx));
        }
    }

    fn seed_occurrence_word(&mut self, cx: &mut Context<Self>) {
        let Some((word, query)) = self.editor.read_with(cx, |state, _| {
            let word = word_at_cursor(state)?;
            let query = state.text().slice(word.clone()).to_string();
            Some((word, query))
        }) else {
            return;
        };
        self.editor
            .update(cx, |state, cx| state.set_selected_range(word.clone(), cx));
        self.occurrences = Some(OccurrenceSession {
            revision: self.revision,
            anchor: word.clone(),
            query,
            whole_word: true,
            selected: vec![word.clone()],
            cursor: word.end,
        });
    }

    /// Selects every occurrence of the current selection (or word at cursor) as multiple cursors.
    pub(super) fn select_all_occurrences(&mut self, cx: &mut Context<Self>) {
        let seed = self.editor.read_with(cx, |state, _| {
            let active = state.selected_range();
            let (seed, whole_word) = if active.is_empty() {
                (word_at_cursor(state)?, true)
            } else {
                (active, false)
            };
            let query = state.text().slice(seed.clone()).to_string();
            (!query.is_empty()).then_some((seed, query, whole_word, state.text().to_string()))
        });
        let Some((seed, query, whole_word, text)) = seed else {
            return;
        };
        let all = find_all_occurrences(&text, &query, whole_word);
        if all.is_empty() {
            return;
        }
        let primary = all
            .iter()
            .find(|range| *range == &seed)
            .cloned()
            .unwrap_or_else(|| all[0].clone());
        self.editor.update(cx, |state, cx| {
            state.set_selected_range(primary.clone(), cx);
            for range in all.iter().filter(|range| *range != &primary) {
                state.add_selection(range.clone(), cx);
            }
        });
        let cursor = all.last().map_or(primary.end, |range| range.end);
        self.occurrences = Some(OccurrenceSession {
            revision: self.revision,
            anchor: primary,
            query,
            whole_word,
            selected: all,
            cursor,
        });
    }

    /// Moves the current line (or selected lines) up or down by one row in one undo transaction.
    pub(super) fn move_lines(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing {
            return;
        }
        self.editor.update(cx, |state, cx| {
            let rope = state.text();
            let sel = state.selected_range();
            let (start_row, end_row) = selected_rows(rope, &sel);
            let Some((a_rows, b_rows)) = swap_blocks(rope, start_row, end_row, up) else {
                return;
            };
            let a_start = rope.line_start_offset(a_rows.0);
            let a_end = rope.line_end_offset(a_rows.1);
            let b_start = rope.line_start_offset(b_rows.0);
            let b_end = rope.line_end_offset(b_rows.1);
            let a_raw = rope.slice(a_start..a_end).to_string();
            let b_raw = rope.slice(b_start..b_end).to_string();
            let (a_body, a_cr) = split_cr(&a_raw);
            let (b_body, b_cr) = split_cr(&b_raw);
            let next = format!("{b_body}{a_cr}\n{a_body}{b_cr}");
            let final_sel = if up {
                let shift = a_body.len() + a_cr.len() + 1;
                sel.start.saturating_sub(shift)..sel.end.saturating_sub(shift)
            } else {
                let shift = b_body.len() + a_cr.len() + 1;
                (sel.start + shift)..(sel.end + shift)
            };
            apply_single_edit(state, a_start..b_end, next, final_sel, window, cx);
        });
    }

    /// Duplicates the current line (or selected lines) directly below in one undo transaction.
    pub(super) fn duplicate_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing {
            return;
        }
        self.editor.update(cx, |state, cx| {
            let rope = state.text();
            let sel = state.selected_range();
            let (start_row, end_row) = selected_rows(rope, &sel);
            let block_start = rope.line_start_offset(start_row);
            let block_end = rope.line_end_offset(end_row);
            let block = rope.slice(block_start..block_end).to_string();
            let inserted = format!("\n{block}");
            let shift = inserted.len();
            let final_sel = (sel.start + shift)..(sel.end + shift);
            apply_single_edit(state, block_end..block_end, inserted, final_sel, window, cx);
        });
    }

    /// Toggles line comments on the current line (or selected lines) in one undo transaction,
    /// using the active language's comment token from `sidewise-kit`.
    pub(super) fn toggle_line_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing {
            return;
        }
        let language = self.editor.read(cx).language_name();
        let Some(token) = line_comment(&language) else {
            return;
        };
        self.editor.update(cx, |state, cx| {
            let rope = state.text();
            let sel = state.selected_range();
            let (start_row, end_row) = selected_rows(rope, &sel);
            let span = rope.line_start_offset(start_row)..rope.line_end_offset(end_row);
            let block = rope.slice(span.clone()).to_string();
            let next = comment_block(&block, token);
            let final_sel = if start_row == end_row && sel.is_empty() {
                let delta = next.len() as isize - block.len() as isize;
                let caret = (sel.start as isize + delta)
                    .clamp(span.start as isize, (span.start + next.len()) as isize)
                    as usize;
                caret..caret
            } else {
                span.start..(span.start + next.len())
            };
            apply_single_edit(state, span, next, final_sel, window, cx);
        });
    }
}
