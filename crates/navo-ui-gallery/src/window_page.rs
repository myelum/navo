mod activity;
mod builders;
mod card;
mod sides;

use std::rc::Rc;
use std::sync::Arc;

use navo_core::{Location, ProviderId};
use navo_fs::FsEntry;
use navo_ui::app_menu::{AppMenu, Identity, Install, QuickSettings};
use navo_ui::commands::Keymap;
use navo_ui::context_menu::{ContextMenu, ContextMenuInput};
use navo_ui::crash_notice::{CrashKeys, CrashNotice, RecoveryContent};
use navo_ui::file_list::SortKey;
use navo_ui::fkey_bar::{FKeyBar, KeyLayer};
use navo_ui::job_card::JobCard;
use navo_ui::modifier_hints::{Combo, Cover, Fit, HintsDrawer, Layer, drawer_height, layer_where};
use navo_ui::pane_chrome::DriveInfo;
use navo_ui::prelude::*;
use navo_ui::primitives::{Button, ButtonVariant, Splitter, SplitterState};
use navo_ui::settings::{Field, Values, WindowParts};
use navo_ui::shortcuts::ShortcutsPage;
use navo_ui::side_sheet::{SheetFrame, SheetState, Side as PaneSide};
use navo_ui::tokens::{self, Density, Mode, Theme, ThemeChoice};
use navo_ui::window_view::{
    DELETE_WARNING, delete_warning_in, key_labels, layer_keys, window_view_menu,
};
use navo_ui::{HeaderSearch, NavoTitleBar};

use crate::drives_page::six_drives;
use crate::job_sample;
use crate::pane_sample;
use crate::settings_sample::{self, Extras, Shown};
use crate::sheet_sample;
use crate::shortcuts_sample;
use sides::{SIDES, Side};

#[derive(Default)]
struct ViewMenuShown {
    wanted: bool,
    frames: u8,
    menu: Option<Entity<ContextMenu>>,
}

const FRAMES_BEFORE_MENU: u8 = 2;

pub struct SheetShows {
    pub active: PaneSide,
    pub window_width: Option<f32>,
    pub is_ringed: bool,
    pub settings: Option<Field>,
    pub extras: Extras,
    pub shortcuts: Option<Entity<ShortcutsPage>>,
}

#[derive(Clone, Copy)]
pub struct HintsShown {
    pub combo: Combo,
    pub cursor: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum JobsLook {
    Card,
    Strip,
    Drawer,
}

#[derive(Clone, Copy)]
pub struct JobsShown {
    pub count: usize,
    pub look: JobsLook,
}

struct Sheet {
    shows: SheetShows,
    state: Entity<SheetState>,
}

pub struct WindowPage {
    held: Option<KeyLayer>,
    hints: Option<HintsShown>,
    jobs: Option<JobsShown>,
    is_menu_open: bool,
    has_crash: bool,
    recovery: Option<RecoveryContent>,
    sheet: Option<Sheet>,
    rows: Arc<[FsEntry]>,
    drives: Rc<[DriveInfo]>,
    split: Entity<SplitterState>,
    parts: WindowParts,
    sort: SortKey,
    is_single_tab: bool,
    view_menu: ViewMenuShown,
    preview_parts: Option<(bool, bool)>,
}

fn location(text: &str) -> Location {
    Location::new(text).unwrap_or_else(|_| Location::provider_root(ProviderId::local()))
}

impl WindowPage {
    pub fn new(held: Option<KeyLayer>, cx: &mut Context<Self>) -> Self {
        Self {
            held,
            hints: None,
            jobs: None,
            is_menu_open: false,
            has_crash: false,
            recovery: None,
            sheet: None,
            rows: pane_sample::rows(),
            drives: six_drives().iter().take(4).cloned().collect(),
            split: cx.new(|_| SplitterState::new(0.5)),
            parts: WindowParts::all(true),
            sort: SortKey::default(),
            is_single_tab: false,
            view_menu: ViewMenuShown::default(),
            preview_parts: None,
        }
    }

    pub fn with_preview_parts(mut self, parts: (bool, bool)) -> Self {
        self.preview_parts = Some(parts);
        self
    }

