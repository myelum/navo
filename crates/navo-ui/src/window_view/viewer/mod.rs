mod acts;
mod archive;
pub(in crate::window_view) mod background;
mod body;
mod cancel;
mod description;
mod editor;
mod encoding;
mod files;
mod font;
mod footprint;
mod guide;
mod image;
mod keys;
pub(in crate::window_view) mod keys_bar;
mod kinds;
mod language;
mod lister;
mod lsp;
mod map;
mod markdown;
mod mdf;
mod memory;
mod menu;
mod modes;
mod open;
mod outline;
mod paged;
pub(in crate::window_view) mod parts;
mod pdf;
pub(in crate::window_view) mod rich_header;
mod save_as;
pub(in crate::window_view) mod search;
pub(in crate::window_view) mod space;
mod status_line;
mod swap;
mod syntax;
mod table;
mod trace;
mod tree;
mod view;
pub(in crate::window_view) mod view_menu;

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::{Bounds, FocusHandle, Subscription};
use navo_core::Location;
use navo_core::encoding::{Encoding, TextEncoding};

pub use archive::{ArchiveSource, ArchiveView};
pub use body::{Attach, BodyAct, BodyKeys, Carried, Host, Key, MenuEntry, ViewerBody};
pub use encoding::encoding_picker;
pub use files::{
    FileHooks, FileStamp, FileText, Head, HexFileStamp, HexSave, HexSaveError, HexSaved, IndexRun,
    Paged, ReadBytes, Reopen, Save, SaveError, Saved, SharedSource,
};
pub use font::{FontFace, FontView};
pub(in crate::window_view) use footprint::{PREVIEW_BODY, VIEWER_DOCUMENTS, hold as hold_memory};
pub use image::{ExifEntry, IMAGE_LIMIT, ImageView, Picture, decode_image};
pub use keys::bind_keys;
pub(in crate::window_view) use keys::{
    ActualSize, BackspaceKey, ChooseEncoding, ChooseLanguage, ClearMarks, CloseViewer,
    CopyColourHex, CopyColourOklch, CopyColourRgb, CopyFilePath, CopyImage, CopyPathLine, EditFile,
    FindAll, FindNext, FindPrevious, FindSelection, FitImage, FocusPreview, KeepViewDefault,
    LeavePreview, ListClose, ListerHex, ListerRich, ListerText, Mark1, Mark2, Mark3, Mark4, Mark5,
    Mark6, Mark7, Mark8, MatchCase, NewerSearch, NextBookmark, NextFile, OlderSearch, OpenFind,
    OpenReplace, PreviousBookmark, PreviousFile, ReplaceAll, ResetView, SaveFile, ShowHex,
    ShowLineEnds, ShowMenu, ShowRich, ShowText, SpaceKey, ToggleBookmark, ToggleCharts,
    ToggleEyedropper, ToggleFollow, ToggleInfo, ToggleLineNumbers, ToggleMemoryStrip,
    ToggleOpensInspector, TogglePreview, ToggleRegex, ToggleRowBars, ToggleSoftWrap,
    ToggleSvgSource, ToggleUsageBars, ToggleWhoUses, ViewMenu, ZoomIn, ZoomOut,
};
pub use keys::{Back, FindOnEnter, LeftDrawer, OpenGoTo, RightDrawer};
pub use kinds::{Declined, EDIT_LIMIT, Kind, Kinds, Load, Loaded, Slot, Sniff, ViewerKind, named};
pub use lsp::{
    DiagnosticsSink, LspDiagnostic, LspHover, LspLocation, LspOpen, LspPosition, LspRange,
    LspSession, LspSeverity, OpenLsp, no_lsp,
};
pub use menu::viewer_menu;
pub use paged::{PagedKind, PagedView};
pub use pdf::{OpenPdf, PdfLook, PdfPages, PdfStart, PdfView};
pub use save_as::{LineEnding, SaveAs};
pub use search::memory::MemoryLink;
pub use shared_actions::*;
use sidewise_ui::window_view::viewer::shared_actions;
pub use space::{FileBytes, FileBytesBar, FilePart, Legend, RegionHead, UsageBar, UsageLine};
pub use space::{
    Item as StripItem, Label as StripLabel, MemoryStrip, Step as StripStep, StripData, StripEvent,
};
pub use space::{Treemap, TreemapEvent, TreemapGroup, TreemapPart};
pub(in crate::window_view) use tree::FilterBack;
pub use view_menu::view_menu;

