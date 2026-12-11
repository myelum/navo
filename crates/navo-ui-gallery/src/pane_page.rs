use std::sync::Arc;

#[cfg(test)]
use gpui_kit::TestSupportExt as _;
use navo_core::{
    AppState, Command, CursorMove, Effect, Event, Location, ProviderId, Selection, ViewState,
    apply, apply_event,
};
use navo_fs::{EntryKind, FsEntry};
use navo_ui::FocusHandle;
use navo_ui::chrome_texture::{ChromeLayerSpec, ChromeSurface, chrome_layer_owned};
use navo_ui::file_list::{FileList, FileListAction, FileListProps};
use navo_ui::fkey_bar::FKeyBar;
use navo_ui::pane_chrome::{PaneTabs, PathBar, pane_card, path_segments};
use navo_ui::prelude::*;
use navo_ui::status_bar::{StatusBar, StatusBarProps};
use navo_ui::tokens::{self, Theme};
use navo_ui::{HeaderSearch, NavoTitleBar};

use crate::pane_sample::{self, FKEYS};

const FREE_BYTES: u64 = 512_110_190_592;

pub struct PanePage {
    state: AppState,
    rows: Arc<[FsEntry]>,
    focus: FocusHandle,
}

pub fn location(text: &str) -> Location {
    Location::new(text).unwrap_or_else(|_| Location::provider_root(ProviderId::local()))
}

pub fn run_on(state: &mut AppState, rows: &[FsEntry], command: &Command) {
    let effects = apply(state, command).unwrap_or_default();
    for effect in effects {
        if let Effect::ListFolder {
            tab,
            location,
            request,
        } = effect
        {
            let listing = pane_sample::listing(rows);
            apply_event(
                state,
                Event::ListingLoaded {
                    tab,
                    location,
                    request,
                    listing,
                },
            );
        }
    }
}

impl PanePage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            state: AppState::new(location(r"D:\work\commander")),
            rows: pane_sample::rows(),
            focus: cx.focus_handle(),
        };
        let core = location(r"D:\work\commander\crates\core");
        page.run(&Command::PaneRefresh);
        page.run(&Command::PaneOpenTab {
            location: Some(core),
        });
        for row in [7, 9, 4] {
            page.run(&Command::PaneCursorMove {
                to: CursorMove::Row(row),
            });
            if row != 4 {
                page.run(&Command::SelectionToggle);
            }
        }
        page
    }

    fn run(&mut self, command: &Command) {
        run_on(&mut self.state, &self.rows, command);
    }

    fn open(&mut self, action: FileListAction) {
        let tab = self.state.active_tab();
        let target = match action {
            FileListAction::Up => tab.location().parent(),
            FileListAction::Open(row) => usize::try_from(row)
                .ok()
                .and_then(|index| self.rows.get(index))
                .and_then(|entry| tab.location().join(&entry.name).ok()),
            FileListAction::SwitchPane
            | FileListAction::Operate(_)
            | FileListAction::CopyToClipboard
            | FileListAction::CopyPath
            | FileListAction::CutToClipboard
            | FileListAction::Paste
            | FileListAction::Filter(_)
            | FileListAction::Rename(_)
            | FileListAction::NewFolder
            | FileListAction::NewFile
            | FileListAction::SelectPattern { .. }
            | FileListAction::Sort(_)
            | FileListAction::ResizeColumn { .. }
            | FileListAction::Edit { .. }
            | FileListAction::View(_)
            | FileListAction::ContextMenu { .. }
            | FileListAction::BackgroundMenu { .. }
            | FileListAction::MenuPrefetch { .. }
            | FileListAction::MenuCancel
            | FileListAction::GitMenu { .. }
            | FileListAction::GitRun { .. } => None,
        };
        if let Some(location) = target {
            self.run(&Command::PaneNavigate { location });
        }
    }

    fn set_page_rows(&mut self, rows: u64) {
        let pane = self.state.focused_pane();
        apply_event(&mut self.state, Event::PageRowsChanged { pane, rows });
    }

    fn list_props(&self) -> FileListProps {
        let tab = self.state.active_tab();
        let folder = path_segments(tab.location())
            .last()
            .map(|segment| segment.label.clone())
            .unwrap_or_default();
        FileListProps {
            folder,
            rows: self.rows.clone().into(),
            view: tab.view(),
            marked: Arc::new(tab.selection().clone()),
            is_active: true,
            filter: None,
            sort: navo_ui::file_list::SortKey::default(),
            git: None,
        }
    }

    fn status(&self) -> StatusBarProps {
        status_of(&self.rows, self.state.active_tab().selection())
    }

    fn tab_titles(&self) -> (Vec<SharedString>, usize) {
        let pane = self.state.pane(self.state.focused_pane());
        let titles = pane
            .map(|pane| {
                pane.tabs()
                    .iter()
                    .filter_map(|tab| path_segments(tab.location()).pop())
                    .map(|segment| segment.label)
                    .collect()
            })
            .unwrap_or_default();
        (titles, pane.map_or(0, |pane| pane.active_index()))
    }
}

