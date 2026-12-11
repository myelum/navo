//! Renders the application window and the menus supplied by its child screens.

use gpui_kit::ModifiersChangedEvent;

use super::{NavoWindow, input_trace, keys};
use crate::app_menu::ToggleAppMenu;
use crate::prelude::*;
use crate::settings::ToggleSettings;
use crate::title_bar::{GradientLayer, system_backdrop};
use crate::tokens;

impl Render for NavoWindow {
    /// Draws the window frame, child screens and active overlays.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        navo_diag::profiling::frame_mark();
        #[cfg(test)]
        super::tests::mouse_cost::note_render();
        let trace = input_trace::frame(window, cx);
        self.sync_reduce_motion(window, cx);
        self.sync_workspaces(window, cx);
        self.sync_path_edit(window, cx);
        self.sync_git();
        self.sync_terminal_target(cx);
        self.sync_terminal_side_viewport(window, cx);
        let frame = self.perf_frame(window);
        self.watch_start(window, cx);
        let below_title_bar = self.below_title_bar(window, cx);
        let modal_scrim_open = self.is_classic_find_open() || self.is_multi_rename_open();
        let root = root_surface(cx)
            .child(Self::button_watch(cx))
            .children(trace)
            .child(self.cached.title(cx))
            .child(below_title_bar)
            .on_modifiers_changed(
                cx.listener(|view, event: &ModifiersChangedEvent, window, cx| {
                    view.track_modifiers(event.modifiers, window, cx);
                }),
            )
            .when(!modal_scrim_open, |root| global_actions(root, cx))
            .children(Self::noted_modal(self.modal_view(window, cx)))
            .children(self.app_menu_view(cx))
            .children(self.shell_menu_view())
            .children(self.tab_menu_view())
            .children(self.git_menu_view(window, cx))
            .children(self.viewer_menu_view())
            .children(self.host_menu_view(cx))
            .children(self.button_bar_context_menu_view())
            .children(self.button_menu_popup_view(cx))
            .children(self.view_menus())
            .children(self.restart_dialog_view(cx));
        let root = self.drag_layer(Self::perf_on(root, frame, cx), cx);
        let root = Self::dialog_input_on(root, cx);
        let root = self.pane_swap_layer(root, cx);
        let root = self.tab_drag_layer(root, window, cx);
        if modal_scrim_open {
            return root;
        }
        let root = Self::open_window_menu_on(Self::multi_rename_on(root, cx), cx);
        let root = Self::help_on(Self::layout_switcher_on(root, cx), cx);
        let root = self.command_center_on(self.activity_keys(self.crash_keys(root, cx), cx), cx);
        self.preview_keys(self.button_bar_focus_key(root, cx), window, cx)
    }
}

/// Window-wide background shortcuts left unregistered while a modal scrim owns input.
fn global_actions(root: Div, cx: &mut Context<NavoWindow>) -> Div {
    root.on_action(cx.listener(|view, _: &ToggleAppMenu, window, cx| {
        view.toggle_app_menu(window, cx);
    }))
    .on_action(cx.listener(|view, _: &ToggleSettings, window, cx| {
        view.toggle_settings(window, cx);
    }))
    .on_action(cx.listener(|view, _: &keys::ToggleJobs, _, cx| view.jobs_key(cx)))
    .on_action(cx.listener(|view, _: &keys::ToggleTerminal, window, cx| {
        view.toggle_terminal(window, cx);
    }))
    .on_action(cx.listener(|view, _: &keys::SyncTerminal, window, cx| {
        view.sync_terminal(window, cx);
    }))
    .on_action(cx.listener(|view, _: &keys::InsertTerminalPath, _, cx| {
        view.insert_terminal_path(cx);
    }))
    .on_action(
        cx.listener(|view, _: &keys::MoveTerminalPlacement, window, cx| {
            view.cycle_terminal_placement(window, cx);
        }),
    )
    .on_action(cx.listener(|view, _: &keys::FocusFindResults, window, cx| {
        view.focus_find_results(window, cx);
    }))
}

fn root_surface(cx: &App) -> Div {
    let t = tokens::current(cx);
    let gradient = system_backdrop().gradient;
    div()
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .when(!t.is_contrast && gradient == GradientLayer::Root, |root| {
            root.bg(t.surfaces.mica())
        })
        .when(t.is_contrast, |root| root.bg(t.colors.background))
        .text_color(t.colors.text)
        .font_family(t.typography.ui_font.clone())
        .text_size(t.typography.body)
        .line_height(t.typography.line_height)
}
