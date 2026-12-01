use std::any::Any;
use std::rc::Rc;

use gpui_kit::{AnyView, FocusHandle};
use navo_core::Location;
use navo_core::encoding::TextEncoding;
use navo_core::marks::{Bookmarks, MarkSet};

use super::FileHooks;
use super::parts::PartSet;
use super::save_as::SaveAs;
use super::status_line::Status;
use crate::prelude::*;
use crate::settings::Values;

pub type Key = (&'static str, &'static str);
pub type OpenFile = Rc<dyn Fn(Location, &mut App)>;

pub enum BodyKeys {
    Modal(Vec<Key>),
    Normal(Vec<Key>),
}

#[derive(Clone)]
pub struct Host {
    pub title: SharedString,
    pub location: Location,
    pub hooks: FileHooks,
    pub on_saved: Rc<dyn Fn(&mut App)>,
    pub open: OpenFile,
    pub carried: Option<Carried>,
    pub is_preview: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Carried {
    pub marks: MarkSet,
    pub bookmarks: Option<Bookmarks>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyAct {
    Mark(u8),
    ClearMarks,
    ToggleBookmark,
    StepBookmark { backward: bool },
    LineEnds,
    Follow,
}

pub use super::menu::MenuEntry;

pub struct Attach {
    pub loaded: Box<dyn Any + Send>,
    pub host: Host,
    pub edit: bool,
}

pub trait ViewerBody: Any {
    fn view(&self) -> AnyView;
    fn focus_handle(&self, cx: &App) -> FocusHandle;
    fn keys(&self, cx: &App) -> BodyKeys;
    fn find_again(&self, backward: bool, window: &mut Window, cx: &mut App);
    fn set_note(&self, note: SharedString, cx: &mut App);
    fn as_any(&self) -> &dyn Any;

    fn is_editing(&self, _: &App) -> bool {
        false
    }

    fn is_typing(&self, _: &App) -> bool {
        false
    }

    fn takes_letters(&self, _: &App) -> bool {
        false
    }

    fn can_start_editing(&self, _: &App) -> bool {
        false
    }

    fn start_editing(&self, _: &mut App) -> bool {
        false
    }

    fn is_dirty(&self, _: &App) -> bool {
        false
    }

    fn revision(&self, _: &App) -> u64 {
        0
    }

    fn save(&self, _: &mut App) {}

    /// Cancels any pending autosave and deletes the stored draft after edits are explicitly discarded.
    fn discard_draft(&self, _: &mut App) {}

    /// While a "changed on disk" overwrite waits to be confirmed, shows that warning again and
    /// returns true; a click must then do nothing more. A body that does not answer counts as
    /// waiting, so a click can never confirm an overwrite.
    fn repeat_overwrite_warning(&self, _: &mut App) -> bool {
        true
    }

    fn act(&self, _: BodyAct, _: &mut Window, _: &mut App) {}

    fn go_to_line(&self, _line: u64, _: &mut Window, _: &mut App) {}

    fn carry(&self, _: &App) -> Option<Carried> {
        None
    }

    fn menu(&self, _by_pointer: bool, _: &mut App) -> Vec<MenuEntry> {
        Vec::new()
    }

    fn menu_closed(&self, _: &mut App) {}

    fn menu_anchor(&self, _: &App) -> Option<Point<Pixels>> {
        None
    }

    fn parts(&self, _: &App) -> Option<&'static PartSet> {
        None
    }

    fn show_parts(&self, _: &Values, _: &mut App) {}

    /// Extra View-menu toggles the body runs itself (not saved view parts), placed after the parts.
    fn view_tools(&self, _: &App) -> Vec<MenuEntry> {
        Vec::new()
    }

    /// Whether the body soft-wraps long lines now, or None when it offers no soft-wrap choice.
    fn soft_wrap(&self, _: &App) -> Option<bool> {
        None
    }

    /// Sets whether the body soft-wraps long lines while it edits (`on`).
    fn show_soft_wrap(&self, _on: bool, _: &mut App) {}

    fn encoding(&self, _: &App) -> Option<TextEncoding> {
        None
    }

    /// The conversion the next save applies, or None when the body is not editing text.
    fn save_as(&self, _: &App) -> Option<SaveAs> {
        None
    }

    /// Sets the conversion the next save applies; a body that cannot save ignores it.
    fn set_save_as(&self, _: SaveAs, _: &mut App) {}

    /// The language name the body highlights with, or None when it has no language.
    fn language(&self, _: &App) -> Option<SharedString> {
        None
    }

    /// What the viewer's status line shows for this body, or None when the body has no line.
    fn status(&self, _: &App) -> Option<Status> {
        None
    }
}
