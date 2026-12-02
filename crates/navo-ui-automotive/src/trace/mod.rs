//! CAN bus trace viewer for Vector ASC, PEAK TRC, and Vector BLF files.

mod draw;
mod drawers;
mod follow;
mod inspect;
mod jobs;
mod keys;
mod nav;
mod text;

#[cfg(test)]
mod tests;

use std::any::Any;
use std::ops::Range;

use gpui_kit::{AnyView, FocusHandle};
use navo_automotive::{Entry, Trace, sniff_blf};
use navo_ui::prelude::*;
use navo_ui::primitives::ListScroll;
use navo_ui::settings::Values;
use navo_ui::side_sheet::SheetState;
use navo_ui::viewer_sdk::background::Job;
use navo_ui::viewer_sdk::parts::{AUTOMOTIVE_TABLE, PartSet};
use navo_ui::window_view::{BodyAct, BodyKeys, Host, ViewerBody};

pub(crate) use keys::bind_keys;

pub(crate) struct TraceFile {
    pub len: u64,
    pub head: Vec<u8>,
}

struct Filter {
    key: u32,
    rows: Vec<u64>,
}

struct Fetched {
    shown: Range<u64>,
    generation: u64,
    entries: Vec<Entry>,
}

struct Inspected {
    row: u64,
    current: Option<Entry>,
    previous: Option<Entry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drawer {
    Navigator,
    Inspector,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Content,
    Navigator,
}

pub(crate) struct TraceView {
    title: SharedString,
    len: u64,
    host: Host,
    focus: FocusHandle,
    scroll: ListScroll,
    nav_scroll: ListScroll,
    trace: Trace,
    reading: Option<Job>,
    is_indexed: bool,
    scanned: u64,
    filter: Option<Filter>,
    generation: u64,
    cursor: u64,
    fetched: Option<Fetched>,
    fetching: Option<(Range<u64>, u64, Job)>,
    failed_rows: Option<(Range<u64>, u64)>,
    inspected: Option<Inspected>,
    inspecting: Option<(u64, Job)>,
    failed_inspect: Option<u64>,
    prefix: Vec<u8>,
    index_error: Option<SharedString>,
    read_error: Option<SharedString>,
    is_replaced: bool,
    navigator: Entity<SheetState>,
    inspector: Entity<SheetState>,
    top_drawer: Drawer,
    focus_in: Focus,
    nav: nav::Nav,
    follower: follow::Follower,
    note: Option<SharedString>,
    page: u64,
    opens_inspector: bool,
}

impl TraceView {
    fn new(file: &TraceFile, host: Host, cx: &mut Context<Self>) -> Self {
        let reading = jobs::start_index(&host, (file.len, sniff_blf(&file.head)), cx);
        Self {
            title: host.title.clone(),
            len: file.len,
            host,
            focus: cx.focus_handle(),
            scroll: ListScroll::new(),
            nav_scroll: ListScroll::new(),
            trace: Trace::default(),
            reading: Some(reading),
            is_indexed: false,
            scanned: 0,
            filter: None,
            generation: 0,
            cursor: 0,
            fetched: None,
            fetching: None,
            failed_rows: None,
            inspected: None,
            inspecting: None,
            failed_inspect: None,
            prefix: file.head.iter().copied().take(follow::PREFIX).collect(),
            index_error: None,
            read_error: None,
            is_replaced: false,
            navigator: cx.new(|_| SheetState::new()),
            inspector: cx.new(|_| SheetState::new()),
            top_drawer: Drawer::Navigator,
            focus_in: Focus::Content,
            nav: nav::Nav::default(),
            follower: follow::Follower::default(),
            note: None,
            page: 1,
            opens_inspector: false,
        }
    }

    fn shown_rows(&self) -> u64 {
        self.filter
            .as_ref()
            .map_or(self.trace.rows(), |filter| filter.rows.len() as u64)
    }

    fn actual(&self, shown: u64) -> Option<u64> {
        match &self.filter {
            Some(filter) => usize::try_from(shown)
                .ok()
                .and_then(|at| filter.rows.get(at).copied()),
            None => (shown < self.trace.rows()).then_some(shown),
        }
    }

    fn shown_of(&self, row: u64) -> u64 {
        match &self.filter {
            Some(filter) => filter.rows.partition_point(|found| *found < row) as u64,
            None => row,
        }
    }

    fn entry(&self, shown: u64) -> Option<&Entry> {
        let row = self.actual(shown)?;
        let fetched = self.fetched.as_ref()?;
        let at = fetched
            .entries
            .binary_search_by_key(&row, |entry| entry.row)
            .ok()?;
        fetched.entries.get(at)
    }

    fn set_note(&mut self, note: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.note = Some(note.into());
        cx.notify();
    }
}

pub(crate) struct TraceBody(pub Entity<TraceView>);

impl TraceBody {
    pub(crate) fn new(file: &TraceFile, host: Host, cx: &mut App) -> Self {
        Self(cx.new(|cx| TraceView::new(file, host, cx)))
    }
}

impl ViewerBody for TraceBody {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus.clone()
    }

    fn keys(&self, cx: &App) -> BodyKeys {
        let view = self.0.read(cx);
        let mut keys = vec![("Ctrl+B", "IDs"), ("Ctrl+I", "Inspector")];
        if view.trace.supports_follow() {
            keys.push(("Alt+F", "Follow"));
        }
        if view.focus_in == Focus::Navigator {
            keys.insert(0, ("Enter", "Filter by ID"));
            keys.insert(1, ("Alt+S", "Sort"));
        }
        BodyKeys::Normal(keys)
    }

    fn find_again(&self, _: bool, _: &mut Window, _: &mut App) {}

    fn set_note(&self, note: SharedString, cx: &mut App) {
        self.0.update(cx, |view, cx| view.set_note(note, cx));
    }

    fn act(&self, act: BodyAct, _: &mut Window, cx: &mut App) {
        if act == BodyAct::Follow {
            self.0.update(cx, |view, cx| view.toggle_follow(cx));
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn parts(&self, _: &App) -> Option<&'static PartSet> {
        Some(&AUTOMOTIVE_TABLE)
    }

    fn show_parts(&self, values: &Values, cx: &mut App) {
        let opens = values.opens_inspector();
        self.0.update(cx, |view, _| view.opens_inspector = opens);
    }
}
