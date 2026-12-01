//! Scrollback find state, cached regex/literal search over the full ring, visible match
//! projection, and floating find bar on [`crate::primitives::TextField`] (NV13i).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::{Focusable, KeyDownEvent, MouseButton, Role, Subscription};
use regex::RegexBuilder;

use super::grid::GridFindHighlight;
use super::session::TerminalSession;
use crate::prelude::*;
use crate::primitives::{IconButton, IconName, TextField, TextFieldState, Tooltip, icon};
use crate::tokens::{self, Theme};

/// Upper bound on retained match spans so pathological regexes (`"."`) never exhaust memory.
const MAX_FIND_MATCHES: usize = 50_000;
/// Compiled regex DFA size cap (2 MiB) to keep regex compilation strictly bounded.
const REGEX_SIZE_LIMIT: usize = 2 * 1024 * 1024;
const BAR_HEIGHT: f32 = 34.0;
const FIELD_WIDTH: f32 = 180.0;
const FIELD_COMPACT_WIDTH: f32 = 112.0;
const TOGGLE_SIZE: f32 = 24.0;
const ICON_SIZE: f32 = 14.0;

pub(crate) type FindCallback = Rc<dyn Fn(&mut Window, &mut App)>;
pub(crate) type FindKeyHandler = Rc<dyn Fn(&KeyDownEvent, &mut Window, &mut App)>;

/// One scrollback find match anchored to an absolute grid line and column range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindMatch {
    pub abs_line: usize,
    pub start_col: usize,
    pub end_col: usize,
}

#[derive(Clone, PartialEq, Eq)]
struct FindCacheKey {
    session_id: u64,
    grid_revision: u64,
    query: String,
    match_case: bool,
    use_regex: bool,
}

/// Cached scrollback find controller owned by [`super::TerminalDrawer`].
#[derive(Default)]
pub(crate) struct FindState {
    open: bool,
    input: Option<Entity<TextFieldState>>,
    _input_sub: Option<Subscription>,
    query: String,
    match_case: bool,
    use_regex: bool,
    matches: Vec<FindMatch>,
    match_lines: Vec<usize>,
    active: Option<usize>,
    error: Option<SharedString>,
    cache_key: Option<FindCacheKey>,
}

impl FindState {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn input(&self) -> Option<&Entity<TextFieldState>> {
        self.input.as_ref()
    }

    pub(crate) fn set_input(&mut self, input: Entity<TextFieldState>, sub: Subscription) {
        self.input = Some(input);
        self._input_sub = Some(sub);
    }

    pub(crate) fn is_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.open
            && self
                .input
                .as_ref()
                .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    pub(crate) fn open(&mut self) {
        self.open = true;
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.matches.clear();
        self.match_lines.clear();
        self.active = None;
        self.error = None;
        self.cache_key = None;
    }

    pub(crate) fn set_query(&mut self, query: String) -> bool {
        if self.query == query {
            return false;
        }
        self.query = query;
        self.active = None;
        self.cache_key = None;
        true
    }

    pub(crate) fn toggle_case(&mut self) {
        self.match_case = !self.match_case;
        self.active = None;
        self.cache_key = None;
    }

    pub(crate) fn toggle_regex(&mut self) {
        self.use_regex = !self.use_regex;
        self.active = None;
        self.cache_key = None;
    }

    pub(crate) fn match_case(&self) -> bool {
        self.match_case
    }

    pub(crate) fn use_regex(&self) -> bool {
        self.use_regex
    }

    pub(crate) fn match_lines(&self) -> &[usize] {
        if self.open { &self.match_lines } else { &[] }
    }

    pub(crate) fn error(&self) -> Option<SharedString> {
        self.open.then(|| self.error.clone()).flatten()
    }

    /// Returns the localized match counter (`"1 of 2"`, `"No matches"`), or `None` when empty/error.
    pub(crate) fn count_text(&self) -> Option<SharedString> {
        if !self.open || self.query.is_empty() || self.error.is_some() {
            return None;
        }
        if self.matches.is_empty() {
            return Some(navo_l10n::tr("terminal-find-no-matches").into());
        }
        let current = self.active.unwrap_or(0).saturating_add(1);
        let total = self.matches.len();
        Some(navo_l10n::t!("terminal-find-count", current = current, total = total).into())
    }

