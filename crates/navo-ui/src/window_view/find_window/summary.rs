//! 2 px search progress track and 28 px summary row for the floating find-results window.

use std::time::{Duration, Instant};

use gpui_kit::base::TestSupportExt;
use gpui_kit::{Animation, AnimationExt, Role};
use navo_l10n::t;

use super::FindWindow;
use crate::find_results::book::{FindBook, FindTab};
use crate::find_results::rows::{AUTO_LINES_LIMIT, LinesShown};
use crate::prelude::*;
use crate::primitives::Tooltip;
use crate::tokens::{self, Theme};

/// Fixed logical height of the progress track directly under the query row.
const PROGRESS_HEIGHT: f32 = 2.;
/// Fixed logical height of the summary row under the progress track.
const SUMMARY_HEIGHT: f32 = 28.;
/// Height of segmented and toggle controls inside the 28 px summary row.
const CONTROL_HEIGHT: f32 = 20.;
/// Calm fade cycle for the indeterminate progress bar while a search is running.
const PROGRESS_PULSE: Duration = Duration::from_millis(2400);

/// Active tab summary counts and toggle states read for rendering.
struct SummarySnapshot {
    has_tab: bool,
    running: bool,
    hits: u64,
    files: u64,
    scanned: u64,
    grouped: bool,
    lines_visible: bool,
}

/// Visual properties for a compact button in the summary row.
struct ActionControl {
    id: &'static str,
    text: String,
    label: String,
    active: bool,
    disabled: bool,
}

impl FindWindow {
    /// Sets grouped (Folders) vs flat view mode on the active tab and rebuilds rows.
    pub(super) fn set_grouped(&mut self, grouped: bool, cx: &mut Context<Self>) {
        self.book().update(cx, |book, cx| {
            let Some(tab) = book.active_mut() else {
                return;
            };
            if tab.mode.grouped == grouped {
                return;
            }
            tab.mode.grouped = grouped;
            tab.rebuild_rows(Instant::now());
            cx.notify();
        });
    }

    /// Toggles grouped (Folders) vs flat view mode on the active tab.
    pub(super) fn toggle_groups(&mut self, cx: &mut Context<Self>) {
        let grouped = self
            .book()
            .read(cx)
            .active()
            .is_some_and(|tab| tab.mode.grouped);
        self.set_grouped(!grouped, cx);
    }

    /// Toggles hit preview lines visibility on the active tab and rebuilds rows.
    pub(super) fn toggle_lines(&mut self, cx: &mut Context<Self>) {
        self.book().update(cx, |book, cx| {
            let Some(tab) = book.active_mut() else {
                return;
            };
            tab.mode.lines = if lines_visible(tab) {
                LinesShown::Off
            } else {
                LinesShown::On
            };
            tab.rebuild_rows(Instant::now());
            cx.notify();
        });
    }

    /// Invokes or toggles the Keep action for the active tab.
    pub(super) fn trigger_keep(&mut self, cx: &mut Context<Self>) {
        if self.book().read(cx).active().is_none() {
            return;
        }
        self.keep_open = !self.keep_open;
        cx.notify();
    }

    /// Closes an active Keep state, returning whether one was open.
    pub(super) fn dismiss_keep(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.keep_open {
            return false;
        }
        self.keep_open = false;
        cx.notify();
        true
    }

    /// Builds the 2 px progress track directly below the query row.
    pub(super) fn progress_track(&self, cx: &Context<Self>) -> impl IntoElement {
        let t = tokens::current(cx);
        let running = self
            .book()
            .read(cx)
            .active()
            .is_some_and(FindTab::is_running);
        let reduce_motion = cx.reduce_motion();

        let slot = div()
            .id("find-progress-track")
            .test_support()
            .w_full()
            .h(px(PROGRESS_HEIGHT))
            .flex_none()
            .overflow_hidden();

        if !running {
            return slot;
        }

        slot.role(Role::ProgressIndicator)
            .aria_label(t!("find-progress-searching"))
            .bg(t.surfaces.progress_track)
            .child(progress_fill(t, reduce_motion))
    }

    /// Builds the 28 px summary row with counts on the left and view/keep controls on the right.
    pub(super) fn summary_row(&self, cx: &Context<Self>) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let snap = snapshot(self.book().read(cx));

        div()
            .id("find-summary-row")
            .test_support()
            .h(px(SUMMARY_HEIGHT))
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(t.spacing.sm)
            .px(t.spacing.sm)
            .bg(t.colors.rail)
            .border_b_1()
            .border_color(t.colors.line)
            .child(summary_text(&snap, &t))
            .child(self.summary_controls(&snap, &t, cx))
    }

    fn summary_controls(
        &self,
        snap: &SummarySnapshot,
        t: &Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let disabled = !snap.has_tab;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.spacing.xs)
            .child(self.view_mode_segments(snap, t, cx))
            .child(control_button(
                ActionControl {
                    id: "find-summary-lines",
                    text: t!("find-summary-lines"),
                    label: t!("cmd-find-results-toggle-lines"),
                    active: snap.has_tab && snap.lines_visible,
                    disabled,
                },
                t,
                cx.listener(|view, _, _, cx| view.toggle_lines(cx)),
            ))
            .child(control_button(
                ActionControl {
                    id: "find-summary-keep",
                    text: t!("find-summary-keep"),
                    label: t!("cmd-find-results-keep"),
                    active: snap.has_tab && self.keep_open,
                    disabled,
                },
                t,
                cx.listener(|view, _, _, cx| view.trigger_keep(cx)),
            ))
    }

    fn view_mode_segments(
        &self,
        snap: &SummarySnapshot,
        t: &Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let disabled = !snap.has_tab;
        let tip: SharedString = t!("cmd-find-results-toggle-groups").into();
        div()
            .id("find-summary-mode")
            .role(Role::Group)
            .aria_label(t!("find-summary-view-mode"))
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .h(px(CONTROL_HEIGHT))
            .rounded(t.radii.sm)
            .border_1()
            .border_color(t.colors.line)
            .bg(t.surfaces.field)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(mode_segment(
                "find-summary-folders",
                t!("find-summary-folders"),
                snap.has_tab && snap.grouped,
                disabled,
                t,
                cx.listener(|view, _, _, cx| view.set_grouped(true, cx)),
            ))
            .child(mode_segment(
                "find-summary-flat",
                t!("find-summary-flat"),
                snap.has_tab && !snap.grouped,
                disabled,
                t,
                cx.listener(|view, _, _, cx| view.set_grouped(false, cx)),
            ))
    }
}

