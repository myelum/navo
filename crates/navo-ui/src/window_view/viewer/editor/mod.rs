mod body;
pub(super) mod diff;
mod drafts;
mod find;
mod lines;
pub(super) mod lint;
mod lsp;
mod marking;
mod ops;
mod overlay;
mod preview;
#[cfg(test)]
pub(super) mod run_probe;
mod save;
mod transforms;
mod view;

use std::cell::Cell;
use std::sync::Arc;

use gpui_kit::base::input::Rope;
use gpui_kit::component::input::{EditorState, InputEvent, RangeDecorationCollection};
use gpui_kit::{Subscription, Task};
use navo_core::encoding::TextEncoding;
use navo_core::line_ends::LineEnds;
use sidewise_kit::languages::line_highlighter::LineHighlighter;

pub(super) use body::{EditorBody, EditorFile};
pub(super) use preview::SplitChoice;

use super::body::{Carried, Host};
use super::save_as::SaveAs;
use super::search::Marking;
use super::search::crlf::CrlfOffsets;
use super::search::memory::{MemoryLink, attach_memory};
use super::search::overview::Overview;
use super::syntax::Highlight;
use super::{FileStamp, FileText};
use crate::prelude::*;
use crate::settings::{Field, Values};
use crate::tokens::Mode;
use find::EditorFind;
use lint::Lint;
use marking::text_source;
use preview::Split;

/// Largest file (bytes) soft-wrapped in the editor; larger files skip eager full-file shaping.
const SOFT_WRAP_LIMIT: usize = 256 * 1024;

/// Header note for the editor. A pending "changed on disk" overwrite confirmation lives here
/// rather than in a separate flag, so clearing or replacing the visible warning always disarms it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum EditorNote {
    ConfirmOverwrite,
    Text(SharedString),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CursorKey {
    revision: u64,
    offset: usize,
    len: usize,
}

#[derive(Clone, Copy)]
struct CachedCursor {
    key: CursorKey,
    position: (u32, u32),
}

/// Single-entry cache for the 1-based `(line, column)` shown in the F3 status line.
/// Keyed by `(text revision, cursor byte offset, text byte length)` so repeated renders at the
/// same text and cursor stay O(1) instead of scanning chars from line start per frame.
#[derive(Default)]
struct CursorCache {
    entry: Cell<Option<CachedCursor>>,
    #[cfg(test)]
    computes: Cell<usize>,
}

impl CursorCache {
    /// Returns the cached 1-based `(line, column)` for `key`, or computes and stores it on a miss.
    fn get_or_compute(&self, key: CursorKey, compute: impl FnOnce() -> (u32, u32)) -> (u32, u32) {
        if let Some(cached) = self.entry.get()
            && cached.key == key
        {
            return cached.position;
        }
        let position = compute();
        self.entry.set(Some(CachedCursor { key, position }));
        #[cfg(test)]
        self.computes.set(self.computes.get() + 1);
        position
    }
}

pub(super) struct EditorView {
    host: Host,
    editor: Entity<EditorState>,
    editing: bool,
    can_edit: bool,
    can_wrap: bool,
    crlf: bool,
    ends: Option<Arc<LineEnds>>,
    encoding: TextEncoding,
    save_as: SaveAs,
    stamp: Option<FileStamp>,
    persists: bool,
    dirty: bool,
    /// The text differs from the file on disk; a pending conversion alone leaves it false.
    edited: bool,
    revision: u64,
    saving: Option<Task<()>>,
    note: Option<EditorNote>,
    find: EditorFind,
    go_to: Option<lines::GoToBar>,
    marking: Marking,
    line_numbers: bool,
    gutter: Option<bool>,
    /// The window's soft-wrap choice for edit mode; `wrapped` is what the widget does now.
    soft_wrap: bool,
    wrapped: bool,
    decorations: RangeDecorationCollection,
    decorated: Option<(u64, Mode)>,
    overview: Overview,
    recount: Option<Task<()>>,
    split: Option<Split>,
    lint: Lint,
    diff: diff::EditorDiff,
    lsp: lsp::EditorLsp,
    drafts: drafts::EditorDrafts,
    cursor_cache: CursorCache,
    occurrences: Option<ops::OccurrenceSession>,
    _changes: Subscription,
}

fn read_only_note(file: &FileText) -> SharedString {
    if file.ends.as_deref().is_some_and(LineEnds::has_stray_cr) {
        return "Opened read-only: a line ends with a lone CR, so its line endings cannot be kept exactly."
            .into();
    }
    format!(
        "Not valid as {}: bad bytes show as \u{FFFD}. Opened read-only.",
        file.encoding.label()
    )
    .into()
}