use super::NavoWindow;
use crate::commands::CommandEntry;
use crate::prelude::*;
use open::Opening;
pub(super) use open::{Opened, Picked, Request, Turn, sniff_and_load};
use syntax::LanguageChoice;

/// GPUI key context active while any file viewer is open.
pub const CONTEXT: &str = "Viewer";

#[cfg(any(test, feature = "test-support"))]
pub(in crate::window_view) fn is_editor(body: &dyn ViewerBody) -> bool {
    body.as_any().is::<editor::EditorBody>()
}

#[cfg(any(test, feature = "test-support"))]
impl Viewer {
    pub(in crate::window_view) fn body_ref(&self) -> Option<&dyn ViewerBody> {
        self.body.as_deref()
    }

    pub(in crate::window_view) fn kind_id(&self) -> Option<&'static str> {
        self.kind.as_ref().map(|kind| kind.id())
    }
}

#[cfg(test)]
pub(in crate::window_view) fn paged_top(body: &dyn ViewerBody, cx: &App) -> Option<u64> {
    paged::PagedBody::of(body).map(|paged| paged.0.read(cx).top)
}
const PAGED_CONTEXT: &str = "Paged";
const EDITOR_CONTEXT: &str = "Editor";
const IMAGE_CONTEXT: &str = "Image";
pub(super) const LINE_BREAK: &str = if cfg!(windows) { "\r\n" } else { "\n" };
const LEAVE_WARNING: &str = "Unsaved changes. Ctrl+S saves; Esc again discards them.";

/// Where inside a file a search hit sits.
pub(in crate::window_view) enum HitSpot {
    File,
    Line(u64),
    /// A member of the archive being viewed, by its `/`-separated path.
    Member(String),
}

pub(super) struct Viewer {
    location: Location,
    title: SharedString,
    focus: FocusHandle,
    head: Head,
    kinds: Vec<Kind>,
    kind: Option<Kind>,
    body: Option<Box<dyn ViewerBody>>,
    opening: Option<Opening>,
    swap: Option<swap::Swap>,
    leaving: Option<u64>,
    switching: Option<(Slot, u64)>,
    message: Option<SharedString>,
    carried: Option<Carried>,
    menu: Option<(Entity<crate::context_menu::ContextMenu>, Subscription)>,
    is_view_menu: bool,
    /// The focus held when the View menu opened, so a picker it opens can hand focus back there.
    focus_before_view_menu: Option<FocusHandle>,
    parts: parts::ViewParts,
    /// The status line's last model; it stays while the file is read again.
    status: Option<status_line::Status>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    start_line: Option<u64>,
    start_entry: Option<String>,
    start_note: Option<SharedString>,
    encoding: Option<&'static Encoding>,
    detected: Option<TextEncoding>,
    /// A pending discard confirmation for a re-encoding: (revision, requested encoding).
    reencoding: Option<(u64, Option<&'static Encoding>)>,
    language: LanguageChoice,
    /// A pending discard confirmation for a language change: (revision, requested choice).
    relanguage: Option<(u64, LanguageChoice)>,
    memory: Option<crate::primitives::AppHeld>,
    guide: Option<FileHooks>,
    from_browse: bool,
}

fn merged_note(load: Option<&'static str>, start: Option<SharedString>) -> Option<SharedString> {
    match (load, start) {
        (Some(load), Some(start)) => Some(format!("{load} {start}").into()),
        (load, start) => start.or(load.map(SharedString::new_static)),
    }
}

fn platform_lines(text: &str) -> String {
    text.replace('\n', LINE_BREAK)
}

impl Viewer {
    fn new(location: Location, focus: FocusHandle) -> Self {
        let title: SharedString = location
            .name()
            .map_or_else(|| location.as_str().to_owned(), |name| name.to_text())
            .into();
        Self {
            location,
            title,
            focus,
            head: Head::default(),
            kinds: Vec::new(),
            kind: None,
            body: None,
            opening: None,
            swap: None,
            leaving: None,
            switching: None,
            message: None,
            carried: None,
            menu: None,
            is_view_menu: false,
            focus_before_view_menu: None,
            parts: parts::ViewParts::default(),
            status: None,
            bounds: Rc::default(),
            start_line: None,
            start_entry: None,
            start_note: None,
            encoding: None,
            detected: None,
            reencoding: None,
            language: LanguageChoice::default(),
            relanguage: None,
            memory: None,
            guide: None,
            from_browse: false,
        }
    }