fn progress_fill(t: &Theme, reduce_motion: bool) -> AnyElement {
    let bar = div()
        .id("find-progress-bar")
        .test_support()
        .h_full()
        .w(relative(0.4))
        .bg(t.surfaces.progress_fill);
    if reduce_motion {
        return bar.into_any_element();
    }
    bar.with_animation(
        "find-progress-pulse",
        Animation::new(PROGRESS_PULSE).repeat(),
        |bar, delta| bar.opacity(0.55 + 0.45 * (delta * std::f32::consts::TAU).sin().abs()),
    )
    .into_any_element()
}

fn summary_text(snap: &SummarySnapshot, t: &Theme) -> impl IntoElement {
    let text = format_summary(snap);
    div()
        .id("find-summary-text")
        .role(Role::Status)
        .aria_label(text.clone())
        .test_support()
        .flex_1()
        .min_w_0()
        .truncate()
        .font_family(t.typography.numbers_font.clone())
        .text_size(t.typography.tiny)
        .text_color(t.colors.muted)
        .child(text)
}

fn mode_segment(
    id: &'static str,
    label: String,
    active: bool,
    disabled: bool,
    t: &Theme,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let fg = if disabled {
        t.colors.faint
    } else if active {
        t.colors.text
    } else {
        t.colors.muted
    };
    let hover = t.colors.hover;
    div()
        .id(id)
        .role(Role::RadioButton)
        .aria_label(label.clone())
        .aria_selected(active)
        .test_support()
        .tab_stop(false)
        .flex()
        .flex_none()
        .items_center()
        .h_full()
        .px(t.spacing.sm)
        .rounded(t.radii.xs)
        .whitespace_nowrap()
        .text_size(t.typography.tiny)
        .text_color(fg)
        .when(active, |el| {
            el.bg(t.colors.surface).font_weight(FontWeight::SEMIBOLD)
        })
        .when(!disabled, |el| {
            el.cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(on_click)
        })
        .child(label)
}

fn control_button(
    spec: ActionControl,
    t: &Theme,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (bg, border, fg) = if spec.disabled {
        (t.surfaces.field, t.colors.line, t.colors.faint)
    } else if spec.active {
        (t.colors.hover, t.colors.accent, t.colors.accent_text)
    } else {
        (t.surfaces.field, t.colors.line, t.colors.muted)
    };
    let tip: SharedString = spec.label.clone().into();
    let hover = t.colors.hover;

    div()
        .id(spec.id)
        .role(Role::Button)
        .aria_label(spec.label)
        .aria_selected(spec.active)
        .test_support()
        .tab_stop(false)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(CONTROL_HEIGHT))
        .px(t.spacing.sm)
        .rounded(t.radii.sm)
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .whitespace_nowrap()
        .text_size(t.typography.tiny)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .when(!spec.disabled, |el| {
            el.cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(on_click)
        })
        .child(spec.text)
}

fn snapshot(book: &FindBook) -> SummarySnapshot {
    let Some(tab) = book.active() else {
        return SummarySnapshot {
            has_tab: false,
            running: false,
            hits: 0,
            files: 0,
            scanned: 0,
            grouped: true,
            lines_visible: true,
        };
    };
    let store_files = u64::try_from(tab.store.file_count()).unwrap_or(u64::MAX);
    SummarySnapshot {
        has_tab: true,
        running: tab.is_running(),
        hits: u64::from(tab.store.hit_total()).max(tab.progress.hits),
        files: store_files.max(tab.progress.matched),
        scanned: tab.progress.scanned,
        grouped: tab.mode.grouped,
        lines_visible: lines_visible(tab),
    }
}

fn lines_visible(tab: &FindTab) -> bool {
    match tab.mode.lines {
        LinesShown::Auto => tab.store.hit_total() <= AUTO_LINES_LIMIT,
        LinesShown::On => true,
        LinesShown::Off => false,
    }
}

fn format_summary(snap: &SummarySnapshot) -> String {
    if !snap.has_tab {
        return String::new();
    }
    let hits = t!("find-summary-hits", count = snap.hits);
    let files = t!("find-summary-files", count = snap.files);
    let counts = t!(
        "find-summary-counts",
        hits = hits.as_str(),
        files = files.as_str()
    );
    if snap.running || snap.scanned > 0 {
        let searched = t!("find-summary-searched", count = snap.scanned);
        return t!(
            "find-summary-with-searched",
            counts = counts.as_str(),
            searched = searched.as_str()
        );
    }
    counts
}
