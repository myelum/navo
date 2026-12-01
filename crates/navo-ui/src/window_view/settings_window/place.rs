//! Settings window placement resolution, bounds recording, and off-screen re-homing.

use gpui_kit::DisplayId;
use navo_core::placement::Placement;

use super::super::NavoWindow;
use super::super::placement::{self, Screen, Shown};
use crate::prelude::*;

/// Snapshots a live Settings window's bounds and current display.
pub(super) fn settings_shown(window: &Window, cx: &App) -> Shown {
    Shown {
        bounds: window.window_bounds(),
        display: window.display(cx).map(|display| display.id()),
    }
}

/// Resolves the opening display and bounds for Settings: saved placement if one applies,
/// else `first_place` centred on Navo on the display holding Navo's centre, then `fit_on`.
pub(super) fn settings_window_placement(
    screens: &[Screen],
    saved: &[Placement],
    navo: Bounds<Pixels>,
    navo_display: Option<DisplayId>,
) -> Option<(DisplayId, WindowBounds)> {
    if let Some((display, bounds)) = placement::opening_saved(screens, saved) {
        let fitted = screens
            .iter()
            .find(|screen| screen.id == display)
            .map_or(bounds, |screen| placement::fit_on(bounds, screen.work_area));
        return Some((display, fitted));
    }
    let screen = screen_for_centre(screens, navo, navo_display)?;
    let placed = placement::first_place(navo, screen);
    Some((screen.id, placement::fit_on(placed, screen.work_area)))
}

/// Picks the screen containing `navo`'s centre, falling back to `navo_display`, primary, or first.
fn screen_for_centre(
    screens: &[Screen],
    navo: Bounds<Pixels>,
    navo_display: Option<DisplayId>,
) -> Option<&Screen> {
    let centre = navo.center();
    screens
        .iter()
        .find(|screen| screen.bounds.contains(&centre))
        .or_else(|| {
            screens
                .iter()
                .find(|screen| Some(screen.id) == navo_display)
        })
        .or_else(|| screens.iter().find(|screen| screen.primary))
        .or_else(|| screens.first())
}

/// Returns whether `rect` overlaps at least one current screen's work area with positive area.
pub(super) fn touches_any_work_area(rect: Bounds<Pixels>, screens: &[Screen]) -> bool {
    screens.iter().any(|screen| {
        let area = screen.work_area;
        rect.left() < area.right()
            && rect.right() > area.left()
            && rect.top() < area.bottom()
            && rect.bottom() > area.top()
    })
}

impl NavoWindow {
    /// Resolves the display and bounds for opening the floating Settings window.
    pub(super) fn settings_open_placement(
        &self,
        navo: Bounds<Pixels>,
        navo_display: Option<DisplayId>,
        cx: &App,
    ) -> Option<(DisplayId, WindowBounds)> {
        let screens = placement::screens(cx);
        let saved = self.browser.state().settings_placement();
        settings_window_placement(&screens, saved, navo, navo_display)
    }

    /// Snapshots and remembers the live Settings window placement when open.
    pub(in crate::window_view) fn remember_settings_placement(&mut self, cx: &mut Context<Self>) {
        if let Some(shown) = self
            .settings
            .host
            .with_window(cx, |window, cx| settings_shown(window, cx))
        {
            self.record_settings_shown(shown, cx);
        }
    }

    /// Records one Settings placement snapshot; returns true when the stored record changed.
    pub(super) fn record_settings_shown(&mut self, shown: Shown, cx: &App) -> bool {
        let screens = placement::screens(cx);
        let Some((setup, place)) = placement::placement(&screens, shown) else {
            return false;
        };
        if self.browser.state().settings_placement().first() == Some(&place) {
            return false;
        }
        self.browser.remember_settings_placement(&setup, place);
        true
    }

    /// Handles a routed `observe_window_bounds` update from `SettingsWindow`.
    pub(super) fn on_settings_bounds_changed(&mut self, shown: Shown, cx: &mut Context<Self>) {
        if !self.settings.host.is_open() {
            return;
        }
        if self.record_settings_shown(shown, cx) {
            cx.notify();
        }
    }

    /// Closes a hidden Settings window when its bounds touch no current work area so the caller
    /// reopens it on-screen via the placement rule.
    pub(in crate::window_view) fn rehome_hidden_settings_if_offscreen(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.settings.host.is_any_hidden() {
            return false;
        }
        self.close_offscreen_settings(cx)
    }

    /// Closes a tray-hidden (`follow_hidden`) Settings window if off-screen so tray restore reopens it.
    pub(in crate::window_view) fn rehome_follow_hidden_settings_if_offscreen(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.settings.host.is_follow_hidden() {
            return false;
        }
        self.close_offscreen_settings(cx)
    }

    fn close_offscreen_settings(&mut self, cx: &mut Context<Self>) -> bool {
        let screens = placement::screens(cx);
        if screens.is_empty() {
            return false;
        }
        let Some(bounds) = self
            .settings
            .host
            .with_window(cx, |window, _| window.window_bounds().get_bounds())
        else {
            return false;
        };
        if touches_any_work_area(bounds, &screens) {
            return false;
        }
        self.settings.host.close(cx);
        self.reset_settings_on_close(true, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{DisplayId, point};

    use super::{settings_window_placement, touches_any_work_area};
    use crate::prelude::*;
    use crate::window_view::placement::Screen;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(width), px(height)),
        }
    }

    fn screen(id: u64, x: f32, y: f32, width: f32, height: f32, primary: bool) -> Screen {
        Screen {
            id: DisplayId::new(id),
            bounds: rect(x, y, width, height),
            work_area: rect(x, y, width, height),
            scale: 1.0,
            primary,
        }
    }

    #[test]
    fn first_open_uses_the_display_holding_navos_centre() {
        let screens = vec![
            screen(1, 0., 0., 1920., 1080., true),
            screen(2, 1920., 0., 1280., 720., false),
        ];
        // Straddles the boundary with its centre at x = 2200 (on display 2).
        let navo = rect(1800., 100., 800., 500.);
        let (display, bounds) =
            settings_window_placement(&screens, &[], navo, Some(DisplayId::new(1)))
                .expect("placement");
        assert_eq!(display, DisplayId::new(2));
        let placed = bounds.get_bounds();
        assert!(placed.left() >= px(1920.) && placed.right() <= px(3200.));
        assert_eq!(placed.size, size(px(1040.), px(624.)));
    }

    #[test]
    fn touches_any_work_area_requires_positive_overlap() {
        let screens = vec![screen(1, 0., 0., 1920., 1080., true)];
        assert!(touches_any_work_area(
            rect(1800., 900., 400., 300.),
            &screens
        ));
        assert!(!touches_any_work_area(
            rect(1920., 0., 400., 300.),
            &screens
        ));
        assert!(!touches_any_work_area(
            rect(3000., 2000., 400., 300.),
            &screens
        ));
    }
}
