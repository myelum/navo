mod body;
mod cursor;
mod draw;
mod edit;
mod find;
mod follow;
mod found;
pub(in crate::window_view::viewer) mod inspect;
mod inspect_scan;
mod inspector;
mod jobs;
mod jsonl;
use sidewise_ui::window_view::viewer::paged::lines;
mod log_bar;
mod log_filter;
mod marking;
mod moves;
use sidewise_ui::window_view::viewer::paged::row_view;
mod rows;
pub(in crate::window_view::viewer) mod scan;
use sidewise_ui::window_view::viewer::paged::scroll;
use sidewise_ui::window_view::viewer::paged::spans;
mod syntax;
mod view;

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use gpui_kit::{FocusHandle, Focusable, ScrollDelta, ScrollEvent, Task};
use navo_core::paging::{LineIndex, MAX_ROW};
use navo_fs::{HexPatchOverlay, PatchedByteSource};

pub(super) use body::PagedBody;
pub use lines::PagedKind;

use super::files::{IndexRun, Paged, Reopen, SharedSource};
use super::search::find_all::FoundRow;
use super::search::jobs::Job;
use super::search::memory::{MemoryLink, attach_memory};
use super::search::overview::Overview;
use super::search::{Marking, source_changed};
use crate::prelude::*;
use crate::settings::{Field, Values};
use edit::HexEditState;
use find::{BarKind, FindState};
use follow::Follower;
use inspector::HexInspector;
use jobs::{IndexDone, IndexMessage};
use log_bar::LogToolsState;
use moves::{Move, MoveQueue};
use rows::RowCache;
pub(crate) use scroll::ByteScroll;
use syntax::PagedSyntax;

const WHEEL_ROWS: f32 = 3.;
const SHIFT_COLUMNS: usize = 8;

pub struct PagedView {
    title: SharedString,
    summary: Option<SharedString>,
    problem: Option<SharedString>,
    source: SharedSource,
    reopen: Reopen,
    index_run: IndexRun,
    pub(super) kind: PagedKind,
    pub(super) top: u64,
    /// The hex cursor: the byte offset the inspector decodes.
    pub(super) cursor: u64,
    inspector: HexInspector,
    hex_edit: HexEditState,
    moves: MoveQueue,
    shift: usize,
    focus: FocusHandle,
    scroll: ByteScroll,
    pub(super) rows: u64,
    row_height: Pixels,
    wheel: f32,
    changed: bool,
    note: Option<SharedString>,
    index: Option<Arc<LineIndex>>,
    index_rev: u64,
    source_rev: u64,
    seen_len: u64,
    cache: RowCache,
    syntax: PagedSyntax,
    index_done: bool,
    index_failed: bool,
    line_count: Option<u64>,
    index_job: Option<Job>,
    find: FindState,
    marking: Marking,
    line_numbers: bool,
    follower: Follower,
    log_tools: LogToolsState,
    overview: Overview,
    previews: HashMap<u64, FoundRow>,
    preview_job: Option<Task<()>>,
}

impl PagedView {
    pub fn new(
        title: impl Into<SharedString>,
        paged: Paged,
        kind: PagedKind,
        cx: &mut Context<Self>,
    ) -> Self {
        let layout = paged.source.layout();
        let base = paged.source;
        let overlay = Arc::new(RwLock::new(HexPatchOverlay::new()));
        let source: SharedSource = Arc::new(PatchedByteSource::with_overlay(
            base.clone(),
            overlay.clone(),
        ));
        let mut view = Self {
            title: title.into(),
            summary: paged.summary.map(SharedString::from),
            problem: paged.problem.map(SharedString::from),
            seen_len: source.len(),
            source,
            marking: Marking::new(paged.reopen.clone()),
            line_numbers: true,
            reopen: paged.reopen,
            index_run: paged.index,
            kind,
            top: 0,
            cursor: 0,
            inspector: HexInspector::new(cx),
            hex_edit: HexEditState::new(base, overlay, paged.stamp),
            moves: MoveQueue::default(),
            shift: 0,
            focus: cx.focus_handle(),
            scroll: ByteScroll::default(),
            rows: 1,
            row_height: px(0.),
            wheel: 0.,
            changed: false,
            note: None,
            index: None,
            index_rev: 0,
            source_rev: 0,
            cache: RowCache::default(),
            syntax: PagedSyntax::default(),
            index_done: false,
            index_failed: false,
            line_count: None,
            index_job: None,
            find: FindState::default(),
            follower: Follower::default(),
            log_tools: LogToolsState::default(),
            overview: Overview::default(),
            previews: HashMap::new(),
            preview_job: None,
        };
        view.marking.set_layout(layout);
        view.start_index(cx);
        view
    }

