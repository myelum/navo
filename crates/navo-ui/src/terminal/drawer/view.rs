//! Rendering helpers and GPUI `Render` implementation for [`TerminalDrawer`].

use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::{
    ClipboardItem, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, WeakEntity, canvas,
    point,
};
use navo_term::grid::SelectionMode;

use super::super::context_menu::{ContextMenuActions, ContextMenuModel, render_context_menu};
use super::super::grid::{GridStyle, TerminalGrid};
use super::super::header::{
    HEADER_WRAP_WIDTH, HeaderActions, HeaderModel, HeaderTab, render_header,
};
use super::super::marks::{
    BlockStep, GutterModel, OverlayModel, RulerModel, RulerTick, ViewportProjection, VisibleBlock,
    collect_ruler_ticks, project_visible_blocks, visible_to_row_blocks,
};
use super::super::selection::{GridLayout, click_selection_mode, pixel_to_cell};
use super::super::session::{MissingShellInfo, SessionState, default_shell_index};
use super::super::states::{render_exit_bar, render_missing_shell};
use super::super::sync_bar::{SYNC_COMPACT_WIDTH, SyncStatus, compute_sync_status};
use super::super::{grid_dimensions, measure_cell};
use super::{
    CONTEXT, Clear, CloseSession, Copy, CopyCommand, CopyCommandOutput, NewSession, NextCommand,
    NextSession, OpenShellPicker, Paste, PreviousCommand, PreviousSession, SelectAll, SessionEntry,
    TerminalDrawer,
};
use crate::prelude::*;
use crate::primitives::IconName;
use crate::primitives::popup_menu;
use crate::tokens;

fn defer_notify(weak: WeakEntity<TerminalDrawer>, cx: &mut App) {
    cx.defer(move |cx| {
        let _ = weak.update(cx, |_, cx| cx.notify());
    });
}

struct GridSurfaceParams {
    snapshot: std::sync::Arc<navo_term::grid::Snapshot>,
    cache: Entity<super::super::RowCache>,
    style: GridStyle,
    font_family: SharedString,
    row_blocks: Vec<super::super::grid::RowBlock>,
    overlays: Vec<AnyElement>,
}

struct GridFrameData {
    snapshot: std::sync::Arc<navo_term::grid::Snapshot>,
    style: GridStyle,
    font_family: SharedString,
    cell_height: Pixels,
    prompt_marks_active: bool,
    is_compact: bool,
    visible_blocks: Vec<VisibleBlock>,
    ticks: Vec<RulerTick>,
    total_lines: usize,
    screen_lines: usize,
    top_abs: usize,
}

impl TerminalDrawer {
    fn header(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let width = self
            .measured_width
            .get()
            .unwrap_or_else(|| window.viewport_size().width);
        let tabs: Vec<HeaderTab> = self
            .sessions
            .iter()
            .map(|entry| {
                let session = entry.entity.read(cx);
                let is_exited = matches!(session.state(), SessionState::Exited(_));
                HeaderTab {
                    label: session.tab_label(),
                    status: session.tab_status(),
                    italic: is_exited,
                    icon: IconName::SquareTerminal,
                }
            })
            .collect();
        let active_summary = self
            .sessions
            .get(self.active)
            .map(|entry| entry.entity.read(cx).tab_label())
            .unwrap_or_default();
        let sync = self
            .sessions
            .get(self.active)
            .map_or(SyncStatus::Hidden, |entry| {
                compute_sync_status(entry.entity.read(cx), self.sync_target.as_deref())
            });
        let model = HeaderModel {
            tabs,
            active: self.active,
            is_focused: self.focus.is_focused(window),
            is_two_row: width < HEADER_WRAP_WIDTH,
            is_compact: width < SYNC_COMPACT_WIDTH,
            active_summary,
            sync,
            shells: self.detected_shells.clone(),
            default_shell: default_shell_index(&self.configured_shell, &self.detected_shells),
            shell_picker: self.shell_picker.clone(),
            tabs_menu: self.tabs_menu.clone(),
        };
        let weak_select = cx.weak_entity();
        let weak_close = cx.weak_entity();
        let weak_new = cx.weak_entity();
        let weak_pick = cx.weak_entity();
        let weak_sync = cx.weak_entity();
        let actions = HeaderActions {
            on_select: Rc::new(move |index, window, cx| {
                let idx = *index;
                let _ = weak_select.update(cx, |this, cx| this.select_session(idx, window, cx));
            }),
            on_close: Rc::new(move |index, window, cx| {
                let idx = *index;
                let _ = weak_close.update(cx, |this, cx| this.close_session_at(idx, window, cx));
            }),
            on_new: Rc::new(move |window, cx| {
                let _ = weak_new.update(cx, |this, cx| this.new_session(window, cx));
            }),
            on_pick_shell: Rc::new(move |shell, window, cx| {
                let _ = weak_pick.update(cx, |this, cx| {
                    this.new_session_with_shell(shell, window, cx)
                });
            }),
            on_sync: Rc::new(move |window, cx| {
                let _ = weak_sync.update(cx, |this, cx| this.sync_active(window, cx));
            }),
            on_hide: Rc::clone(&self.on_hide),
        };
        render_header(model, actions, cx)
    }

