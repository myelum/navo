//! 24 px virtualized hit list, whole-row wheel scroll, cursor navigation, and 16 ms live poll.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui_kit::base::{Scrollbar, ScrollbarMode, TestSupportExt};
use gpui_kit::{Animation, AnimationExt, Role, ScrollDelta, ScrollEvent, Task, canvas};
use navo_core::find::Compiled;
use navo_l10n::t;
use sidewise_ui::window_view::viewer::paged::scroll::ByteScroll;

use super::FindWindow;
use super::list_rows::{
    LINE_NUM_COL, ROW_HEIGHT, RowCtx, build_sticky_band, empty_list_shell, render_file,
    render_folder, render_line, render_not_stored,
};
use crate::find_results::book::{FindBook, FindTab};
use crate::find_results::rows::{LINES_PER_FILE, Row};
use crate::find_results::scroll::Scroll;
use crate::prelude::*;
use crate::tokens::{self, Theme};

/// Viewport width below which Size and Modified columns hide.
const NARROW_WIDTH: f32 = 560.;
/// Estimated combined chrome height (title 36 + query 36 + progress 2 + summary 28 + footer 30).
const CHROME_HEIGHT: f32 = 132.;
/// Live drain poll interval while any search tab is running.
const POLL_INTERVAL: Duration = Duration::from_millis(16);

/// Per-window list scroll handle, poll task, compiled matcher cache, and fade-in tracking.
#[derive(Default)]
pub(super) struct ListState {
    scroll: ByteScroll,
    poll_task: Option<Task<()>>,
    compiled: Option<(u64, String, Option<Compiled>)>,
    known_files: HashMap<u64, usize>,
    fade_from: HashMap<u64, usize>,
    pixel_remainder: f32,
    pixel_tab: Option<u64>,
}

impl ListState {
    /// Drops cached per-tab entries for tabs that have been closed.
    pub(super) fn prune_tabs(&mut self, book: &FindBook) {
        let live: HashSet<u64> = book.tabs().iter().map(|tab| tab.id).collect();
        self.known_files.retain(|id, _| live.contains(id));
        self.fade_from.retain(|id, _| live.contains(id));
        if self
            .compiled
            .as_ref()
            .is_some_and(|(id, _, _)| !live.contains(id))
        {
            self.compiled = None;
        }
        if self.pixel_tab.is_some_and(|id| !live.contains(&id)) {
            self.pixel_tab = None;
            self.pixel_remainder = 0.0;
        }
    }
}

#[cfg(test)]
impl FindWindow {
    pub(in crate::window_view) fn list_scroll_handle(&self) -> &ByteScroll {
        &self.list.scroll
    }
}

impl FindWindow {
    /// Starts or cancels the 16 ms live poll loop based on whether any tab is running.
    pub(super) fn ensure_poll(&mut self, cx: &mut Context<Self>) {
        let any_running = self.book().read(cx).tabs().iter().any(FindTab::is_running);
        if !any_running {
            self.list.poll_task = None;
            return;
        }
        if self.list.poll_task.is_some() {
            return;
        }
        self.list.poll_task = Some(cx.spawn(async move |this, cx| {
            run_poll_loop(this, cx).await;
        }));
    }

    fn poll_once(&mut self, cx: &mut Context<Self>) -> bool {
        self.book().update(cx, |book, cx| {
            if book.drain(Instant::now()) {
                cx.notify();
            }
        });
        let still_running = self.book().read(cx).tabs().iter().any(FindTab::is_running);
        if !still_running {
            self.list.poll_task = None;
        }
        still_running
    }

    /// Moves the active tab's cursor by `delta` rows, keeping it uncovered by the sticky band.
    pub(super) fn move_cursor(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.book().update(cx, |book, cx| {
            let Some(tab) = book.active_mut() else {
                return;
            };
            if tab.rows.is_empty() {
                return;
            }
            let current = tab.cursor_index().unwrap_or(0);
            let last = tab.rows.len() - 1;
            let next = if delta >= 0 {
                current.saturating_add(delta as usize).min(last)
            } else {
                current.saturating_sub(delta.unsigned_abs())
            };
            tab.cursor = tab.rows.get(next).copied();
            tab.scroll.keep_visible(next, &tab.rows, &tab.store);
            cx.notify();
        });
    }