fn crlf_offsets(crlf: bool, marks: Option<Rope>, text: &Rope) -> Option<CrlfOffsets> {
    match marks {
        Some(marks) => Some(CrlfOffsets(marks)),
        None => crlf.then(|| CrlfOffsets(text.clone())),
    }
}

fn memory_link(
    file: &FileText,
    crlf_marks: Option<Rope>,
    text: &Rope,
    host: &Host,
) -> (bool, MemoryLink) {
    let persists =
        file.encoding.encoding.name() == "UTF-8" && !file.encoding.bom && !file.read_only;
    let carried = host.carried.clone().map(|carried| Carried {
        bookmarks: carried.bookmarks.filter(|_| persists),
        ..carried
    });
    let link = MemoryLink {
        hooks: host.hooks.clone(),
        location: host.location.clone(),
        stamp: file.stamp.filter(|_| persists),
        carried,
        crlf: crlf_offsets(file.crlf, crlf_marks, text),
    };
    (persists, link)
}

/// Builds the read-only editor state for `text`, coloured by `highlight` (grammar, line lexer or plain).
fn read_only_state(
    text: String,
    highlight: &Highlight,
    soft_wrap: bool,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) -> EditorState {
    crate::languages::register_languages();
    let language = match highlight {
        Highlight::Grammar(name) => (*name).to_owned(),
        Highlight::Line(lexer) => lexer.name().to_owned(),
        Highlight::Plain => "text".to_owned(),
    };
    let mut state = EditorState::new(window, cx)
        .soft_wrap(soft_wrap)
        .language(language)
        .default_value(text);
    if let Highlight::Line(lexer) = highlight {
        let factory = LineHighlighter::factory(lexer.clone());
        #[cfg(test)]
        let factory = run_probe::recording(factory);
        state.set_highlighter_factory(factory, cx);
    }
    state.set_readonly(true, cx);
    state.set_searchable(false, cx);
    state.set_context_menu_enabled(false);
    state
}

/// Calls `text_changed` on every edit of the editor widget; the view keeps the subscription.
fn on_text_change(editor: &Entity<EditorState>, cx: &mut Context<EditorView>) -> Subscription {
    cx.subscribe(editor, |view, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            view.text_changed(cx);
        }
    })
}

impl EditorView {
    fn new(opened: EditorFile, host: Host, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let EditorFile {
            mut file,
            highlight,
            split,
        } = opened;
        let can_wrap = file.text.len() <= SOFT_WRAP_LIMIT;
        let crlf_marks = file
            .ends
            .as_deref()
            .map(|ends| Rope::from_str(&ends.crlf_marks(&file.text)));
        let note = file
            .read_only
            .then(|| EditorNote::Text(read_only_note(&file)));
        let lint = Lint::for_location(&host.location);
        let text = std::mem::take(&mut file.text);
        let editor = cx.new(|cx| read_only_state(text, &highlight, can_wrap, window, cx));
        let shared = editor.read(cx).text().clone();
        let diff = diff::EditorDiff::new(shared.clone());
        let (persists, link) = memory_link(&file, crlf_marks, &shared, &host);
        let decorations = editor.update(cx, |state, cx| {
            state.create_range_decorations_collection(Vec::new(), cx)
        });
        let split = split.map(|choice| Split::new(choice, host.clone(), &editor, cx));
        let changes = on_text_change(&editor, cx);
        let mut view = Self {
            host,
            editor,
            editing: false,
            can_edit: !file.read_only,
            can_wrap,
            crlf: file.crlf,
            ends: file.ends.clone(),
            encoding: file.encoding,
            save_as: SaveAs::default(),
            stamp: file.stamp,
            persists,
            dirty: false,
            edited: false,
            revision: 0,
            saving: None,
            note,
            find: EditorFind::default(),
            go_to: None,
            marking: Marking::new(text_source(shared)),
            line_numbers: true,
            gutter: None,
            soft_wrap: can_wrap,
            wrapped: can_wrap,
            decorations,
            decorated: None,
            overview: Overview::default(),
            recount: None,
            split,
            lint,
            diff,
            lsp: lsp::EditorLsp::default(),
            drafts: drafts::EditorDrafts::default(),
            cursor_cache: CursorCache::default(),
            occurrences: None,
            _changes: changes,
        };
        attach_memory(&mut view, link, cx);
        view.lint_later(std::time::Duration::ZERO, cx);
        view.load_draft_on_open(cx);
        view.start_lsp(cx);
        view
    }