pub fn status_of(rows: &[FsEntry], marked: &Selection) -> StatusBarProps {
    let mut status = StatusBarProps {
        free_bytes: Some(FREE_BYTES),
        ..StatusBarProps::default()
    };
    for (row, entry) in (0..).zip(rows) {
        let is_folder = entry.kind == EntryKind::Folder;
        status.folders += u64::from(is_folder);
        status.files += u64::from(!is_folder);
        status.bytes += entry.size;
        if marked.is_marked(row) {
            status.marked += 1;
            status.marked_bytes += entry.size;
        }
    }
    status
}

impl PanePage {
    fn file_list(&self, cx: &mut Context<Self>) -> FileList {
        FileList::new("pane-list", self.list_props())
            .track_focus(&self.focus)
            .on_command(cx.listener(|this: &mut Self, command: &Command, _, cx| {
                this.run(command);
                cx.notify();
            }))
            .on_list_action(
                cx.listener(|this: &mut Self, action: &FileListAction, _, cx| {
                    this.open(*action);
                    cx.notify();
                }),
            )
            .on_page_rows(
                cx.listener(|this: &mut Self, rows: &u64, _, _| this.set_page_rows(*rows)),
            )
    }

    fn path_bar(&self, cx: &mut Context<Self>) -> PathBar {
        let location = self.state.active_tab().location().clone();
        PathBar::new("pane-path", location).on_navigate(cx.listener(
            |this: &mut Self, location: &Location, _, cx| {
                this.run(&Command::PaneNavigate {
                    location: location.clone(),
                });
                cx.notify();
            },
        ))
    }
}

impl Render for PanePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let (titles, active) = self.tab_titles();
        let tabs = PaneTabs::new("pane-tabs", titles, active).on_command(cx.listener(
            |this: &mut Self, command: &Command, _, cx| {
                this.run(command);
                cx.notify();
            },
        ));
        let pane = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(tabs)
            .child(self.path_bar(cx))
            .child(self.file_list(cx))
            .child(StatusBar::new("pane-status", self.status()));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(t.colors.surface)
            .child(pane)
            .child(FKeyBar::new("pane-fkeys", FKEYS))
    }
}

/// Owner tag recorded for the focused pane header on [`ChromeTexturesPage`].
pub const ACTIVE_PANE_OWNER: u64 = 1;
/// Owner tag for the unfocused pane on [`ChromeTexturesPage`] (must remain at 0 texture draws).
#[cfg(test)]
pub const INACTIVE_PANE_OWNER: u64 = 2;

/// Dual-pane chrome showcase pairing allowlisted textured surfaces (title bar, active pane header,
/// empty-folder banner) against strictly flat surfaces (inactive pane header, populated rows, status bars).
pub struct ChromeTexturesPage {
    rows: Arc<[FsEntry]>,
    active_left: bool,
}