    pub fn sorted_by(mut self, sort: SortKey) -> Self {
        self.sort = sort;
        self
    }

    pub fn with_parts(parts: WindowParts, shows_menu: bool, cx: &mut Context<Self>) -> Self {
        Self {
            parts,
            is_single_tab: true,
            view_menu: ViewMenuShown {
                wanted: shows_menu,
                ..ViewMenuShown::default()
            },
            ..Self::new(None, cx)
        }
    }

    fn fkey_bar(&self) -> Option<FKeyBar> {
        if !self.parts.fkey_bar {
            return None;
        }
        let bar = FKeyBar::new("fkeys", layer_keys(self.held)).layers(self.held, key_labels());
        Some(match delete_warning_in(Keymap::builtin()) {
            Some((layer, index)) => bar.warn(layer, index, DELETE_WARNING),
            None => bar,
        })
    }

    fn open_view_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let viewport = window.viewport_size();
        let t = tokens::current(cx).clone();
        let input = ContextMenuInput {
            menu: window_view_menu(&Values::default()),
            context: "View".into(),
            anchor: Point::new(viewport.width - t.spacing.xl, t.spacing.header_height),
            bounds: Bounds::new(Point::default(), viewport),
            restore: None,
        };
        self.view_menu.menu = Some(cx.new(|cx| {
            let mut menu = ContextMenu::new(input, window, cx);
            menu.hide_classic(cx);
            menu
        }));
        cx.notify();
    }

    fn view_menu_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ContextMenu>> {
        let shown = &mut self.view_menu;
        if shown.wanted && shown.menu.is_none() {
            if shown.frames < FRAMES_BEFORE_MENU {
                shown.frames += 1;
                window.request_animation_frame();
            } else {
                cx.defer_in(window, Self::open_view_menu);
            }
        }
        shown.menu.clone()
    }

    fn title_bar(&self, is_menu_open: bool) -> NavoTitleBar {
        let bar = NavoTitleBar::new(navo_core::brand::NAME)
            .on_mica()
            .app_button(is_menu_open, |_, _, _| {})
            .trailing(
                Button::new("window-view", "View")
                    .variant(ButtonVariant::Ghost)
                    .tooltip("View menu (Alt+V)"),
            );
        if self.parts.title_search {
            bar.header(HeaderSearch::new())
        } else {
            bar
        }
    }

    fn job_card(&self, t: &Theme) -> Option<impl IntoElement + use<>> {
        let shown = self.jobs.filter(|shown| shown.look == JobsLook::Card)?;
        let card = JobCard::new(job_sample::jobs(shown.count))
            .on_shrink(|_, _| {})
            .on_pause(|_, _, _| {})
            .on_resume(|_, _, _| {})
            .on_cancel(|_, _, _| {});
        Some(
            div()
                .absolute()
                .right(t.spacing.xxl)
                .bottom(t.spacing.md)
                .child(card),
        )
    }

    fn hint_layer(&self, combo: Combo) -> Layer {
        let has_crash = self.has_crash;
        layer_where(Keymap::builtin(), combo, &|spec| {
            spec.action.is_some() && (has_crash || spec.name != "crash_notice.focus")
        })
    }

    fn hints_layer(&self, t: &Theme, window: &Window) -> Option<impl IntoElement + use<>> {
        let shown = self.hints?;
        let fit = Fit::in_window(t, window.viewport_size().width, self.parts.fkey_bar);
        let drawer =
            HintsDrawer::new(self.hint_layer(shown.combo), fit).settings_key(Some("ctrl-,"));
        Some(
            div()
                .absolute()
                .left(t.spacing.md)
                .right(t.spacing.md)
                .bottom_0()
                .child(drawer),
        )
    }

    fn cover(&self, index: usize, window: &Window, cx: &App) -> Option<Cover> {
        let shown = self.hints.filter(|_| index == self.active_index())?;
        let t = tokens::current(cx);
        let layer = self.hint_layer(shown.combo);
        let bar = if self.parts.fkey_bar {
            t.spacing.fkey_height
        } else {
            px(0.)
        };
        let bottom = window.viewport_size().height - bar;
        Some(Cover {
            top: bottom
                - drawer_height(
                    t,
                    &layer,
                    Fit::in_window(t, window.viewport_size().width, self.parts.fkey_bar),
                ),
            gap: t.spacing.md,
        })
    }