    /// Recomputes matches only when `(session_id, grid_revision, query, match_case, use_regex)`
    /// changed; returns `true` when the active match line should be scrolled into view.
    pub(crate) fn sync(&mut self, session: &TerminalSession) -> Option<usize> {
        if !self.open {
            return None;
        }
        let key = FindCacheKey {
            session_id: session.id(),
            grid_revision: session.grid_revision(),
            query: self.query.clone(),
            match_case: self.match_case,
            use_regex: self.use_regex,
        };
        if self.cache_key.as_ref() == Some(&key) {
            return None;
        }
        self.cache_key = Some(key);
        self.matches.clear();
        self.match_lines.clear();
        self.error = None;
        if self.query.is_empty() {
            self.active = None;
            return None;
        }
        let pattern = if self.use_regex {
            self.query.clone()
        } else {
            regex::escape(&self.query)
        };
        let compiled = match RegexBuilder::new(&pattern)
            .case_insensitive(!self.match_case)
            .size_limit(REGEX_SIZE_LIMIT)
            .build()
        {
            Ok(re) => re,
            Err(_) => {
                self.active = None;
                self.error = Some(navo_l10n::tr("terminal-find-regex-error").into());
                return None;
            }
        };
        collect_matches(session, &compiled, &mut self.matches, &mut self.match_lines);
        if self.matches.is_empty() {
            self.active = None;
            return None;
        }
        let idx = self.active.map_or(0, |i| i.min(self.matches.len() - 1));
        self.active = Some(idx);
        Some(self.matches[idx].abs_line)
    }

    /// Steps to the next (`forward == true`) or previous match, wrapping around.
    pub(crate) fn step(&mut self, forward: bool) -> Option<usize> {
        let len = self.matches.len();
        if len == 0 {
            self.active = None;
            return None;
        }
        let next = match self.active {
            None => {
                if forward {
                    0
                } else {
                    len - 1
                }
            }
            Some(i) if forward => (i + 1) % len,
            Some(i) => (i + len - 1) % len,
        };
        self.active = Some(next);
        Some(self.matches[next].abs_line)
    }

    /// Projects only the find matches intersecting the visible viewport (`O(log M + visible)`).
    pub(crate) fn visible_highlights(
        &self,
        history_size: usize,
        display_offset: usize,
        screen_lines: usize,
    ) -> Vec<GridFindHighlight> {
        if !self.open || self.matches.is_empty() || screen_lines == 0 {
            return Vec::new();
        }
        let top_abs = history_size.saturating_sub(display_offset);
        let bottom_abs = top_abs.saturating_add(screen_lines);
        let first = self.matches.partition_point(|m| m.abs_line < top_abs);
        let mut out = Vec::new();
        for (offset, m) in self
            .matches
            .get(first..)
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            if m.abs_line >= bottom_abs {
                break;
            }
            let Ok(row) = u16::try_from(m.abs_line - top_abs) else {
                continue;
            };
            out.push(GridFindHighlight {
                row,
                start_col: m.start_col,
                end_col: m.end_col,
                current: self.active == Some(first + offset),
            });
        }
        out
    }
}

fn collect_matches(
    session: &TerminalSession,
    re: &regex::Regex,
    matches: &mut Vec<FindMatch>,
    match_lines: &mut Vec<usize>,
) {
    session.for_each_line(|abs_line, text, byte_to_col| {
        if matches.len() >= MAX_FIND_MATCHES {
            return;
        }
        let mut line_had_hit = false;
        for hit in re.find_iter(text) {
            if matches.len() >= MAX_FIND_MATCHES {
                break;
            }
            if hit.start() == hit.end() {
                continue;
            }
            let Some(&start_col) = byte_to_col.get(hit.start()) else {
                continue;
            };
            let Some(&end_col) = byte_to_col.get(hit.end()) else {
                continue;
            };
            if end_col > start_col {
                matches.push(FindMatch {
                    abs_line,
                    start_col,
                    end_col,
                });
                line_had_hit = true;
            }
        }
        if line_had_hit {
            match_lines.push(abs_line);
        }
    });
}

/// Visual model for rendering the floating terminal find bar.
pub(crate) struct FindBarModel {
    pub input: Entity<TextFieldState>,
    pub match_case: bool,
    pub use_regex: bool,
    pub count_text: Option<SharedString>,
    pub error: Option<SharedString>,
    pub has_matches: bool,
    pub is_compact: bool,
}

/// Interactive callbacks wired to the floating terminal find bar.
pub(crate) struct FindBarActions {
    pub on_toggle_case: FindCallback,
    pub on_toggle_regex: FindCallback,
    pub on_prev: FindCallback,
    pub on_next: FindCallback,
    pub on_close: FindCallback,
    pub on_capture_key: FindKeyHandler,
}