    fn sniff(&self) -> Sniff<'_> {
        Sniff {
            head: &self.head.bytes,
            name: &self.title,
            len: self.head.len,
        }
    }

    fn editable_kind(&self) -> Option<Kind> {
        if self.is_guide() {
            return None;
        }
        let sniff = self.sniff();
        self.kinds
            .iter()
            .find(|kind| kind.editable(&sniff))
            .cloned()
    }

    fn next_in(&self, slot: Slot) -> Option<Kind> {
        let in_slot: Vec<&Kind> = self
            .kinds
            .iter()
            .filter(|kind| kind.slot() == slot)
            .collect();
        let shown = self.kind.as_ref().map(|kind| kind.id());
        let at = in_slot.iter().position(|kind| Some(kind.id()) == shown);
        let next = at.map_or(0, |at| (at + 1) % in_slot.len());
        in_slot.get(next).map(|kind| Kind::clone(kind))
    }

    fn is_editing(&self, cx: &App) -> bool {
        self.body.as_ref().is_some_and(|body| body.is_editing(cx))
    }

    fn unsaved(&self, cx: &App) -> Option<u64> {
        self.body
            .as_ref()
            .filter(|body| body.is_dirty(cx))
            .map(|body| body.revision(cx))
    }

    /// Drops every pending "do it again to discard" confirmation.
    fn disarm(&mut self) {
        self.leaving = None;
        self.switching = None;
        self.reencoding = None;
        self.relanguage = None;
    }

    fn say(&mut self, note: impl Into<SharedString>, cx: &mut App) {
        let note = note.into();
        match &self.body {
            Some(body) => body.set_note(note, cx),
            None => self.message = Some(note),
        }
    }
}

impl NavoWindow {
    pub(super) fn view_row(&mut self, row: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(location) = self.row_location(row) {
            self.view_location(location, window, cx);
        }
    }

    fn row_location(&self, row: u64) -> Option<Location> {
        let tab = self.browser.state().active_tab();
        tab.listing()
            .and_then(|listing| listing.get(row))
            .filter(|entry| !entry.is_folder)
            .and_then(|entry| tab.entry_location(&entry.name).ok())
    }

    pub(in crate::window_view) fn view_location(
        &mut self,
        location: Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut viewer = Viewer::new(location, cx.focus_handle());
        viewer.opening = Some(self.open_file(&viewer, window, cx));
        self.show_viewer(viewer, window, cx);
    }

    pub(in crate::window_view) fn select_archive_entry(&mut self, path: String) {
        if let Some(viewer) = &mut self.viewer {
            viewer.start_entry = Some(path);
        }
    }

    pub(in crate::window_view) fn open_viewer_at_line(
        &mut self,
        line: Option<u64>,
        note: Option<SharedString>,
    ) {
        if let Some(viewer) = &mut self.viewer {
            viewer.start_line = line;
            viewer.start_note = note;
        }
    }

    /// Shows a search hit. The viewer already open on that file is kept, with its unsaved edits;
    /// another file passes the unsaved-change guard before it replaces the viewer.
    pub(in crate::window_view) fn view_hit(
        &mut self,
        location: Location,
        spot: HitSpot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_open = self
            .viewer
            .as_ref()
            .is_some_and(|viewer| viewer.location.same_place(&location));
        if is_open {
            return self.jump_in_viewer(spot, window, cx);
        }
        if self.warn_unsaved(cx) {
            return self.jump_in_viewer(HitSpot::File, window, cx);
        }
        self.view_location(location, window, cx);
        match spot {
            HitSpot::File => {}
            HitSpot::Line(line) => self.open_viewer_at_line(Some(line), None),
            HitSpot::Member(path) => self.select_archive_entry(path),
        }
    }

    /// Focuses the open viewer and moves to `spot` in the document it already holds, or once
    /// that document arrives.
    fn jump_in_viewer(&mut self, spot: HitSpot, window: &mut Window, cx: &mut Context<Self>) {
        let Some(viewer) = &mut self.viewer else {
            return;
        };
        let Some(body) = &viewer.body else {
            match spot {
                HitSpot::File => {}
                HitSpot::Line(line) => viewer.start_line = Some(line),
                HitSpot::Member(path) => viewer.start_entry = Some(path),
            }
            window.focus(&viewer.focus, cx);
            return;
        };
        match spot {
            HitSpot::File => {}
            HitSpot::Line(line) => body.go_to_line(line, window, cx),
            HitSpot::Member(path) => modes::select_member(body.as_ref(), &path, cx),
        }
        window.focus(&viewer.focus_target(cx), cx);
        cx.notify();
    }