    /// Moves the active tab's cursor to the first or last row.
    pub(super) fn move_cursor_end(&mut self, to_end: bool, cx: &mut Context<Self>) {
        self.book().update(cx, |book, cx| {
            let Some(tab) = book.active_mut() else {
                return;
            };
            if tab.rows.is_empty() {
                return;
            }
            let next = if to_end { tab.rows.len() - 1 } else { 0 };
            tab.cursor = tab.rows.get(next).copied();
            tab.scroll.keep_visible(next, &tab.rows, &tab.store);
            cx.notify();
        });
    }

    /// Moves the active tab's cursor by one viewport page up or down.
    pub(super) fn move_cursor_page(&mut self, down: bool, cx: &mut Context<Self>) {
        let step = self
            .book()
            .read(cx)
            .active()
            .map_or(1, |tab| tab.scroll.visible.max(1));
        let delta = isize::try_from(step).unwrap_or(isize::MAX);
        self.move_cursor(if down { delta } else { -delta }, cx);
    }

    fn select_row(&mut self, index: usize, cx: &mut Context<Self>) {
        self.book().update(cx, |book, cx| {
            let Some(tab) = book.active_mut() else {
                return;
            };
            let Some(row) = tab.rows.get(index).copied() else {
                return;
            };
            tab.cursor = Some(row);
            tab.scroll.keep_visible(index, &tab.rows, &tab.store);
            cx.notify();
        });
    }

    /// Expands a file's stored hit lines; when invoked from `Row::More`, moves cursor to the first new line.
    pub(super) fn expand_file(&mut self, file: u32, cx: &mut Context<Self>) {
        self.book().update(cx, |book, cx| {
            let Some(tab) = book.active_mut() else {
                return;
            };
            let was_more = matches!(tab.cursor, Some(Row::More { file: f, .. }) if f == file);
            if !tab.expanded.insert(file) {
                return;
            }
            tab.rebuild_rows(Instant::now());
            let first_new = Row::Line {
                file,
                nth: u16::try_from(LINES_PER_FILE).unwrap_or(u16::MAX),
            };
            if was_more && tab.rows.contains(&first_new) {
                tab.cursor = Some(first_new);
            }
            cx.notify();
        });
    }

