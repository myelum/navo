mod cloud;
mod density;
mod drag;
mod empty;
mod git;
mod hot_path;
mod input;
mod kinds;
mod lasso;
mod marks;
mod mouse;
mod parts;
mod render;
mod resize;

use std::sync::Arc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, Entity, FocusHandle, IntoElement, ParentElement,
    Pixels, Render, Styled, TestAppContext, Window, div, px,
};
use navo_core::{Command, ProviderPath, Selection, ViewState};
use navo_fs::{Attributes, EntryKind, FsEntry};

use super::{FileList, FileListAction, FileListProps, RightButton};
use crate::test_window::open;

pub(super) const MODIFIED_MS: i64 = 1_791_920_400_000;

pub(super) fn entry(name: &str, kind: EntryKind, size: u64) -> FsEntry {
    FsEntry {
        name: ProviderPath::from_text(name),
        kind,
        size,
        modified_ms: Some(MODIFIED_MS),
        attributes: Attributes::default(),
    }
}

pub(super) fn sample_rows() -> Arc<[FsEntry]> {
    let mut hidden = entry(".env", EntryKind::File, 512);
    hidden.attributes.hidden = true;
    vec![
        entry("src", EntryKind::Folder, 0),
        entry("tests", EntryKind::Folder, 0),
        entry("Cargo.toml", EntryKind::File, 812),
        entry("layout.rs", EntryKind::File, 14_336),
        entry("docs", EntryKind::Link, 0),
        hidden,
    ]
    .into()
}

pub(super) fn generated_rows(count: usize) -> Arc<[FsEntry]> {
    (0..count)
        .map(|index| entry(&format!("bulk_{index:06}.jpg"), EntryKind::File, 4_096))
        .collect()
}

pub(super) fn props(rows: Arc<[FsEntry]>) -> FileListProps {
    let len = rows.len() as u64;
    FileListProps {
        folder: "core".into(),
        rows: rows.into(),
        view: ViewState::default(),
        marked: Arc::new(Selection::new(len)),
        is_active: true,
        filter: None,
        sort: crate::file_list::SortKey::default(),
        git: None,
    }
}

pub(super) struct Harness {
    pub props: FileListProps,
    pub focus: FocusHandle,
    pub height: Pixels,
    pub commands: Vec<Command>,
    pub actions: Vec<FileListAction>,
    pub page_rows: Vec<u64>,
    pub right_button: RightButton,
    pub is_finished: bool,
    pub listed: u64,
    pub find_results: Option<bool>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = FileList::new("left", self.props.clone())
            .track_focus(&self.focus)
            .right_button(self.right_button)
            .listing((self.is_finished, self.listed))
            .find_results(self.find_results)
            .on_command(cx.listener(|this, command: &Command, _, _| {
                this.commands.push(command.clone());
            }))
            .on_list_action(cx.listener(|this, action: &FileListAction, _, _| {
                this.actions.push(*action);
            }))
            .on_page_rows(cx.listener(|this, rows: &u64, _, _| this.page_rows.push(*rows)));
        div()
            .size_full()
            .child(div().h(self.height).flex().flex_col().child(list))
    }
}

pub(super) fn open_list(
    cx: &mut TestAppContext,
    props: FileListProps,
) -> (AnyWindowHandle, Entity<Harness>) {
    open_list_with(cx, props, RightButton::TotalCommander)
}

pub(super) fn open_list_with(
    cx: &mut TestAppContext,
    props: FileListProps,
    right_button: RightButton,
) -> (AnyWindowHandle, Entity<Harness>) {
    let (window, harness) = open(cx, |_, cx| Harness {
        props,
        focus: cx.focus_handle(),
        height: px(480.),
        commands: Vec::new(),
        actions: Vec::new(),
        page_rows: Vec::new(),
        right_button,
        is_finished: false,
        listed: 0,
        find_results: None,
    });
    cx.update_window(window, |_, window, cx| {
        let focus = harness.read(cx).focus.clone();
        window.focus(&focus, cx);
        window.render_frame(cx);
    })
    .expect("window");
    (window, harness)
}

pub(super) fn commands(harness: &Entity<Harness>, cx: &mut TestAppContext) -> Vec<Command> {
    harness.read_with(cx, |harness, _| harness.commands.clone())
}

pub(super) fn actions(harness: &Entity<Harness>, cx: &mut TestAppContext) -> Vec<FileListAction> {
    harness.read_with(cx, |harness, _| harness.actions.clone())
}