    fn body(&self, window: &Window, mono_font: SharedString, cx: &mut Context<Self>) -> AnyElement {
        let Some(entry) = self.sessions.get(self.active) else {
            return div().flex_1().min_h_0().into_any_element();
        };
        match entry.entity.read(cx).state() {
            SessionState::MissingShell(info) => self.missing_shell_body(&info, cx),
            SessionState::Exited(code) => self.exited_body(entry, window, code, mono_font, cx),
            SessionState::Running => self
                .grid_body(entry, window, mono_font, tokens::current(cx).radii.card, cx)
                .into_any_element(),
        }
    }

    fn missing_shell_body(&self, info: &MissingShellInfo, cx: &mut Context<Self>) -> AnyElement {
        let weak_start = cx.weak_entity();
        let weak_picker = cx.weak_entity();
        let on_fallback = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = weak_start.update(cx, |this, cx| this.start_fallback_active(window, cx));
        });
        let on_picker = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = weak_picker.update(cx, |this, cx| this.open_shell_picker(window, cx));
        });
        render_missing_shell(
            info,
            !self.detected_shells.is_empty(),
            on_fallback,
            on_picker,
            cx,
        )
    }

    fn exited_body(
        &self,
        entry: &SessionEntry,
        window: &Window,
        code: Option<u32>,
        mono_font: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let weak_restart = cx.weak_entity();
        let weak_close = cx.weak_entity();
        let active_idx = self.active;
        let on_restart = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = weak_restart.update(cx, |this, cx| this.restart_active(window, cx));
        });
        let on_close = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = weak_close.update(cx, |this, cx| this.close_session_at(active_idx, window, cx));
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(self.grid_body(entry, window, mono_font, px(0.0), cx))
            .child(render_exit_bar(code, on_restart, on_close, cx))
            .into_any_element()
    }

    fn grid_body(
        &self,
        entry: &SessionEntry,
        window: &Window,
        mono_font: SharedString,
        bottom_radius: Pixels,
        cx: &mut Context<Self>,
    ) -> Div {
        let frame = self.prepare_grid_frame(entry, window, mono_font, cx);
        let gutter = self.build_gutter(
            GutterModel {
                enabled: frame.prompt_marks_active,
                blocks: &frame.visible_blocks,
                cell_height: frame.cell_height,
                padding: frame.style.padding,
                bottom_radius,
            },
            cx,
        );
        let overlays = self.build_overlays(
            OverlayModel {
                enabled: frame.prompt_marks_active,
                is_compact: frame.is_compact,
                blocks: &frame.visible_blocks,
                cell_height: frame.cell_height,
                padding: frame.style.padding,
            },
            cx,
        );
        let ruler = self.build_ruler(
            RulerModel {
                ticks: &frame.ticks,
                total_lines: frame.total_lines,
                screen_lines: frame.screen_lines,
                top_abs: frame.top_abs,
                bottom_radius,
                bounds_slot: Rc::clone(&self.ruler_bounds),
            },
            cx,
        );
        let surface = self.build_grid_surface(
            GridSurfaceParams {
                snapshot: frame.snapshot,
                cache: entry.cache.clone(),
                style: frame.style,
                font_family: frame.font_family,
                row_blocks: visible_to_row_blocks(&frame.visible_blocks),
                overlays,
            },
            cx,
        );
        div()
            .relative()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(gutter)
            .child(surface)
            .child(ruler)
    }

    fn prepare_grid_frame(
        &self,
        entry: &SessionEntry,
        window: &Window,
        mono_font: SharedString,
        cx: &App,
    ) -> GridFrameData {
        let session = entry.entity.read(cx);
        let snapshot = session.take_render_snapshot();
        let display_offset = snapshot.display_offset;
        let all_blocks = session.blocks();
        let prompt_marks_active = self.prefs.prompt_marks && session.has_prompt_marks();
        let history_size = session.history_len();
        let total_lines = session.total_lines();
        let screen_lines = session.screen_lines().max(snapshot.rows.len());
        let style = GridStyle::default();
        let font_family = style.font_family.clone().unwrap_or(mono_font);
        let cell_height = self
            .grid_layout
            .get()
            .map(|l| l.cell_height)
            .unwrap_or_else(|| {
                measure_cell(window, &font_family, style.font_size, style.line_height).height
            });
        let visible_blocks = if prompt_marks_active {
            project_visible_blocks(
                &all_blocks,
                ViewportProjection {
                    history_size,
                    display_offset: snapshot.display_offset,
                    screen_lines,
                    cursor_line: session.cursor_line(),
                    current_id: self.current_block,
                    hovered_id: self.hovered_block,
                },
            )
        } else {
            Vec::new()
        };
        let ticks = collect_ruler_ticks(
            if prompt_marks_active {
                &all_blocks
            } else {
                &[]
            },
            &[],
            total_lines,
        );
        let width = self
            .measured_width
            .get()
            .unwrap_or_else(|| window.viewport_size().width);
        GridFrameData {
            snapshot,
            style,
            font_family,
            cell_height,
            prompt_marks_active,
            is_compact: width < SYNC_COMPACT_WIDTH,
            visible_blocks,
            ticks,
            total_lines,
            screen_lines,
            top_abs: history_size.saturating_sub(display_offset),
        }
    }

    fn build_grid_surface(&self, params: GridSurfaceParams, cx: &mut Context<Self>) -> AnyElement {
        let measured = Rc::clone(&self.measured_dims);
        let grid_layout = Rc::clone(&self.grid_layout);
        let weak = cx.weak_entity();
        let font_family = params.font_family;
        let font_size = params.style.font_size;
        let line_height = params.style.line_height;
        let pad = params.style.padding;
        div()
            .id("terminal-grid-surface")
            .test_support()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_grid_left_down))
            .on_mouse_move(cx.listener(Self::on_grid_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_grid_left_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_grid_left_up))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_grid_right_down))
            .on_scroll(cx.listener(Self::on_grid_scroll_wheel))
            .child(
                TerminalGrid::new(params.snapshot, params.cache)
                    .style(params.style)
                    .blocks(params.row_blocks),
            )
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let metrics = measure_cell(window, &font_family, font_size, line_height);
                        let inner_w = (bounds.size.width - pad * 2.0).max(px(0.0));
                        let inner_h = (bounds.size.height - pad * 2.0).max(px(0.0));
                        let dims = grid_dimensions(inner_w, inner_h, metrics.width, metrics.height);
                        grid_layout.set(Some(GridLayout {
                            origin: point(bounds.origin.x + pad, bounds.origin.y + pad),
                            cell_width: metrics.width,
                            cell_height: metrics.height,
                            cols: dims.0,
                            rows: dims.1,
                        }));
                        if dims.0 == 0 || dims.1 == 0 || measured.get() == dims {
                            return;
                        }
                        measured.set(dims);
                        let weak = weak.clone();
                        cx.defer(move |cx| {
                            let _ = weak.update(cx, |drawer, cx| drawer.sync_measured_size(cx));
                        });
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(params.overlays)
            .into_any_element()
    }

    fn on_grid_left_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = popup_menu::dismiss(&self.context_menu, cx);
        window.focus(&self.focus, cx);
        let Some(layout) = self.grid_layout.get() else {
            return;
        };
        let Some(active) = self.active_session() else {
            return;
        };
        let cell = pixel_to_cell(event.position, layout);
        let mode = click_selection_mode(event.click_count);
        self.selecting = true;
        self.selection_mode = mode;
        self.dragged = false;
        active.update(cx, |session, cx| session.start_selection(cell, mode, cx));
        cx.stop_propagation();
        cx.notify();
    }

    fn on_grid_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            self.update_block_hover(event.position, cx);
            return;
        }
        let Some(layout) = self.grid_layout.get() else {
            return;
        };
        let Some(active) = self.active_session() else {
            return;
        };
        self.dragged = true;
        let cell = pixel_to_cell(event.position, layout);
        let changed = active.update(cx, |session, cx| session.update_selection(cell, cx));
        if changed {
            cx.notify();
        }
    }

    fn on_grid_left_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        self.selecting = false;
        let Some(active) = self.active_session() else {
            return;
        };
        active.update(cx, |session, _| session.end_selection());
        if !self.dragged && self.selection_mode == SelectionMode::Simple {
            active.update(cx, |session, cx| {
                session.clear_selection(cx);
            });
            return;
        }
        if self.prefs.copy_on_select
            && let Some(text) = active.read(cx).selected_text()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn on_grid_right_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selecting = false;
        if let Some(active) = self.active_session() {
            active.update(cx, |session, _| session.end_selection());
        }
        window.focus(&self.focus, cx);
        self.context_menu_pos = event.position;
        popup_menu::open(&self.context_menu, window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn context_menu_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.context_menu.read(cx).is_open {
            return None;
        }
        let has_selection = self
            .active_session()
            .is_some_and(|session| session.read(cx).has_selection());
        let weak_copy = cx.weak_entity();
        let weak_paste = cx.weak_entity();
        let weak_all = cx.weak_entity();
        let weak_clear = cx.weak_entity();
        let model = ContextMenuModel {
            menu: self.context_menu.clone(),
            position: self.context_menu_pos,
            has_selection,
        };
        let actions = ContextMenuActions {
            on_copy: Rc::new(move |_, cx| {
                let _ = weak_copy.update(cx, |this, cx| this.copy_selection(cx));
            }),
            on_paste: Rc::new(move |_, cx| {
                let _ = weak_paste.update(cx, |this, cx| this.paste_into_active(cx));
            }),
            on_select_all: Rc::new(move |_, cx| {
                let _ = weak_all.update(cx, |this, cx| this.select_all_active(cx));
            }),
            on_clear: Rc::new(move |_, cx| {
                let _ = weak_clear.update(cx, |this, cx| this.clear_active(cx));
            }),
        };
        Some(render_context_menu(model, actions, cx))
    }

    fn width_tracker(&self, cx: &mut Context<Self>) -> AnyElement {
        let measured = Rc::clone(&self.measured_width);
        let weak = cx.weak_entity();
        canvas(
            move |bounds, _, cx| {
                let next = bounds.size.width;
                let prev = measured.get();
                let wrap_changed =
                    prev.is_some_and(|w| (w < HEADER_WRAP_WIDTH) != (next < HEADER_WRAP_WIDTH));
                let compact_changed =
                    prev.is_some_and(|w| (w < SYNC_COMPACT_WIDTH) != (next < SYNC_COMPACT_WIDTH));
                let first_narrow = prev.is_none() && next < HEADER_WRAP_WIDTH;
                measured.set(Some(next));
                if wrap_changed || compact_changed || first_narrow {
                    defer_notify(weak.clone(), cx);
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element()
    }
}

impl Render for TerminalDrawer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let border = if self.focus.is_focused(window) {
            t.colors.accent
        } else {
            t.colors.line
        };
        let header = self.header(window, cx);
        let body = self.body(window, t.typography.mono_font.clone(), cx);
        let tracker = self.width_tracker(cx);
        let menu = self.context_menu_layer(cx);
        let toast = self.toast_layer(cx);

        div()
            .id("terminal-drawer")
            .test_support()
            .aria_label(navo_l10n::tr("terminal-drawer-label"))
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .bg(t.terminal.background)
            .border_1()
            .border_color(border)
            .rounded(t.radii.card)
            .overflow_hidden()
            .on_action(cx.listener(|this, _: &NewSession, window, cx| {
                this.new_session(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenShellPicker, window, cx| {
                this.open_shell_picker(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseSession, window, cx| {
                this.close_session_at(this.active, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextSession, window, cx| {
                this.next_session(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousSession, window, cx| {
                this.previous_session(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Copy, _, cx| {
                this.copy_selection(cx);
            }))
            .on_action(cx.listener(|this, _: &Paste, _, cx| {
                this.paste_into_active(cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                this.select_all_active(cx);
            }))
            .on_action(cx.listener(|this, _: &Clear, _, cx| {
                this.clear_active(cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousCommand, window, cx| {
                this.step_block(BlockStep::Previous, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextCommand, window, cx| {
                this.step_block(BlockStep::Next, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyCommandOutput, _, cx| {
                this.copy_block_output(None, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyCommand, _, cx| {
                this.copy_block_command(None, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(tracker)
            .child(header)
            .child(body)
            .children(toast)
            .children(menu)
    }
}
