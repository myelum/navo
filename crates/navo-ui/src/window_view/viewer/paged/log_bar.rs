//! Log tools bar for the paged text viewer: level filter chips and include/exclude regex inputs.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::{ObservedElement, TestSupportExt};
use gpui_kit::component::input::InputEvent;
use gpui_kit::{ClickEvent, Focusable, Role, Stateful, Subscription};
use navo_l10n::{FluentArgs, tr, tr_args};
use sidewise_kit::languages::lines::LogLevel;

use super::PagedView;
use super::lines::PagedKind;
use super::log_filter::{FilterPatternError, LogFilter, count_filtered};
use super::moves::Move;
use crate::format;
use crate::prelude::*;
use crate::primitives::{Button, ButtonVariant, TextField, TextFieldState, text_field_state};
use crate::tokens::Theme;
use crate::window_view::viewer::files::Reopen;
use crate::window_view::viewer::search::jobs::{Job, Throttle, spawn_job};

const COUNT_EVERY: Duration = Duration::from_millis(120);
const FILTER_INPUT_WIDTH: f32 = 156.;
const FILTER_INPUT_MIN: f32 = 72.;

/// Live count of matching rows produced by the background streaming counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FilterCount {
    pub matched: u64,
    pub done: bool,
}

/// Messages sent from the background streaming filter counter to `PagedView`.
pub(super) enum FilterCountMessage {
    Progress(u64),
    Done(Result<Option<u64>, String>),
}

/// Log tools state owned by `PagedView`.
pub(super) struct LogToolsState {
    pub open: bool,
    pub levels: u8,
    pub show_deltas: bool,
    pub jsonl_columns: bool,
    include_input: Option<Entity<TextFieldState>>,
    exclude_input: Option<Entity<TextFieldState>>,
    _subs: Vec<Subscription>,
    filter: Option<Arc<LogFilter>>,
    error: Option<SharedString>,
    pub rev: u64,
    saved_top: Option<u64>,
    count: Option<FilterCount>,
    count_job: Option<Job>,
}

impl Default for LogToolsState {
    fn default() -> Self {
        Self {
            open: false,
            levels: LogLevel::ALL_MASK,
            show_deltas: false,
            jsonl_columns: false,
            include_input: None,
            exclude_input: None,
            _subs: Vec::new(),
            filter: None,
            error: None,
            rev: 0,
            saved_top: None,
            count: None,
            count_job: None,
        }
    }
}

impl LogToolsState {
    /// Returns the compiled streaming filter when active, else `None`.
    pub(super) fn active_filter(&self) -> Option<Arc<LogFilter>> {
        self.filter.clone()
    }

    /// True when any level chip is unchecked or an include/exclude regex is active.
    pub(super) fn is_filtered(&self) -> bool {
        self.filter.is_some()
    }

    /// Drops the saved pre-filter anchor once the user manually scrolls filtered rows.
    pub(super) fn user_scrolled(&mut self) {
        if self.is_filtered() {
            self.saved_top = None;
        }
    }
}

/// Element id for one level filter chip.
fn level_id(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Error => "log-level-error",
        LogLevel::Warn => "log-level-warn",
        LogLevel::Info => "log-level-info",
        LogLevel::Debug => "log-level-debug",
        LogLevel::Trace => "log-level-trace",
    }
}

/// Theme token text colour for an active level chip.
fn level_color(t: &Theme, level: LogLevel) -> Hsla {
    match level {
        LogLevel::Error => t.colors.mark,
        LogLevel::Warn => t.colors.warn,
        LogLevel::Info => t.colors.accent_text,
        LogLevel::Debug | LogLevel::Trace => t.colors.muted,
    }
}

/// Accessible label for a level chip describing its current on/off state.
fn level_aria(level: LogLevel, is_on: bool) -> String {
    let mut args = FluentArgs::new();
    args.set("level", level.label());
    let key = if is_on {
        "log-tools-level-on"
    } else {
        "log-tools-level-off"
    };
    tr_args(key, &args)
}