    pub fn attach_memory(&mut self, link: MemoryLink, cx: &mut Context<Self>) {
        attach_memory(self, link, cx);
    }

    pub(super) fn show_text_parts(&mut self, values: &Values, cx: &mut Context<Self>) {
        self.line_numbers = values.flag(Field::TextLineNumbers);
        self.marking.line_ends = values.flag(Field::TextLineEnds);
        cx.notify();
    }

    pub(super) fn marking_now(&self) -> &Marking {
        &self.marking
    }

    pub fn find_all(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_bar(BarKind::Find, window, cx);
        if let Some(bar) = &self.find.bar {
            bar.input
                .update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        }
        self.find_all_in_bar(window, cx);
    }

    fn start_index(&mut self, cx: &mut Context<Self>) {
        if self.kind != PagedKind::Text || self.index_job.is_some() {
            return;
        }
        if let Some(index) = &self.index {
            if index.scanned() < self.source.len() {
                self.extend_index(cx);
            }
            return;
        }
        if !self.index_done {
            let source = self.source.clone();
            self.index_job = Some(jobs::start_index(self.index_run.clone(), source, cx));
        }
    }

    fn extend_index(&mut self, cx: &mut Context<Self>) {
        if self.kind != PagedKind::Text || self.index_job.is_some() {
            return;
        }
        let len = self.source.len();
        let unit = self.source.layout().unit() as u64;
        let Some(base) = self.index.clone() else {
            self.restart_index(cx);
            return;
        };
        if base.scanned() >= len {
            return;
        }
        if !base.scanned().is_multiple_of(unit) {
            self.restart_index(cx);
            return;
        }
        self.index_done = false;
        self.index_failed = false;
        let source = self.source.clone();
        self.index_job = Some(jobs::extend_index(base, source, cx));
    }

    fn restart_index(&mut self, cx: &mut Context<Self>) {
        self.index = None;
        self.index_done = false;
        self.index_failed = false;
        self.line_count = None;
        self.index_job = None;
        self.index_rev += 1;
        self.start_index(cx);
    }

    fn index_message(&mut self, message: IndexMessage, cx: &mut Context<Self>) {
        match message {
            IndexMessage::Snapshot(snapshot) => self.index = Some(Arc::new(snapshot)),
            IndexMessage::Done(IndexDone {
                result: Ok(Some(index)),
                line_count,
                made_progress,
            }) => {
                self.index_job = None;
                let scanned = index.scanned();
                self.line_count = line_count;
                self.index = Some(Arc::new(index));
                if made_progress && scanned < self.source.len() {
                    self.extend_index(cx);
                } else {
                    self.index_done = true;
                    self.follow_indexed(cx);
                }
            }
            IndexMessage::Done(IndexDone {
                result: Ok(None), ..
            }) => {
                self.index_job = None;
            }
            IndexMessage::Done(IndexDone {
                result: Err(error), ..
            }) => {
                self.index_job = None;
                self.index_failed = true;
                self.note = Some(error.into());
            }
        }
        self.index_rev += 1;
        cx.notify();
    }

    /// The 1-based line at the top of the view, once the line index has reached it.
    pub(super) fn top_line(&self) -> Option<u64> {
        let index = self.index.as_ref()?;
        index
            .line_number(self.source.as_ref(), self.top)
            .ok()
            .flatten()
    }

    /// True when the line index failed, so `top_line` stays unknown.
    pub(super) fn index_failed(&self) -> bool {
        self.index_failed
    }

    pub(super) fn needs_whole_file(&self) -> bool {
        self.source.layout().needs_whole_file()
    }