    fn show_parts(&mut self, values: &Values, cx: &mut Context<Self>) {
        self.line_numbers = values.flag(Field::TextLineNumbers);
        self.marking.line_ends = values.flag(Field::TextLineEnds);
        self.show_split(values.flag(Field::MarkdownPreviewSplit), cx);
        cx.notify();
    }

    fn sync_line_numbers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.line_numbers;
        if self.gutter != Some(wanted) {
            self.gutter = Some(wanted);
            self.editor
                .update(cx, |state, cx| state.set_line_number(wanted, window, cx));
        }
    }

    #[cfg(test)]
    pub(super) fn shows_line_numbers(&self) -> bool {
        self.gutter == Some(true)
    }

    /// Applies soft wrap to the widget: the window's choice while editing, always on while viewing,
    /// disabled for files above `SOFT_WRAP_LIMIT`.
    fn sync_soft_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.can_wrap && (!self.editing || self.soft_wrap);
        if self.wrapped != wanted {
            self.wrapped = wanted;
            self.editor
                .update(cx, |state, cx| state.set_soft_wrap(wanted, window, cx));
        }
    }

    #[cfg(test)]
    pub(super) fn wraps(&self) -> bool {
        self.wrapped
    }

    #[cfg(test)]
    pub(super) fn marking_state(&self) -> &Marking {
        &self.marking
    }

    #[cfg(test)]
    pub(super) fn selected(&self, cx: &App) -> std::ops::Range<usize> {
        self.editor.read(cx).selected_range()
    }

    #[cfg(test)]
    pub(super) fn decorated_ranges(&self, cx: &App) -> Vec<std::ops::Range<usize>> {
        self.decorations.get_ranges(cx)
    }

    /// Replaces the header note with plain text, disarming any pending overwrite confirmation.
    pub(super) fn set_note(&mut self, note: impl Into<SharedString>) {
        self.note = Some(EditorNote::Text(note.into()));
    }

    /// Clears the header note, disarming any pending overwrite confirmation.
    pub(super) fn clear_note(&mut self) {
        self.note = None;
    }

    /// True while the "changed on disk" overwrite confirmation warning is visibly armed.
    pub(super) fn is_overwrite_armed(&self) -> bool {
        matches!(self.note, Some(EditorNote::ConfirmOverwrite))
    }

    /// Returns the cursor's 1-based `(line, column)`, cached by `(revision, offset, len)`.
    pub(super) fn cursor_position(&self, cx: &App) -> (u32, u32) {
        let state = self.editor.read(cx);
        let key = CursorKey {
            revision: self.revision,
            offset: state.cursor(),
            len: state.text().len(),
        };
        self.cursor_cache.get_or_compute(key, || {
            let cursor = state.cursor_position();
            (cursor.line + 1, cursor.character + 1)
        })
    }

    #[cfg(test)]
    pub(in crate::window_view::viewer) fn cursor_position_computes(&self) -> usize {
        self.cursor_cache.computes.get()
    }

    fn text_changed(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        self.edited = true;
        self.revision += 1;
        self.occurrences = None;
        self.marking.freeze_bookmarks();
        self.clear_note();
        self.text_edited(cx);
        self.preview_edited(cx);
        self.lint_edited(cx);
        self.diff_edited(cx);
        self.lsp_edited(cx);
        self.draft_edited(cx);
        cx.notify();
    }

    fn start_editing(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.can_edit {
            return false;
        }
        if !self.editing {
            self.editing = true;
            self.marking.find_all = None;
            self.editor
                .update(cx, |state, cx| state.set_readonly(false, cx));
            self.ensure_diff_gutter(cx);
            self.refresh_preview(cx);
            cx.notify();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{CursorCache, CursorKey};

    #[test]
    fn cursor_cache_hits_same_key_and_invalidates_on_revision_offset_or_len() {
        let cache = CursorCache::default();
        let key = |revision, offset, len| CursorKey {
            revision,
            offset,
            len,
        };
        assert_eq!(cache.get_or_compute(key(0, 4, 10), || (1, 5)), (1, 5));
        assert_eq!(cache.computes.get(), 1);
        assert_eq!(cache.get_or_compute(key(0, 4, 10), || (9, 9)), (1, 5));
        assert_eq!(cache.computes.get(), 1);
        assert_eq!(cache.get_or_compute(key(0, 5, 10), || (1, 6)), (1, 6));
        assert_eq!(cache.computes.get(), 2);
        assert_eq!(cache.get_or_compute(key(1, 5, 10), || (2, 1)), (2, 1));
        assert_eq!(cache.computes.get(), 3);
        assert_eq!(cache.get_or_compute(key(1, 5, 11), || (2, 2)), (2, 2));
        assert_eq!(cache.computes.get(), 4);
    }
}
