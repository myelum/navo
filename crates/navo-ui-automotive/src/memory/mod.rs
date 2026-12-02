//! Memory image viewer for Intel HEX, Motorola S-record, and TI-TXT files.

mod draw;
mod drawers;
mod entries;
mod jobs;
mod keys;
mod text;
mod width;

#[cfg(test)]
mod tests;

use std::any::Any;
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::{AnyView, FocusHandle, Subscription};
use navo_automotive::{Format, Image, Layout, Row};
use navo_ui::prelude::*;
use navo_ui::primitives::{ListScroll, TextFieldState};
use navo_ui::settings::Values;
use navo_ui::side_sheet::SheetState;
use navo_ui::viewer_sdk::background::Job;
use navo_ui::viewer_sdk::keys_bar::{hint, hints};
use navo_ui::viewer_sdk::parts::{AUTOMOTIVE, PartSet};
use navo_ui::viewer_sdk::search_bar::GO_TO_KEYS;
use navo_ui::window_view::{BodyKeys, Host, Key, ViewerBody};

pub(crate) use keys::bind_keys;

use self::entries::{Entry, entry_at};

pub(crate) struct MemoryFile {
    pub len: u64,
    pub format: Format,
}

struct Ready {
    image: Arc<Image>,
    layout: Layout,
    items: Vec<Entry>,
    wide: bool,
}

enum Index {
    Running { _job: Job, scanned: u64 },
    Ready(Box<Ready>),
    Failed,
}

type Windows = Vec<(Range<u64>, Vec<Option<u8>>)>;

struct Fetched {
    rows: Range<u64>,
    windows: Windows,
}

struct GoTo {
    input: Entity<TextFieldState>,
    error: Option<SharedString>,
    _enter: Subscription,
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

pub(crate) struct MemoryView {
    title: SharedString,
    len: u64,
    format: Format,
    host: Host,
    focus: FocusHandle,
    scroll: ListScroll,
    nav_scroll: ListScroll,
    index: Index,
    cursor: u64,
    selected: usize,
    focus_in: Focus,
    navigator: Entity<SheetState>,
    inspector: Entity<SheetState>,
    top_drawer: Drawer,
    fetched: Option<Fetched>,
    fetching: Option<(Range<u64>, Job)>,
    go_to: Option<GoTo>,
    note: Option<SharedString>,
    read_error: Option<SharedString>,
    page: u64,
    row_bytes: u64,
    opens_inspector: bool,
}

impl MemoryView {
    fn new(file: &MemoryFile, host: Host, cx: &mut Context<Self>) -> Self {
        let job = jobs::start_index(&host, file.len, file.format, cx);
        Self {
            title: host.title.clone(),
            len: file.len,
            format: file.format,
            host,
            focus: cx.focus_handle(),
            scroll: ListScroll::new(),
            nav_scroll: ListScroll::new(),
            index: Index::Running {
                _job: job,
                scanned: 0,
            },
            cursor: 0,
            selected: 0,
            focus_in: Focus::Content,
            navigator: cx.new(|_| SheetState::new()),
            inspector: cx.new(|_| SheetState::new()),
            top_drawer: Drawer::Navigator,
            fetched: None,
            fetching: None,
            go_to: None,
            note: None,
            read_error: None,
            page: 1,
            row_bytes: 16,
            opens_inspector: false,
        }
    }

    fn ready(&self) -> Option<&Ready> {
        match &self.index {
            Index::Ready(ready) => Some(ready),
            Index::Running { .. } | Index::Failed => None,
        }
    }

    fn rows(&self) -> u64 {
        self.ready().map_or(0, |ready| ready.layout.len())
    }

    fn item_of_row(&self, row: u64) -> Option<usize> {
        let ready = self.ready()?;
        match ready.layout.row(row)? {
            Row::Data { address, .. } => entry_at(&ready.items, address)
                .or_else(|| entry_at(&ready.items, address + ready.layout.row_bytes() - 1)),
            Row::Gap { range } => entry_at(&ready.items, range.start),
        }
    }

    fn bytes_at(&self, address: u64) -> Option<&[Option<u8>]> {
        let row_bytes = usize::try_from(self.ready()?.layout.row_bytes()).ok()?;
        let fetched = self.fetched.as_ref()?;
        let (window, bytes) = fetched
            .windows
            .iter()
            .find(|(window, _)| window.contains(&address))?;
        let at = usize::try_from(address - window.start).ok()?;
        bytes.get(at..at + row_bytes)
    }

    fn set_note(&mut self, note: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.note = Some(note.into());
        cx.notify();
    }
}

pub(crate) struct MemoryBody(pub Entity<MemoryView>);

impl MemoryBody {
    pub(crate) fn new(file: &MemoryFile, host: Host, cx: &mut App) -> Self {
        Self(cx.new(|cx| MemoryView::new(file, host, cx)))
    }
}

fn normal_keys(cx: &App, in_navigator: bool) -> Vec<Key> {
    let mut keys = hints(
        cx,
        &[
            ("view.left_drawer", "Viewer", "Ranges"),
            ("view.right_drawer", "Viewer", "Inspector"),
            ("viewer.go_to_line", "Viewer", "Go to address"),
        ],
    );
    if in_navigator {
        keys.splice(
            0..0,
            hint(cx, "memory.go_to_item", "MemoryImage", "Go to range"),
        );
    }
    keys
}

impl ViewerBody for MemoryBody {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus.clone()
    }

    fn keys(&self, cx: &App) -> BodyKeys {
        let view = self.0.read(cx);
        if view.go_to.is_some() {
            return BodyKeys::Modal(GO_TO_KEYS.to_vec());
        }
        BodyKeys::Normal(normal_keys(cx, view.focus_in == Focus::Navigator))
    }

    fn find_again(&self, _: bool, _: &mut Window, _: &mut App) {}

    fn set_note(&self, note: SharedString, cx: &mut App) {
        self.0.update(cx, |view, cx| view.set_note(note, cx));
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn parts(&self, _: &App) -> Option<&'static PartSet> {
        Some(&AUTOMOTIVE)
    }

    fn show_parts(&self, values: &Values, cx: &mut App) {
        let opens = values.opens_inspector();
        self.0.update(cx, |view, _| view.opens_inspector = opens);
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;
    use gpui_kit::TestAppContext;
    use navo_ui::test_support::rebind_all;

    #[gpui_kit::test]
    fn memory_hints_show_user_keys(cx: &mut TestAppContext) {
        rebind_all(
            cx,
            &[
                ("view.left_drawer", "\"alt-b\""),
                ("memory.go_to_item", "\"f4\""),
            ],
        );
        let keys = cx.update(|cx| normal_keys(cx, true));
        assert_eq!(keys[0], ("F4", "Go to range"));
        assert!(keys.contains(&("Alt+B", "Ranges")));
    }
}
