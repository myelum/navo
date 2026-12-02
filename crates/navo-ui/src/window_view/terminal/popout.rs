//! Popped-out normal GPUI window for the built-in terminal: owns a [`NavoTitleBar`], DPI-aware
//! placement, per-window opacity, and close-to-dock lifecycle without killing live sessions.

use gpui_kit::base::TestSupportExt;
use gpui_kit::{
    DisplayId, KeyDownEvent, Subscription, WindowBackgroundAppearance, WindowHandle, WindowKind,
    point,
};

use super::super::placement;
use super::super::settings_window::update_navo;
use super::super::{NavoWindow, keys};
use crate::prelude::*;
use crate::settings::ToggleSettings;
use crate::terminal::{TerminalDrawer, TerminalPlacement, is_window_close_shortcut};
use crate::title_bar::NavoTitleBar;
use crate::tokens;

const POPOUT_DEFAULT_W: f32 = 820.0;
const POPOUT_DEFAULT_H: f32 = 520.0;
const POPOUT_MIN_W: f32 = 420.0;
const POPOUT_MIN_H: f32 = 280.0;

/// Live handle and root view entity for the popped-out terminal window.
pub(super) struct PopoutHandle {
    pub(super) handle: AnyWindowHandle,
    pub(super) view: Entity<TerminalPopout>,
}

/// Root view of the popped-out terminal window; re-hosts the main window's live [`TerminalDrawer`]
/// entity so PTYs, scrollback, selection and command blocks survive every placement switch.
pub(super) struct TerminalPopout {
    main: WindowHandle<NavoWindow>,
    drawer: Entity<TerminalDrawer>,
    opacity: u16,
    last_appearance: Option<WindowBackgroundAppearance>,
    _watches: Vec<Subscription>,
}

impl TerminalPopout {
    fn new(
        main: WindowHandle<NavoWindow>,
        drawer: Entity<TerminalDrawer>,
        opacity: u16,
        initial_appearance: WindowBackgroundAppearance,
        cx: &mut Context<Self>,
    ) -> Self {
        let watches = vec![
            cx.observe(&drawer, |_, _, cx| cx.notify()),
            cx.observe_global::<tokens::Theme>(|_, cx| cx.notify()),
        ];
        Self {
            main,
            drawer,
            opacity: opacity.clamp(30, 100),
            last_appearance: Some(initial_appearance),
            _watches: watches,
        }
    }

    pub(super) fn set_opacity(&mut self, opacity: u16, cx: &mut Context<Self>) {
        let clamped = opacity.clamp(30, 100);
        if self.opacity != clamped {
            self.opacity = clamped;
            cx.notify();
        }
    }

    fn focus_drawer(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.drawer.read(cx).focus_handle();
        window.focus(&handle, cx);
    }
}

fn defer_navo(
    main: WindowHandle<NavoWindow>,
    cx: &mut App,
    f: impl FnOnce(&mut NavoWindow, &mut Window, &mut Context<NavoWindow>) + 'static,
) {
    cx.defer(move |cx| {
        let _ = update_navo(&main, cx, f);
    });
}

fn wire_popout_close(popout_window: &mut Window, main: WindowHandle<NavoWindow>, cx: &mut App) {
    let popout_handle = popout_window.window_handle();
    popout_window.on_window_should_close(cx, move |_, cx| {
        defer_navo(main, cx, move |navo, navo_window, cx| {
            navo.dock_terminal_from_popout(popout_handle, navo_window, cx);
        });
        true
    });
}

fn close_popout_window(main: WindowHandle<NavoWindow>, window: &mut Window, cx: &mut App) {
    let closing = window.window_handle();
    defer_navo(main, cx, move |navo, navo_window, cx| {
        navo.dock_terminal_from_popout(closing, navo_window, cx);
    });
    window.remove_window();
}

impl Render for TerminalPopout {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let appearance = popout_appearance(self.opacity, t.is_contrast);
        if self.last_appearance != Some(appearance) {
            self.last_appearance = Some(appearance);
            window.set_background_appearance(appearance);
        }

        let main_cycle = self.main;
        let main_sync = self.main;
        let main_insert = self.main;
        let main_settings = self.main;
        let main_key_close = self.main;
        let main_close = self.main;
        let title = navo_l10n::tr("terminal-window-title");