impl ChromeTexturesPage {
    /// Builds the chrome-texture showcase with sample rows for the populated pane.
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            rows: pane_sample::rows(),
            active_left: true,
        }
    }

    /// Switches which pane holds focus so tests can verify active/inactive header draw ownership.
    #[cfg(test)]
    pub fn set_active_left(&mut self, active_left: bool, cx: &mut Context<Self>) {
        self.active_left = active_left;
        cx.notify();
    }

    fn header(
        t: &Theme,
        owner: u64,
        is_active: bool,
        (path, title): (&str, &'static str),
        window: &Window,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        let top_radius = (t.radii.pane - px(2.)).max(px(0.));
        let texture = is_active
            .then(|| {
                chrome_layer_owned(
                    ChromeLayerSpec::top_rounded(
                        ChromeSurface::ActivePaneHeader,
                        t.panes.active,
                        top_radius,
                    ),
                    owner,
                    window,
                    cx,
                )
            })
            .flatten();
        let crumbs = PathBar::new(("tx-path", owner), location(path))
            .bare()
            .active(is_active);
        let heading = div()
            .font_family(t.typography.brand_font.clone())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(t.typography.body + px(6.))
            .when(!is_active, |d| d.text_color(t.colors.muted))
            .child(title);
        let header = div()
            .id(("tx-header", owner))
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .gap(t.spacing.xxs)
            .pt(t.spacing.sm)
            .pb(t.spacing.sm)
            .pl(t.spacing.md)
            .pr(t.spacing.lg)
            .rounded_t(top_radius)
            .children(texture)
            .child(crumbs)
            .child(heading);
        #[cfg(test)]
        let header = header.test_support();
        header
    }

    fn empty_pane(
        &self,
        t: &Theme,
        is_active: bool,
        window: &Window,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        let empty_rows: Arc<[FsEntry]> = Arc::from([]);
        let props = FileListProps {
            folder: "empty-workspace".into(),
            rows: empty_rows.into(),
            view: ViewState {
                cursor: 0,
                scroll: 0,
            },
            marked: Arc::new(Selection::new(0)),
            is_active,
            filter: None,
            sort: navo_ui::file_list::SortKey::default(),
            git: None,
        };
        let list = FileList::new("tx-empty-list", props).listing((true, 0));
        let status = StatusBar::new("tx-status-active", StatusBarProps::default());
        pane_card("tx-pane-active", "Active empty pane", is_active, cx)
            .child(Self::header(
                t,
                ACTIVE_PANE_OWNER,
                is_active,
                (r"D:\work\empty-workspace", "empty-workspace"),
                window,
                cx,
            ))
            .child(list)
            .child(status)
    }

    fn populated_pane(
        &self,
        t: &Theme,
        is_active: bool,
        window: &Window,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        let mut marked = Selection::new(self.rows.len() as u64);
        marked.mark_rows([7u64, 11]);
        let props = FileListProps {
            folder: "commander".into(),
            rows: self.rows.clone().into(),
            view: ViewState {
                cursor: 4,
                scroll: 0,
            },
            marked: Arc::new(marked.clone()),
            is_active,
            filter: None,
            sort: navo_ui::file_list::SortKey::default(),
            git: None,
        };
        let list = FileList::new("tx-rows-list", props).listing((true, self.rows.len() as u64));
        let status = StatusBar::new("tx-status-inactive", status_of(&self.rows, &marked));
        let owner = ACTIVE_PANE_OWNER + 1;
        pane_card("tx-pane-inactive", "Populated pane", is_active, cx)
            .child(Self::header(
                t,
                owner,
                is_active,
                (r"D:\work\commander", "commander"),
                window,
                cx,
            ))
            .child(list)
            .child(status)
    }
}

impl Render for ChromeTexturesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let left = self.empty_pane(&t, self.active_left, window, cx);
        let right = self.populated_pane(&t, !self.active_left, window, cx);
        let title_bar = NavoTitleBar::new(navo_core::brand::NAME)
            .on_mica()
            .textured_chrome(true)
            .header(HeaderSearch::new());
        div()
            .id("chrome-textures-showcase")
            .size_full()
            .flex()
            .flex_col()
            .bg(t.surfaces.mica())
            .child(title_bar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(t.spacing.md)
                    .p(t.spacing.md)
                    .child(div().flex_1().min_w_0().h_full().child(left))
                    .child(div().flex_1().min_w_0().h_full().child(right)),
            )
    }
}