/// Renders the floating top-right find bar over the terminal grid.
pub(crate) fn render_find_bar(
    model: FindBarModel,
    actions: FindBarActions,
    cx: &App,
) -> AnyElement {
    let t = tokens::current(cx);
    let field_w = if model.is_compact {
        px(FIELD_COMPACT_WIDTH)
    } else {
        px(FIELD_WIDTH)
    };
    let on_capture = Rc::clone(&actions.on_capture_key);
    let status = render_find_status(model.error, model.count_text, t);
    let case_btn = find_toggle_button(
        FindToggleSpec {
            id: "terminal-find-case",
            glyph: "Aa",
            label: navo_l10n::tr("terminal-find-case").into(),
            tip: navo_l10n::tr("terminal-find-case-tip").into(),
            active: model.match_case,
        },
        actions.on_toggle_case,
        t,
    );
    let regex_btn = find_toggle_button(
        FindToggleSpec {
            id: "terminal-find-regex",
            glyph: ".*",
            label: navo_l10n::tr("terminal-find-regex").into(),
            tip: navo_l10n::tr("terminal-find-regex-tip").into(),
            active: model.use_regex,
        },
        actions.on_toggle_regex,
        t,
    );
    let nav = render_find_nav_buttons(
        model.has_matches,
        actions.on_prev,
        actions.on_next,
        actions.on_close,
    );

    div()
        .id("terminal-find-bar")
        .test_support()
        .aria_label(navo_l10n::tr("terminal-find-label"))
        .occlude()
        .flex()
        .items_center()
        .gap(t.spacing.xs)
        .h(px(BAR_HEIGHT))
        .pl(t.spacing.sm)
        .pr(t.spacing.xs)
        .rounded(t.radii.card)
        .bg(t.colors.surface)
        .border_1()
        .border_color(t.colors.line)
        .shadow(t.shadows.menu.clone())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .capture_key_down(move |event, window, cx| on_capture(event, window, cx))
        .child(icon(IconName::Search, px(ICON_SIZE), t.colors.muted))
        .child(div().w(field_w).child(TextField::new(
            "terminal-find-input",
            &model.input,
            navo_l10n::tr("terminal-find-label"),
        )))
        .child(case_btn)
        .child(regex_btn)
        .children(status)
        .children(nav)
        .into_any_element()
}

fn render_find_status(
    error: Option<SharedString>,
    count_text: Option<SharedString>,
    t: &Theme,
) -> Option<AnyElement> {
    if let Some(err) = error {
        return Some(
            div()
                .id("terminal-find-error")
                .role(Role::Status)
                .aria_label(err.clone())
                .test_support()
                .px(t.spacing.xs)
                .text_size(t.typography.small)
                .text_color(t.terminal.mark_fail)
                .child(err)
                .into_any_element(),
        );
    }
    count_text.map(|text| {
        div()
            .id("terminal-find-count")
            .role(Role::Status)
            .aria_label(text.clone())
            .test_support()
            .px(t.spacing.xs)
            .text_size(t.typography.small)
            .text_color(t.colors.muted)
            .child(text)
            .into_any_element()
    })
}

struct FindToggleSpec {
    id: &'static str,
    glyph: &'static str,
    label: SharedString,
    tip: SharedString,
    active: bool,
}

fn find_toggle_button(spec: FindToggleSpec, on_click: FindCallback, t: &Theme) -> AnyElement {
    let hover = t.colors.hover;
    let text_color = if spec.active {
        t.colors.accent_text
    } else {
        t.colors.muted
    };
    let tip = spec.tip;
    div()
        .id(spec.id)
        .role(Role::Button)
        .aria_label(spec.label)
        .aria_selected(spec.active)
        .test_support()
        .flex()
        .items_center()
        .justify_center()
        .w(px(TOGGLE_SIZE))
        .h(px(TOGGLE_SIZE))
        .rounded(t.radii.sm)
        .font_family(t.typography.mono_font.clone())
        .text_size(t.typography.small)
        .text_color(text_color)
        .cursor_pointer()
        .when(spec.active, |d| {
            d.bg(t.colors.selection)
                .border_1()
                .border_color(t.colors.accent)
        })
        .hover(move |style| style.bg(hover))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(spec.glyph)
        .into_any_element()
}

fn render_find_nav_buttons(
    has_matches: bool,
    on_prev: FindCallback,
    on_next: FindCallback,
    on_close: FindCallback,
) -> [AnyElement; 3] {
    let prev = IconButton::new(
        "terminal-find-prev",
        IconName::ArrowUp,
        navo_l10n::tr("terminal-find-prev-tip"),
    )
    .disabled(!has_matches)
    .on_click(move |_, window, cx| on_prev(window, cx))
    .into_any_element();
    let next = IconButton::new(
        "terminal-find-next",
        IconName::ArrowDown,
        navo_l10n::tr("terminal-find-next-tip"),
    )
    .disabled(!has_matches)
    .on_click(move |_, window, cx| on_next(window, cx))
    .into_any_element();
    let close = IconButton::new(
        "terminal-find-close",
        IconName::X,
        navo_l10n::tr("terminal-find-close-tip"),
    )
    .on_click(move |_, window, cx| on_close(window, cx))
    .into_any_element();
    [prev, next, close]
}