    pub(super) fn set_kind(&mut self, kind: PagedKind, cx: &mut Context<Self>) {
        if self.kind == kind {
            return;
        }
        self.kind = kind;
        self.shift = 0;
        self.find.leave_kind();
        self.marking.count = None;
        self.marking.rev += 1;
        self.marking.find_all = None;
        self.previews.clear();
        if kind == PagedKind::Hex {
            self.cursor = self.top;
            self.stop_following();
            self.ensure_hex_stamp(cx);
        } else {
            self.hex_edit.editing = false;
            self.hex_edit.clear_nibble();
        }
        self.queue_move(Move::Realign, cx);
        self.start_index(cx);
    }

    /// The note the view shows below the rows, such as why the file opened as text.
    pub(super) fn note(&self) -> Option<SharedString> {
        self.note.clone()
    }

    pub(super) fn set_note(&mut self, note: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.note = Some(note.into());
        cx.notify();
    }

    fn queue_move(&mut self, to: Move, cx: &mut Context<Self>) {
        self.moves.push(to);
        self.request_rows(cx);
        cx.notify();
    }

    fn user_move(&mut self, to: Move, cx: &mut Context<Self>) {
        self.log_tools.user_scrolled();
        self.follow_moved(to);
        self.find.anchor = None;
        self.queue_move(to, cx);
    }

    fn scroll_rows(&mut self, rows: i64, cx: &mut Context<Self>) {
        self.user_move(Move::Rows(rows), cx);
    }

    fn page(&self) -> i64 {
        i64::try_from(self.rows).unwrap_or(i64::MAX)
    }

    fn shift_by(&mut self, right: bool, cx: &mut Context<Self>) {
        if self.kind != PagedKind::Text {
            return;
        }
        let limit = usize::try_from(MAX_ROW).unwrap_or(usize::MAX);
        self.shift = if right {
            (self.shift + SHIFT_COLUMNS).min(limit)
        } else {
            self.shift.saturating_sub(SHIFT_COLUMNS)
        };
        cx.notify();
    }

    fn scroll_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        if self.row_height <= px(0.) {
            return;
        }
        let rows = match event.delta {
            ScrollDelta::Lines(delta) => -delta.y * WHEEL_ROWS,
            ScrollDelta::Pixels(delta) => -(delta.y / self.row_height),
        };
        self.wheel += rows;
        let whole = self.wheel.trunc();
        if whole != 0. {
            self.wheel -= whole;
            self.scroll_rows(whole as i64, cx);
        }
    }

    fn follow_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(fraction) = self.scroll.take_drag() {
            self.user_move(Move::Fraction(fraction), cx);
        }
    }

    fn follow_changes(&mut self, cx: &mut Context<Self>) {
        if !self.source.take_changed() {
            return;
        }
        self.changed = true;
        self.source_rev += 1;
        self.previews.clear();
        let len = self.source.len();
        let prev_len = self.seen_len;
        let rewritten = self.source.take_rewritten() || len < prev_len;
        self.seen_len = len;
        if rewritten {
            self.find.hit = None;
            self.find.anchor = None;
            self.restart_index(cx);
        } else if len > prev_len {
            self.extend_index(cx);
        }
        let appended_to = (self.is_following() && !rewritten).then_some(len);
        source_changed(self, appended_to, cx);
        if self.log_tools.is_filtered() {
            self.restart_filter_count(cx);
        }
        if self.top >= len {
            self.queue_move(Move::Offset(len), cx);
        } else {
            cx.notify();
        }
        self.follow_grew(cx);
    }
}

#[cfg(test)]
impl PagedView {
    pub(super) fn fills(&self) -> u64 {
        self.cache.fills
    }

    pub(super) fn marking_state(&self) -> &Marking {
        &self.marking
    }

    pub(super) fn bar_text(&self, cx: &App) -> Option<String> {
        let bar = self.find.bar.as_ref()?;
        Some(bar.input.read(cx).value().to_string())
    }
}

#[cfg(test)]
impl PagedView {
    /// Delivers a finished line index as the index job does when it ends.
    pub(in crate::window_view::viewer) fn finish_index(
        &mut self,
        index: navo_core::paging::LineIndex,
        cx: &mut Context<Self>,
    ) {
        let done = IndexDone {
            result: Ok(Some(index)),
            line_count: None,
            made_progress: false,
        };
        self.index_message(IndexMessage::Done(done), cx);
    }
}

impl Focusable for PagedView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
