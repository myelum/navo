use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::{AnyWindowHandle, FocusHandle, WeakEntity};
use navo_core::{Command, Location};

use super::body::{Attach, Host, OpenFile};
use super::editor::EditorBody;
use super::kinds::take_later;
use super::open::{Picked, load_or_text, load_while_alive, start};
use super::paged::PagedBody;
use super::{Kind, Slot, Viewer};
use crate::prelude::*;
use crate::window_view::NavoWindow;

const SAVE_TO_FOLLOW: &str = "Save or discard your edits to follow this file.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Pick {
    pub slot: Slot,
    pub edit: bool,
}

/// Where a reload that follows the file starts: at a line, at the end of the file, or paused on
/// the row holding a byte offset.
#[derive(Debug, Clone, Copy)]
enum FollowAt {
    Line(u64),
    End,
    Paused(u64),
}

struct Choice {
    kind: Kind,
    edit: bool,
    follow_from: Option<FollowAt>,
}

pub(super) struct Shown {
    pub picked: Picked,
    pub edit: bool,
}

impl Viewer {
    pub(in crate::window_view) fn focus_target(&self, cx: &App) -> FocusHandle {
        match &self.body {
            Some(body) => body.focus_handle(cx),
            None => self.focus.clone(),
        }
    }

    fn is_shown(&self, kind: &Kind) -> bool {
        self.body.is_some()
            && self
                .kind
                .as_ref()
                .is_some_and(|shown| shown.id() == kind.id())
    }

    fn switch_warning(&mut self, slot: Slot, cx: &mut App) -> bool {
        let Some(revision) = self.unsaved(cx) else {
            return false;
        };
        if self.switching == Some((slot, revision)) {
            return false;
        }
        self.switching = Some((slot, revision));
        let note = format!(
            "Unsaved changes. Ctrl+S saves; {} again discards them.",
            slot.alt_key()
        );
        self.say(note, cx);
        true
    }

    fn clear_body(&mut self) {
        self.body = None;
        self.swap = None;
        self.memory = None;
        self.disarm();
        self.message = None;
    }
}

impl NavoWindow {
    pub(super) fn host(&self, viewer: &Viewer, window: &Window, cx: &mut Context<Self>) -> Host {
        let this = cx.weak_entity();
        let open = Self::open_later(this.clone(), window.window_handle());
        Host {
            title: viewer.shown_title(),
            location: viewer.location.clone(),
            hooks: viewer.guide.clone().unwrap_or_else(|| self.files.clone()),
            carried: viewer.carried.clone(),
            is_preview: false,
            on_saved: Rc::new(move |cx| {
                let this = this.clone();
                cx.defer(move |cx| {
                    let _ = this.update(cx, Self::refresh_after_save);
                });
            }),
            open,
        }
    }

    pub(in crate::window_view) fn open_later(
        this: WeakEntity<Self>,
        handle: AnyWindowHandle,
    ) -> OpenFile {
        Rc::new(move |location, cx| {
            let this = this.clone();
            cx.defer(move |cx| Self::open_in(&this, handle, location, cx));
        })
    }

    fn open_in(this: &WeakEntity<Self>, handle: AnyWindowHandle, location: Location, cx: &mut App) {
        let _ = cx.update_window(handle, |_, window, cx| {
            this.update(cx, |view, cx| view.view_location(location, window, cx))
        });
    }

    fn refresh_after_save(&mut self, cx: &mut Context<Self>) {
        if let Some(viewer) = self.viewer.as_mut() {
            viewer.adopt_saved_encoding(cx);
        }
        let _ = self.browser.command(&Command::PaneRefresh);
        cx.notify();
    }

    pub(super) fn show_loaded(
        &mut self,
        mut shown: Shown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(viewer) = &self.viewer else {
            return;
        };
        let host = self.host(viewer, window, cx);
        let later = take_later(&mut shown.picked.loaded, shown.edit);
        let Picked { kind, loaded, note } = shown.picked;
        let attached = loaded.and_then(|loaded| {
            let attach = Attach {
                loaded,
                host,
                edit: shown.edit,
            };
            crate::assets::load_mono_fonts(cx);
            kind.attach(attach, window, cx)
        });
        let Some(viewer) = &mut self.viewer else {
            return;
        };
        viewer.opening = None;
        viewer.kind = Some(kind);
        viewer.carried = None;
        viewer.clear_body();
        match attached {
            Ok(body) => {
                viewer.body = Some(body);
                viewer.memory = viewer.kind.as_ref().map(|kind| {
                    super::hold_memory(&super::VIEWER_DOCUMENTS, kind, &viewer.sniff(), cx)
                });
            }
            Err(message) => viewer.message = Some(message.into()),
        }
        if let (Some(entry), Some(body)) = (viewer.start_entry.take(), &viewer.body) {
            select_member(body.as_ref(), &entry, cx);
        }
        if let (Some(line), Some(body)) = (viewer.start_line.take(), &viewer.body) {
            body.go_to_line(line, window, cx);
        }
        if let Some(note) = super::merged_note(note, viewer.start_note.take()) {
            viewer.say(note, cx);
        }
        viewer.note_detected(cx);
        window.focus(&viewer.focus_target(cx), cx);
        let _ = window.focused_input(cx);
        self.plan_swap(later, window, cx);
        self.show_parts(cx);
        cx.notify();
    }