    fn step_to(&mut self, location: Location, window: &mut Window, cx: &mut Context<Self>) {
        let in_flight = self
            .viewer
            .as_mut()
            .and_then(|viewer| viewer.opening.take());
        let Some(mut opening) = in_flight else {
            return self.view_location(location, window, cx);
        };
        opening.supersede();
        let mut viewer = Viewer::new(location, cx.focus_handle());
        viewer.opening = Some(opening);
        self.show_viewer(viewer, window, cx);
    }

    fn show_viewer(&mut self, mut viewer: Viewer, window: &mut Window, cx: &mut Context<Self>) {
        super::button_bar::raster_cache::clear_picker_cache(cx);
        self.browser.dialog_opened();
        viewer.from_browse = self.preview.is_browsing(window, cx);
        let focus = viewer.focus.clone();
        window.defer(cx, move |window, cx| {
            window.focus(&focus, cx);
            let _ = window.focused_input(cx);
        });
        self.viewer = Some(viewer);
        cx.notify();
    }

    /// The palette entries of the open viewer's kind: the view toggles it owns, or none.
    pub(super) fn viewer_commands(&self) -> Vec<CommandEntry> {
        let Some(kind) = self.viewer.as_ref().and_then(|viewer| viewer.kind.as_ref()) else {
            return Vec::new();
        };
        kind.commands()
            .iter()
            .map(|&spec| CommandEntry {
                spec,
                enabled: true,
                in_palette: true,
                arg: None,
            })
            .collect()
    }

    pub(super) fn warn_unsaved(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(viewer) = self.viewer.as_mut() else {
            return false;
        };
        let Some(revision) = viewer.unsaved(cx) else {
            return false;
        };
        if viewer.leaving == Some(revision) {
            return false;
        }
        viewer.leaving = Some(revision);
        viewer.say(LEAVE_WARNING, cx);
        cx.notify();
        true
    }

    fn close_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.warn_unsaved(cx) {
            return;
        }
        if let Some(viewer) = self.viewer.as_ref()
            && viewer.unsaved(cx).is_some()
            && let Some(body) = viewer.body.as_ref()
        {
            body.discard_draft(cx);
        }
        let from_browse = self.viewer.take().is_some_and(|viewer| viewer.from_browse);
        if from_browse && self.preview.is_open() {
            let target = self.preview.browse_target(cx);
            window.focus(&target, cx);
        } else {
            self.focus_core_pane(window, cx);
        }
        // Flush gpui-component's focused_input slot so a closed EditorState is dropped now.
        let _ = window.focused_input(cx);
        cx.notify();
    }
}

#[cfg(test)]
impl NavoWindow {
    pub(in crate::window_view) fn viewer_text(&self, cx: &App) -> Option<String> {
        let body = self.viewer.as_ref()?.body.as_ref()?;
        let editor = body.as_any().downcast_ref::<editor::EditorBody>()?;
        Some(editor.editor(cx).read(cx).value().to_string())
    }

    pub(in crate::window_view) fn viewer_archive_entry(&self, cx: &App) -> Option<String> {
        let body = self.viewer.as_ref()?.body.as_ref()?;
        let archive = body.as_any().downcast_ref::<archive::ArchiveBody>()?;
        Some(archive.0.read(cx).selected_entry().to_owned())
    }

    pub(in crate::window_view) fn viewer_location(&self) -> Option<&Location> {
        self.viewer.as_ref().map(|viewer| &viewer.location)
    }

    pub(in crate::window_view) fn viewer_cursor_line(&self, cx: &App) -> Option<u32> {
        let body = self.viewer.as_ref()?.body.as_ref()?;
        let editor = body.as_any().downcast_ref::<editor::EditorBody>()?;
        Some(editor.editor(cx).read(cx).cursor_position().line)
    }

    pub(in crate::window_view) fn viewer_editor(
        &self,
        cx: &App,
    ) -> Option<Entity<gpui_kit::component::input::EditorState>> {
        let body = self.viewer.as_ref()?.body.as_ref()?;
        let editor = body.as_any().downcast_ref::<editor::EditorBody>()?;
        Some(editor.editor(cx))
    }
}

#[cfg(test)]
mod tests;