/// Formats a regex compile error using Fluent strings.
fn pattern_error_text(error: FilterPatternError) -> SharedString {
    match error {
        FilterPatternError::TooComplex => tr("log-tools-regex-too-complex").into(),
        FilterPatternError::Syntax(message) => {
            let mut args = FluentArgs::new();
            args.set("error", message);
            tr_args("log-tools-regex-invalid", &args).into()
        }
    }
}

/// Formats the active match count for the bar's status label.
fn count_status_text(count: FilterCount) -> SharedString {
    let shown = format::bytes(count.matched);
    let mut args = FluentArgs::new();
    args.set("shown", shown);
    if count.done {
        args.set("count", count.matched);
        tr_args("log-tools-matched", &args).into()
    } else {
        tr_args("log-tools-matching", &args).into()
    }
}

/// Starts a cancellable background streaming match counter for `filter`.
fn start_filter_count(reopen: Reopen, filter: Arc<LogFilter>, cx: &mut Context<PagedView>) -> Job {
    spawn_job(
        cx,
        move |cancel, send| {
            let mut throttle = Throttle::new(COUNT_EVERY);
            let result = reopen().and_then(|src| {
                count_filtered(&*src, &filter, cancel, &mut |matched| {
                    throttle.when_due(|| send(FilterCountMessage::Progress(matched)));
                })
            });
            send(FilterCountMessage::Done(result));
        },
        PagedView::filter_count_message,
    )
}

/// Builds one level filter chip button.
fn level_chip(
    t: &Theme,
    level: LogLevel,
    is_on: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> ObservedElement<Stateful<Div>> {
    let fill = if is_on {
        t.colors.selection
    } else {
        t.colors.rail
    };
    let text = if is_on {
        level_color(t, level)
    } else {
        t.colors.faint
    };
    let border = if is_on {
        t.colors.accent
    } else {
        t.colors.line
    };
    div()
        .id(level_id(level))
        .role(Role::Button)
        .aria_label(level_aria(level, is_on))
        .test_support()
        .cursor_pointer()
        .flex_none()
        .px(t.spacing.sm)
        .py(t.spacing.xxs)
        .rounded(t.radii.sm)
        .border_1()
        .border_color(border)
        .bg(fill)
        .text_size(t.typography.tiny)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text)
        .on_click(on_click)
        .child(level.label())
}