    fn crash_notice(&self, t: &Theme) -> Option<impl IntoElement + use<>> {
        let mut notice =
            CrashNotice::new(CrashKeys::of(Keymap::builtin())).recovery(self.recovery.clone());
        if self.recovery.is_some() {
            notice = notice.on_folder(|_, _| {});
        }
        self.has_crash.then(|| {
            div()
                .flex_none()
                .mx(t.spacing.xs * 2.)
                .my(t.spacing.xs)
                .child(notice)
        })
    }

    pub fn with_sheet(shows: SheetShows, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| {
            let mut state = SheetState::new();
            state.open(cx);
            state
        });
        Self {
            sheet: Some(Sheet { shows, state }),
            ..Self::new(None, cx)
        }
    }

    fn active_index(&self) -> usize {
        match self.sheet.as_ref().map(|sheet| sheet.shows.active) {
            Some(PaneSide::Right) => 1,
            _ => 0,
        }
    }

    fn settings_window(&self, t: &Theme) -> Option<AnyElement> {
        let sheet = self.sheet.as_ref()?;
        match (&sheet.shows.shortcuts, sheet.shows.settings) {
            (Some(page), _) => Some(shortcuts_sample::window(t, sheet.shows.window_width, page)),
            (None, Some(field)) => {
                let shown = Shown {
                    field,
                    extras: &sheet.shows.extras,
                };
                Some(settings_sample::window(t, sheet.shows.window_width, &shown))
            }
            (None, None) => None,
        }
    }

    fn sheet_layer(&self, t: &Theme, window: &Window) -> Option<impl IntoElement + use<>> {
        let sheet = self.sheet.as_ref()?;
        let width = sheet
            .shows
            .window_width
            .map_or(window.viewport_size().width, px);
        let body = width - t.spacing.md * 2.;
        let passive_card = (body - t.spacing.md) / 2.;
        let frame = SheetFrame::new(body, passive_card, sheet.shows.active);
        let shown = match self.preview_parts {
            Some(parts) => sheet_sample::sheet_with_parts(t, &sheet.state, frame, parts),
            None => sheet_sample::sheet(t, &sheet.state, frame),
        };
        let layer = div()
            .absolute()
            .top(t.spacing.xs)
            .bottom(t.spacing.xs)
            .left(t.spacing.md)
            .right(t.spacing.md);
        Some(layer.child(shown.accent_ring(sheet.shows.is_ringed)))
    }

    fn menu(&self, t: &Theme) -> Option<AnyElement> {
        let theme = match t.mode {
            Mode::Light => ThemeChoice::Light,
            Mode::Dark => ThemeChoice::Dark,
        };
        let settings = QuickSettings {
            theme,
            density: Density::Normal,
            show_hidden: true,
        };
        let identity = Identity {
            version: "0.0.1".into(),
            install: Install::Portable,
            folder: r"D:\Apps\Navo".into(),
        };
        self.is_menu_open
            .then(|| AppMenu::new("app-menu", identity, settings).into_overlay(t))
    }
}

impl Render for WindowPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        if let Some(settings) = self.settings_window(&t) {
            return settings;
        }
        let (left, right) = (self.card(0, window, cx), self.card(1, window, cx));
        let panes = Splitter::new("panes", &self.split, left, right).line_on_hover();
        let is_open = self.is_menu_open;
        let menu = self.menu(&t);
        let sheet = self.sheet_layer(&t, window);
        let view_menu = self.view_menu_layer(window, cx);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.surfaces.mica())
            .child(self.title_bar(is_open))
            .children(self.crash_notice(&t))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .px(t.spacing.xs)
                    .when(!self.parts.fkey_bar && self.jobs.is_none(), |area| {
                        area.pb(t.spacing.md)
                    })
                    .child(panes)
                    .children(self.job_card(&t))
                    .children(sheet)
                    .children(self.hints_layer(&t, window))
                    .children(self.activity_drawer(&t)),
            )
            .children(self.activity_row())
            .children(self.fkey_bar())
            .children(menu)
            .children(view_menu)
            .into_any_element()
    }
}