    fn on_list_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let active_id = self.book().read(cx).active().map(|tab| tab.id);
        if self.list.pixel_tab != active_id {
            self.list.pixel_tab = active_id;
            self.list.pixel_remainder = 0.0;
        }
        match event.delta {
            ScrollDelta::Lines(lines) => self.scroll_lines(-lines.y, cx),
            ScrollDelta::Pixels(pixels) => self.scroll_pixels(-f32::from(pixels.y), cx),
        }
    }

    fn scroll_lines(&mut self, dy: f32, cx: &mut Context<Self>) {
        self.list.pixel_remainder = 0.0;
        let notches = line_notches(dy);
        if notches == 0 {
            return;
        }
        self.book().update(cx, |book, cx| {
            let Some(tab) = book.active_mut() else {
                return;
            };
            let len = tab.rows.len();
            tab.scroll.wheel(notches, len);
            cx.notify();
        });
    }

    fn scroll_pixels(&mut self, dy: f32, cx: &mut Context<Self>) {
        if dy == 0.0 {
            return;
        }
        if self.list.pixel_remainder != 0.0 && self.list.pixel_remainder.signum() != dy.signum() {
            self.list.pixel_remainder = 0.0;
        }
        self.list.pixel_remainder += dy;
        let rows = (self.list.pixel_remainder / ROW_HEIGHT).trunc() as isize;
        if rows == 0 {
            return;
        }
        self.list.pixel_remainder -= rows as f32 * ROW_HEIGHT;
        self.book().update(cx, |book, cx| {
            if let Some(tab) = book.active_mut() {
                let max_top = tab.rows.len().saturating_sub(tab.scroll.visible.max(1));
                tab.scroll.top = shift_top(tab.scroll.top, rows, max_top);
                cx.notify();
            }
        });
    }

    /// Synchronizes viewport row count, scrollbar drag, compiled matcher, and file fade watermark.
    fn sync_list(&mut self, window: &Window, cx: &mut Context<Self>) {
        let measured = self.list.scroll.height();
        let height = if measured > px(0.) {
            measured
        } else {
            (window.viewport_size().height - px(CHROME_HEIGHT)).max(px(ROW_HEIGHT))
        };
        let visible = (f32::from(height) / ROW_HEIGHT).floor().max(1.) as usize;
        let drag = self.list.scroll.take_drag();

        let (tab_meta, top, total) = self.book().update(cx, |book, _| {
            let Some(tab) = book.active_mut() else {
                return (None, 0, 0);
            };
            tab.scroll.visible = visible;
            let len = tab.rows.len();
            if let Some(fraction) = drag {
                let max_top = len.saturating_sub(visible);
                tab.scroll.top = Scroll::snap(fraction as f32, max_top + 1);
            }
            tab.scroll.wheel(0, len);
            (
                Some((tab.id, tab.store.file_count(), tab.is_running())),
                tab.scroll.top,
                len,
            )
        });

        show_scrollbar(&self.list.scroll, top, visible, total);

        let Some((tab_id, file_count, running)) = tab_meta else {
            return;
        };
        self.update_fade_watermark(tab_id, file_count, running);
        self.refresh_compiled(cx);
    }

    fn update_fade_watermark(&mut self, tab_id: u64, file_count: usize, running: bool) {
        if !running {
            self.list.known_files.insert(tab_id, file_count);
            self.list.fade_from.insert(tab_id, usize::MAX);
            return;
        }
        match self.list.known_files.get(&tab_id).copied() {
            Some(old) if file_count > old => {
                self.list.fade_from.insert(tab_id, old);
                self.list.known_files.insert(tab_id, file_count);
            }
            None => {
                self.list.known_files.insert(tab_id, file_count);
                self.list.fade_from.insert(tab_id, file_count);
            }
            Some(_) => {}
        }
    }

    fn refresh_compiled(&mut self, cx: &App) {
        let book = self.book().read(cx);
        let Some(tab) = book.active() else {
            return;
        };
        let cache_hit = self
            .list
            .compiled
            .as_ref()
            .is_some_and(|(id, cached, _)| *id == tab.id && cached == tab.text.as_str());
        if cache_hit {
            return;
        }
        let compiled = Compiled::new(&tab.query).ok();
        self.list.compiled = Some((tab.id, tab.text.clone(), compiled));
    }

    /// Renders the 24 px virtualized hit list, opaque sticky folder band, and vertical scrollbar.
    pub(super) fn results_list(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        self.sync_list(window, cx);
        let t = tokens::current(cx).clone();
        let narrow = f32::from(window.viewport_size().width) < NARROW_WIDTH;
        let reduce_motion = cx.reduce_motion();
        let book = self.book().read(cx);
        let Some(tab) = book.active() else {
            return empty_list_shell(&t);
        };

        let ctx = self.build_row_ctx(tab, &t, narrow, reduce_motion);
        let start = tab.scroll.top.min(tab.rows.len());
        let end = start
            .saturating_add(tab.scroll.visible.max(1))
            .min(tab.rows.len());
        let rows: Vec<AnyElement> = (start..end)
            .filter_map(|index| {
                let row = *tab.rows.get(index)?;
                Some(self.render_row(tab, index, row, &ctx, cx))
            })
            .collect();
        let sticky = build_sticky_band(tab, &t);

        div()
            .id("find-results-list")
            .role(Role::List)
            .aria_label(t!("find-results-list-label"))
            .test_support()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(t.colors.background)
            .on_scroll(cx.listener(|view, event: &ScrollEvent, _, cx| {
                view.on_list_wheel(event, cx);
            }))
            .child(measure_viewport(self.list.scroll.clone(), cx.entity_id()))
            .child(div().flex().flex_col().w_full().children(rows))
            .children(sticky)
            .child(
                Scrollbar::vertical(&self.list.scroll)
                    .id("find-results-scrollbar")
                    .mode(ScrollbarMode::Always),
            )
            .into_any_element()
    }

    fn build_row_ctx<'a>(
        &'a self,
        tab: &FindTab,
        t: &'a Theme,
        narrow: bool,
        reduce_motion: bool,
    ) -> RowCtx<'a> {
        let compiled = self
            .list
            .compiled
            .as_ref()
            .filter(|(id, _, _)| *id == tab.id)
            .and_then(|(_, _, compiled)| compiled.as_ref());
        RowCtx {
            t,
            tab_id: tab.id,
            narrow,
            grouped: tab.mode.grouped,
            max_folder_hits: tab.store.max_folder_hits(),
            reduce_motion,
            fade_from: self
                .list
                .fade_from
                .get(&tab.id)
                .copied()
                .unwrap_or(usize::MAX),
            compiled,
        }
    }

    fn render_row(
        &self,
        tab: &FindTab,
        index: usize,
        row: Row,
        ctx: &RowCtx<'_>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let is_cursor = tab.cursor == Some(row);
        let (label, content, fade_id) = match row {
            Row::Folder(folder_id) => render_folder(tab, folder_id, ctx),
            Row::File(file_id) => render_file(tab, file_id, ctx),
            Row::Line { file, nth } => render_line(tab, file, nth, ctx),
            Row::More { file, hidden } => self.render_more(tab, file, hidden, ctx, cx),
        };
        let bg = if is_cursor {
            ctx.t.colors.selection
        } else {
            ctx.t.colors.background
        };
        let hover = ctx.t.colors.hover;
        let shell = div()
            .id(("find-row", index))
            .role(Role::ListItem)
            .aria_label(label)
            .aria_selected(is_cursor)
            .test_support()
            .w_full()
            .h(px(ROW_HEIGHT))
            .flex()
            .flex_none()
            .items_center()
            .bg(bg)
            .when(!is_cursor, |el| el.hover(move |style| style.bg(hover)))
            .on_click(cx.listener(move |view, _, _, cx| view.select_row(index, cx)))
            .child(content);

        match fade_id {
            Some(file_id) if !ctx.reduce_motion => shell
                .with_animation(
                    ("find-file-fade", ctx.tab_id ^ (u64::from(file_id) << 32)),
                    Animation::new(ctx.t.motion.fade),
                    |el, delta| el.opacity(delta),
                )
                .into_any_element(),
            _ => shell.into_any_element(),
        }
    }

    fn render_more(
        &self,
        tab: &FindTab,
        file: u32,
        hidden: u32,
        ctx: &RowCtx<'_>,
        cx: &Context<Self>,
    ) -> (SharedString, AnyElement, Option<u32>) {
        if tab.expanded.contains(&file) {
            return render_not_stored(file, hidden, ctx.t);
        }
        let label: SharedString = t!("find-row-more", count = hidden).into();
        let el = div()
            .id(("find-more-row", file as usize))
            .role(Role::Button)
            .aria_label(label.clone())
            .test_support()
            .w_full()
            .h_full()
            .flex()
            .items_center()
            .pl(px(LINE_NUM_COL) + ctx.t.spacing.lg)
            .pr(ctx.t.spacing.sm + Scrollbar::width())
            .text_size(ctx.t.typography.tiny)
            .text_color(ctx.t.colors.accent_text)
            .cursor_pointer()
            .on_click(cx.listener(move |view, _, _, cx| view.expand_file(file, cx)))
            .child(label.clone())
            .into_any_element();
        (label, el, None)
    }
}