impl PagedView {
    /// Header button that opens or closes the Log tools bar; hidden while Find/GoTo is open.
    pub(super) fn log_tools_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        if self.kind != PagedKind::Text || self.find.bar.is_some() {
            return None;
        }
        let variant = if self.log_tools.open || self.log_tools.is_filtered() {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Ghost
        };
        Some(
            Button::new("paged-log-tools", tr("log-tools-button"))
                .variant(variant)
                .tooltip(tr("log-tools-tooltip"))
                .on_click(cx.listener(|view, _, window, cx| view.toggle_log_tools(window, cx))),
        )
    }

    /// Toggles the Log tools bar, lazily creating its include/exclude inputs.
    pub(super) fn toggle_log_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.kind != PagedKind::Text {
            return;
        }
        self.log_tools.open = !self.log_tools.open;
        if self.log_tools.open {
            self.ensure_log_inputs(window, cx);
        }
        cx.notify();
    }

    /// Creates the include and exclude text inputs once and subscribes to their changes.
    fn ensure_log_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.log_tools.include_input.is_some() {
            return;
        }
        let include = text_field_state(tr("log-tools-include-placeholder"), window, cx);
        let exclude = text_field_state(tr("log-tools-exclude-placeholder"), window, cx);
        let sub_inc = cx.subscribe_in(&include, window, |view, _, event: &InputEvent, win, cx| {
            view.log_input_event(event, win, cx);
        });
        let sub_exc = cx.subscribe_in(&exclude, window, |view, _, event: &InputEvent, win, cx| {
            view.log_input_event(event, win, cx);
        });
        self.log_tools.include_input = Some(include);
        self.log_tools.exclude_input = Some(exclude);
        self.log_tools._subs = vec![sub_inc, sub_exc];
    }

    /// Handles changes and Enter inside either log filter input.
    fn log_input_event(&mut self, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => self.rebuild_log_filter(cx),
            InputEvent::PressEnter { .. } => {
                self.rebuild_log_filter(cx);
                window.focus(&self.focus, cx);
            }
            _ => {}
        }
    }

    /// Returns focus from an active log filter input back to the paged view.
    pub(super) fn blur_log_input(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let focused = [
            self.log_tools.include_input.as_ref(),
            self.log_tools.exclude_input.as_ref(),
        ]
        .into_iter()
        .flatten()
        .any(|input| input.read(cx).focus_handle(cx).is_focused(window));
        if focused {
            window.focus(&self.focus, cx);
        }
        focused
    }

    /// Toggles one severity level chip and refreshes the filtered view.
    pub(super) fn toggle_log_level(&mut self, level: LogLevel, cx: &mut Context<Self>) {
        self.log_tools.levels ^= level.bit();
        self.rebuild_log_filter(cx);
    }

    /// Toggles the inter-line timestamp delta column on visible log rows.
    pub(super) fn toggle_log_deltas(&mut self, cx: &mut Context<Self>) {
        self.log_tools.show_deltas = !self.log_tools.show_deltas;
        cx.notify();
    }

    /// Toggles structured JSONL column rendering on visible log rows.
    pub(super) fn toggle_jsonl_columns(&mut self, cx: &mut Context<Self>) {
        self.log_tools.jsonl_columns = !self.log_tools.jsonl_columns;
        cx.notify();
    }

    /// Resets all level chips and clears include/exclude regex filters.
    pub(super) fn clear_log_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.log_tools.levels = LogLevel::ALL_MASK;
        if let Some(input) = self.log_tools.include_input.clone() {
            input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        if let Some(input) = self.log_tools.exclude_input.clone() {
            input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        self.rebuild_log_filter(cx);
        window.focus(&self.focus, cx);
    }

    /// Recompiles the streaming filter from current chips and regex inputs.
    pub(super) fn rebuild_log_filter(&mut self, cx: &mut Context<Self>) {
        let include = self
            .log_tools
            .include_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        let exclude = self
            .log_tools
            .exclude_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        match LogFilter::compile(self.log_tools.levels, &include, &exclude) {
            Ok(compiled) => {
                if self.log_tools.saved_top.is_none() && compiled.is_some() {
                    self.log_tools.saved_top = Some(self.top);
                }
                self.log_tools.error = None;
                self.log_tools.filter = compiled.map(Arc::new);
                self.log_tools.rev += 1;
                self.restart_filter_count(cx);
                let target = if self.is_following() {
                    Move::End
                } else if self.log_tools.is_filtered() {
                    Move::Offset(self.log_tools.saved_top.unwrap_or(self.top))
                } else {
                    Move::Offset(self.log_tools.saved_top.take().unwrap_or(self.top))
                };
                self.queue_move(target, cx);
            }
            Err(error) => {
                self.log_tools.error = Some(pattern_error_text(error));
                cx.notify();
            }
        }
    }

    /// Restarts the background streaming match counter whenever the active filter or file changes.
    pub(super) fn restart_filter_count(&mut self, cx: &mut Context<Self>) {
        self.log_tools.count_job = None;
        self.log_tools.count = None;
        if let Some(filter) = self.log_tools.active_filter() {
            self.log_tools.count_job = Some(start_filter_count(self.reopen.clone(), filter, cx));
        }
    }

    /// Receives progress or completion from the background match counter.
    fn filter_count_message(&mut self, message: FilterCountMessage, cx: &mut Context<Self>) {
        match message {
            FilterCountMessage::Progress(matched) => {
                self.log_tools.count = Some(FilterCount {
                    matched,
                    done: false,
                });
            }
            FilterCountMessage::Done(Ok(Some(matched))) => {
                self.log_tools.count_job = None;
                self.log_tools.count = Some(FilterCount {
                    matched,
                    done: true,
                });
            }
            FilterCountMessage::Done(_) => {
                self.log_tools.count_job = None;
            }
        }
        cx.notify();
    }

    /// Builds the `Δt` and `JSONL` view-mode toggle buttons for the log bar.
    fn log_mode_buttons(&self, cx: &mut Context<Self>) -> [Button; 2] {
        let variant = |on| {
            if on {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Ghost
            }
        };
        [
            Button::new("log-delta-toggle", tr("log-tools-delta"))
                .variant(variant(self.log_tools.show_deltas))
                .tooltip(tr("log-tools-delta-tooltip"))
                .on_click(cx.listener(|view, _, _, cx| view.toggle_log_deltas(cx))),
            Button::new("log-jsonl-toggle", tr("log-tools-jsonl"))
                .variant(variant(self.log_tools.jsonl_columns))
                .tooltip(tr("log-tools-jsonl-tooltip"))
                .on_click(cx.listener(|view, _, _, cx| view.toggle_jsonl_columns(cx))),
        ]
    }

    /// Builds a compact labelled regex input box for include or exclude filtering.
    fn filter_input_box(
        id: &'static str,
        label_key: &'static str,
        input: &Entity<TextFieldState>,
    ) -> Div {
        div()
            .w(px(FILTER_INPUT_WIDTH))
            .min_w(px(FILTER_INPUT_MIN))
            .child(TextField::new(id, input, tr(label_key)))
    }

    /// Builds the secondary Log tools bar below the header when open in Text mode.
    pub(super) fn log_bar(
        &self,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<ObservedElement<Stateful<Div>>> {
        if self.kind != PagedKind::Text || !self.log_tools.open {
            return None;
        }
        let chips = LogLevel::ALL.into_iter().map(|level| {
            let is_on = self.log_tools.levels & level.bit() != 0;
            level_chip(
                t,
                level,
                is_on,
                cx.listener(move |view, _, _, cx| view.toggle_log_level(level, cx)),
            )
        });
        let has_active = self.log_tools.is_filtered() || self.log_tools.error.is_some();
        let row = div()
            .id("paged-log-bar")
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.spacing.sm)
            .px(t.spacing.xl)
            .py(t.spacing.xs)
            .border_b_1()
            .border_color(t.colors.line)
            .bg(t.colors.rail)
            .children(chips)
            .children(self.log_mode_buttons(cx))
            .when_some(self.log_tools.include_input.as_ref(), |row, input| {
                row.child(Self::filter_input_box(
                    "log-include-input",
                    "log-tools-include-label",
                    input,
                ))
            })
            .when_some(self.log_tools.exclude_input.as_ref(), |row, input| {
                row.child(Self::filter_input_box(
                    "log-exclude-input",
                    "log-tools-exclude-label",
                    input,
                ))
            })
            .when_some(self.log_tools.count, |row, count| {
                row.child(status_badge(
                    t,
                    "log-filter-count",
                    Role::Status,
                    t.colors.muted,
                    count_status_text(count),
                ))
            })
            .when_some(self.log_tools.error.clone(), |row, error| {
                row.child(status_badge(
                    t,
                    "log-filter-error",
                    Role::Alert,
                    t.colors.mark,
                    error,
                ))
            })
            .when(has_active, |row| {
                row.child(
                    Button::new("log-filter-clear", tr("log-tools-clear"))
                        .variant(ButtonVariant::Ghost)
                        .on_click(
                            cx.listener(|view, _, window, cx| view.clear_log_filter(window, cx)),
                        ),
                )
            });
        Some(row)
    }
}

/// Builds a compact status or alert text badge inside the log bar.
fn status_badge(
    t: &Theme,
    id: &'static str,
    role: Role,
    color: Hsla,
    text: SharedString,
) -> ObservedElement<Stateful<Div>> {
    div()
        .id(id)
        .role(role)
        .aria_label(text.clone())
        .test_support()
        .flex_none()
        .text_size(t.typography.small)
        .text_color(color)
        .child(text)
}