    pub(super) fn show_slot(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let Some(viewer) = &mut self.viewer else {
            return;
        };
        let kind = if pick.edit {
            viewer.editable_kind()
        } else {
            viewer.next_in(pick.slot)
        };
        let Some(kind) = kind else {
            return;
        };
        if viewer.is_shown(&kind) || viewer.switch_warning(pick.slot, cx) {
            cx.notify();
            return;
        }
        if viewer.unsaved(cx).is_some()
            && let Some(body) = viewer.body.as_ref()
        {
            body.discard_draft(cx);
        }
        let reused = match &viewer.body {
            Some(body) => kind.reuse(body.as_ref(), &viewer.sniff(), cx),
            None => false,
        };
        if reused {
            viewer.swap = None;
            viewer.kind = Some(kind);
            viewer.relex(cx);
            window.focus(&viewer.focus_target(cx), cx);
            self.show_parts(cx);
            cx.notify();
            return;
        }
        let choice = Choice {
            kind,
            edit: pick.edit,
            follow_from: None,
        };
        self.load_kind(choice, window, cx);
    }

    /// Reloads the shown kind; a followed log stays followed, from the end of the file, and a
    /// paused one stays paused on the row it showed.
    pub(super) fn reload_kind(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.viewer.as_ref().and_then(|viewer| viewer.kind.clone()) else {
            return;
        };
        let follow_from = self.followed_from(cx);
        let choice = Choice {
            kind,
            edit: false,
            follow_from,
        };
        self.load_kind(choice, window, cx);
    }

    /// Where a reload must resume the Follow the shown paged view has, or `None` without one.
    fn followed_from(&self, cx: &App) -> Option<FollowAt> {
        let paged = self.viewer.as_ref()?.body.as_ref()?;
        let paged = PagedBody::of(paged.as_ref())?.0.read(cx);
        match paged.paused_at() {
            Some(offset) => Some(FollowAt::Paused(offset)),
            None => paged.is_following().then_some(FollowAt::End),
        }
    }

    fn load_kind(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let Choice {
            kind,
            edit,
            follow_from,
        } = choice;
        let Some(viewer) = &self.viewer else {
            return;
        };
        let request = self.request(viewer);
        let sniffed = (viewer.head.clone(), viewer.title.to_string());
        let kinds = viewer.kinds.clone();
        let opening = start(
            window,
            cx,
            move |turn| {
                let sniff = super::Sniff {
                    head: &sniffed.0.bytes,
                    name: &sniffed.1,
                    len: sniffed.0.len,
                };
                match follow_from {
                    Some(_) => Picked {
                        loaded: load_while_alive(turn.alive, &kind, || request.paged_text()),
                        kind,
                        note: None,
                    },
                    None => load_or_text(&kinds, kind, request.loader(&sniff, turn)),
                }
            },
            move |view: &mut Self, picked, window, cx| {
                if view.restart_if_superseded(window, cx) {
                    return;
                }
                view.show_loaded(Shown { picked, edit }, window, cx);
                if let Some(at) = follow_from {
                    view.follow_shown_from(at, cx);
                }
            },
        );
        if let Some(viewer) = &mut self.viewer {
            if let Some(carried) = viewer.body.as_ref().and_then(|body| body.carry(cx)) {
                viewer.carried = Some(carried);
            }
            viewer.clear_body();
            viewer.opening = Some(opening);
            window.focus(&viewer.focus, cx);
            let _ = window.focused_input(cx);
        }
        cx.notify();
    }

    pub(super) fn follow_from_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(viewer) = &mut self.viewer else {
            return false;
        };
        let Some(body) = viewer.body.as_ref() else {
            return false;
        };
        if body.is_dirty(cx) {
            viewer.say(SAVE_TO_FOLLOW, cx);
            cx.notify();
            return true;
        }
        let editor = body
            .as_any()
            .downcast_ref::<EditorBody>()
            .filter(|_| !body.is_editing(cx));
        let (Some(editor), Some(kind)) = (editor, viewer.kind.clone()) else {
            return false;
        };
        let line = editor.0.read(cx).cursor_row(cx) + 1;
        let choice = Choice {
            kind,
            edit: false,
            follow_from: Some(FollowAt::Line(line)),
        };
        self.load_kind(choice, window, cx);
        true
    }

    fn follow_shown_from(&mut self, at: FollowAt, cx: &mut Context<Self>) {
        if let Some(viewer) = &self.viewer {
            viewer.relex(cx);
        }
        let paged = self
            .viewer
            .as_ref()
            .and_then(|viewer| viewer.body.as_ref())
            .and_then(|body| PagedBody::of(body.as_ref()))
            .map(|paged| paged.0.clone());
        if let Some(paged) = paged {
            paged.update(cx, |paged, cx| match at {
                FollowAt::Line(line) => paged.follow_from_line(line, cx),
                FollowAt::End => paged.follow_from_end(cx),
                FollowAt::Paused(offset) => paged.follow_paused_at(offset, cx),
            });
        }
    }
}

/// Selects the member at `path` when `body` shows an archive.
pub(super) fn select_member(body: &dyn super::ViewerBody, path: &str, cx: &mut App) {
    if let Some(archive) = body.as_any().downcast_ref::<super::archive::ArchiveBody>() {
        archive
            .0
            .update(cx, |archive, cx| archive.select_entry(path, cx));
    }
}
