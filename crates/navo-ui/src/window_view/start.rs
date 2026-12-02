use std::rc::Rc;

use navo_core::AppState;

use super::placement::{self, DisplayScale, DisplayScales};
use super::{KeymapHooks, NavoWindow, OpenHooks, StartOptions, bind_app_keys, settings_save};
use crate::browser::{Browser, RenameHooks};
use crate::prelude::*;

pub struct RunHooks {
    pub on_quit: Rc<dyn Fn()>,
    pub on_autosave: super::BackgroundSaveSession,
    pub trace: Option<super::InputTrace>,
}

pub fn run(mut options: StartOptions, display_scale: DisplayScale, hooks: RunHooks) {
    let RunHooks {
        on_quit,
        on_autosave,
        trace,
    } = hooks;
    let trace_hooks = super::InputTrace::hooks(trace.as_ref());
    crate::application().run(move |cx| {
        trace_hooks(cx);
        cx.on_app_quit(move |_| {
            let on_quit = on_quit.clone();
            async move { on_quit() }
        })
        .detach();
        if let Some(watch) = options.start_watch.as_mut() {
            watch.mark("app running");
        }
        let _ = crate::init(options.mode, cx);
        bind_app_keys(cx);
        options.kinds.bind_keys(cx);
        cx.set_global(DisplayScales(display_scale));
        let window_options = WindowOptions {
            app_id: Some(navo_core::brand::SLUG.into()),
            ..main_window_options(&options.state, cx)
        };
        let opened = crate::open_window(window_options, cx, move |window, cx| {
            cx.new(|cx| {
                let mut view = NavoWindow::new(options, window, cx);
                view.autosave.save = Some(on_autosave);
                view
            })
        });
        if opened.is_err() {
            cx.quit();
        }
    });
    drop(trace);
}

pub(super) fn main_window_options(state: &AppState, cx: &App) -> WindowOptions {
    let placements = state
        .window(state.focused_window())
        .map(navo_core::Window::placement)
        .unwrap_or_default();
    let screens = placement::screens(cx);
    let (display_id, bounds) = match placement::opening(&screens, placements) {
        Some((display, bounds)) => {
            let bounds = crate::title_bar::at_least_minimum(bounds);
            let area = screens.iter().find(|screen| screen.id == display);
            let bounds = area.map_or(bounds, |screen| {
                placement::keep_on(bounds, screen.work_area)
            });
            (Some(display), bounds)
        }
        None => (
            None,
            WindowBounds::Windowed(Bounds::centered(None, size(px(1280.), px(800.)), cx)),
        ),
    };
    WindowOptions {
        display_id,
        ..crate::title_bar::main_window_options(navo_core::brand::NAME, bounds)
    }
}

impl NavoWindow {
    pub(super) fn browser(options: &StartOptions, cx: &mut Context<Self>) -> Browser {
        let state = options.state.clone();
        let mut browser = Browser::new(state, options.provider.clone(), Self::waker(cx));
        browser.set_operations(options.operations.clone());
        browser.set_launcher(options.launcher.clone());
        browser.set_listing_cache(options.listing_cache.clone(), options.cache_keys.clone());
        browser.set_folder_totals(options.search.folder_totals.clone());
        browser.set_retained_hooks(options.retained.clone());
        if let Some(hooks) = &options.open.compare {
            browser.set_compare_hooks(hooks.clone());
        }
        browser
    }
}

pub(super) type AfterOpen = (
    KeymapHooks,
    OpenHooks,
    Option<navo_core::Location>,
    Option<RenameHooks>,
);

impl NavoWindow {
    pub(super) fn after_open(
        mut self,
        (keymap, open, start_view, rename): AfterOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        settings_save::steer(&self.values, &mut self.browser);
        self.preview.set_size_mode(self.values.size_mode());
        self.browser.start();
        self.browser.set_rename_hooks(rename);
        self.listen_files(keymap, window, cx);
        self.tell_pending_undo(window, cx);
        self.listen_open(open, window, cx);
        self.apply_theme(window, cx);
        Self::close_saves_and_quits(window, cx);
        self.watch_drives(cx);
        Self::poll_index_activity(cx);
        self.check_index_upgrade(cx);
        self.show_guide_hint(cx);
        self.watch_ready_notice(cx);
        cx.defer_in(window, move |view, window, cx| {
            view.focus_core_pane(window, cx);
            view.watch_listings(cx);
            if let Some(location) = start_view {
                view.view_location(location, window, cx);
            }
        });
        self
    }
}