        div()
            .id("terminal-popout-window")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .text_color(t.colors.text)
            .font_family(t.typography.ui_font.clone())
            .text_size(t.typography.body)
            .on_key_down(cx.listener(move |_, event: &KeyDownEvent, window, cx| {
                if is_window_close_shortcut(&event.keystroke) {
                    cx.stop_propagation();
                    close_popout_window(main_key_close, window, cx);
                }
            }))
            .on_action(
                cx.listener(move |_, _: &keys::MoveTerminalPlacement, _, cx| {
                    defer_navo(main_cycle, cx, |navo, window, cx| {
                        navo.cycle_terminal_placement(window, cx);
                    });
                }),
            )
            .on_action(cx.listener(move |_, _: &keys::SyncTerminal, _, cx| {
                defer_navo(main_sync, cx, |navo, window, cx| {
                    navo.sync_terminal(window, cx);
                });
            }))
            .on_action(cx.listener(move |_, _: &keys::InsertTerminalPath, _, cx| {
                defer_navo(main_insert, cx, |navo, _, cx| {
                    navo.insert_terminal_path(cx);
                });
            }))
            .on_action(cx.listener(move |_, _: &ToggleSettings, _, cx| {
                defer_navo(main_settings, cx, |navo, window, cx| {
                    navo.toggle_settings(window, cx);
                });
            }))
            .child(
                NavoTitleBar::new(title)
                    .menu_arrow(false)
                    .on_close(move |window, cx| close_popout_window(main_close, window, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(self.drawer.clone()),
            )
    }
}

fn popout_appearance(opacity: u16, is_contrast: bool) -> WindowBackgroundAppearance {
    if !is_contrast && opacity < 100 {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Opaque
    }
}

fn popout_bounds(window: &Window, cx: &App) -> (Option<DisplayId>, WindowBounds) {
    let screens = placement::screens(cx);
    let display = window.display(cx).map(|d| d.id());
    let navo = window.bounds();
    let width = px(POPOUT_DEFAULT_W).min(navo.size.width.max(px(POPOUT_MIN_W)));
    let height = px(POPOUT_DEFAULT_H).min(navo.size.height.max(px(POPOUT_MIN_H)));
    let origin = point(
        navo.origin.x + (navo.size.width - width) * 0.5,
        navo.origin.y + (navo.size.height - height) * 0.5,
    );
    let bounds = WindowBounds::Windowed(Bounds {
        origin,
        size: size(width, height),
    });
    let fitted = screens
        .iter()
        .find(|screen| Some(screen.id) == display)
        .map_or(bounds, |screen| placement::fit_on(bounds, screen.work_area));
    (display, fitted)
}

impl NavoWindow {
    /// Opens the normal pop-out GPUI window hosting the live [`TerminalDrawer`] entity.
    pub(super) fn open_terminal_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.activate_terminal_popout(cx) {
            return;
        }
        let Some(drawer) = self.terminal_host.drawer.clone() else {
            return;
        };
        let main = WindowHandle::<Self>::new(window.window_handle().window_id());
        let opacity = self.values.terminal_opacity();
        let is_contrast = tokens::current(cx).is_contrast;
        let initial_appearance = popout_appearance(opacity, is_contrast);
        let (display_id, bounds) = popout_bounds(window, cx);
        let options = WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(POPOUT_MIN_W), px(POPOUT_MIN_H))),
            kind: WindowKind::Normal,
            window_background: initial_appearance,
            display_id,
            app_id: Some(navo_core::brand::SLUG.into()),
            ..crate::title_bar::window_options(navo_l10n::tr("terminal-window-title"))
        };
        let opened = crate::open_window(options, cx, |popout_window, cx| {
            wire_popout_close(popout_window, main, cx);
            let view = cx.new(|cx| {
                TerminalPopout::new(main, drawer.clone(), opacity, initial_appearance, cx)
            });
            popout_window.activate_window();
            view.update(cx, |view, cx| view.focus_drawer(popout_window, cx));
            view
        });
        match opened {
            Ok((handle, view)) => {
                self.terminal_host.popout = Some(PopoutHandle { handle, view });
            }
            Err(error) => {
                tracing::warn!(%error, "the pop-out terminal window did not open");
                self.terminal_host.placement = TerminalPlacement::Drawer;
                drawer.update(cx, |d, cx| d.set_placement(TerminalPlacement::Drawer, cx));
            }
        }
    }

    /// Activates an already-open pop-out terminal window; clears stale state when it is gone.
    pub(super) fn activate_terminal_popout(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(popout) = &self.terminal_host.popout else {
            return false;
        };
        let handle = popout.handle;
        let view = popout.view.clone();
        let active = cx
            .update_window(handle, |_, window, cx| {
                window.activate_window();
                view.update(cx, |view, cx| view.focus_drawer(window, cx));
            })
            .is_ok();
        if !active {
            self.terminal_host.popout = None;
        }
        active
    }

    /// Syncs the popped-out terminal drawer to `folder`, activating and focusing the pop-out
    /// window instead of the main window. Returns `false` if the pop-out window is gone.
    pub(super) fn sync_terminal_in_popout(
        &mut self,
        drawer: &Entity<TerminalDrawer>,
        folder: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(popout) = &self.terminal_host.popout else {
            return false;
        };
        let handle = popout.handle;
        let synced = cx
            .update_window(handle, |_, popout_window, cx| {
                popout_window.activate_window();
                drawer.update(cx, |drawer, cx| {
                    drawer.sync_active_to(folder, popout_window, cx);
                });
            })
            .is_ok();
        if !synced {
            self.terminal_host.popout = None;
        }
        synced
    }

    /// Closes the pop-out window without triggering a dock-back callback or killing sessions.
    pub(super) fn close_terminal_popout_only(&mut self, cx: &mut App) {
        if let Some(popout) = self.terminal_host.popout.take() {
            let _ = cx.update_window(popout.handle, |_, window, _| window.remove_window());
        }
    }

    /// User closed the pop-out window: docks the live sessions back into the bottom drawer
    /// without killing or restarting them (D161.3, NV13j).
    pub(super) fn dock_terminal_from_popout(
        &mut self,
        closing: AnyWindowHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let matches_live = self
            .terminal_host
            .popout
            .as_ref()
            .is_some_and(|p| p.handle == closing);
        if !matches_live {
            return;
        }
        self.terminal_host.popout = None;
        if self.terminal_host.drawer.is_none() || !self.values.terminal_module_on() {
            self.terminal_host.is_open = false;
            self.terminal_host.placement = TerminalPlacement::Drawer;
            cx.notify();
            return;
        }
        self.terminal_host.placement = TerminalPlacement::Drawer;
        self.terminal_host.is_open = true;
        if let Some(drawer) = &self.terminal_host.drawer {
            drawer.update(cx, |drawer, cx| {
                drawer.set_placement(TerminalPlacement::Drawer, cx);
            });
        }
        window.activate_window();
        self.focus_terminal_drawer(window, cx);
        self.cached.refresh_title(cx);
        cx.notify();
    }
}