fn show_scrollbar(handle: &ByteScroll, top: usize, visible: usize, total: usize) {
    let visible = visible.max(1);
    if total <= visible {
        handle.show(0., 1.);
        return;
    }
    let max_top = total - visible;
    let fraction = top.min(max_top) as f64 / max_top as f64;
    let pages = total as f64 / visible as f64;
    handle.show(fraction, pages);
}

fn measure_viewport(scroll: ByteScroll, entity: gpui_kit::EntityId) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            if scroll.measure(bounds) {
                window.on_next_frame(move |_, cx| cx.notify(entity));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

fn line_notches(raw: f32) -> i32 {
    if raw > 0.0 {
        raw.ceil() as i32
    } else if raw < 0.0 {
        raw.floor() as i32
    } else {
        0
    }
}

fn shift_top(top: usize, rows: isize, max_top: usize) -> usize {
    if rows >= 0 {
        top.saturating_add(rows as usize).min(max_top)
    } else {
        top.saturating_sub(rows.unsigned_abs()).min(max_top)
    }
}

async fn run_poll_loop(this: gpui_kit::WeakEntity<FindWindow>, cx: &mut gpui_kit::AsyncApp) {
    loop {
        cx.background_executor().timer(POLL_INTERVAL).await;
        if !matches!(this.update(cx, |view, cx| view.poll_once(cx)), Ok(true)) {
            break;
        }
    }
}
