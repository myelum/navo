//! Empty, bad-token, unreachable-folder, skipped-files, and memory notice states for FindWindow.

use gpui_kit::base::{ObservedElement, TestSupportExt};
use gpui_kit::{Role, Stateful};
use navo_core::find::{FindQuery, TokenKind};
use navo_fs::find::search_root;
use navo_l10n::t;

use super::FindWindow;
use crate::command_center::content_source::token_message;
use crate::find_results::book::{FindTab, Notice, UnreachableRoot};
use crate::find_results::rows::LinesShown;
use crate::prelude::*;
use crate::primitives::{Button, ButtonVariant, IconName, icon};
use crate::tokens::{self, Theme};

/// Maximum unreachable roots listed inline inside the banner before truncating.
const MAX_UNREACHABLE_SHOWN: usize = 4;

/// One-key remediation offered on the empty state.
enum EmptyFix {
    RemoveFilter { index: usize, label: String },
    ShowLines,
    EditQuery,
}

impl FindWindow {
    /// Renders non-empty state notices stacked above the results list so results stay visible.
    pub(super) fn state_notices(&self, cx: &Context<Self>) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let book = self.book().read(cx);
        let Some(tab) = book.active() else {
            return div().flex_none();
        };

        let mut stack = div().flex().flex_col().flex_none().w_full();
        if let Some(banner) = self.bad_token_banner(tab, &t, cx) {
            stack = stack.child(banner);
        }
        if let Some(banner) = self.unreachable_banner(tab, &t, cx) {
            stack = stack.child(banner);
        }
        if let Some(banner) = self.skipped_banner(tab, &t, cx) {
            stack = stack.child(banner);
        }
        if let Some(banner) = memory_notice_banner(tab.notice, &t) {
            stack = stack.child(banner);
        }
        if let Some(notice) = &self.pane_tab_notice {
            stack = stack.child(notice_frame(
                "find-state-pane-tab-notice",
                Role::Status,
                notice.as_ref(),
                t.colors.warn,
                &t,
            ));
        }
        if let Some(notice) = &self.op_notice {
            stack = stack.child(notice_frame(
                "find-state-op-notice",
                Role::Status,
                notice.as_ref(),
                t.colors.warn,
                &t,
            ));
        }
        if let Some(notice) = &self.keep_notice {
            let (role, glyph, accent) = if notice.is_error {
                (Role::Alert, IconName::TriangleAlert, t.find.bad)
            } else {
                (Role::Status, IconName::CircleCheck, t.colors.accent)
            };
            stack = stack.child(notice_frame_with_icon(
                "find-state-keep-notice",
                role,
                notice.text.as_ref(),
                glyph,
                accent,
                &t,
            ));
        }
        stack
    }

    /// Renders either the centered empty state (idle with 0 rows) or the virtualized hit list.
    pub(super) fn results_body(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let is_empty_idle = self
            .book()
            .read(cx)
            .active()
            .is_some_and(|tab| tab.rows.is_empty() && !tab.is_running());
        if is_empty_idle {
            return self.empty_state(cx);
        }
        self.results_list(window, cx)
    }

    /// Drops unreachable `in:` roots from the active tab's query and re-runs the remaining roots.
    fn search_remaining_roots(&mut self, cx: &mut Context<Self>) {
        let can_search = self
            .book()
            .read(cx)
            .active()
            .is_some_and(has_reachable_roots);
        if !can_search {
            return;
        }
        let walk = self.walk(cx);
        self.book().update(cx, |book, cx| {
            let Some(tab) = book.active_mut() else {
                return;
            };
            if !has_reachable_roots(tab) {
                return;
            }
            let mut next = tab.query.clone();
            next.within
                .retain(|within| !is_unreachable_within(within, &tab.base, &tab.unreachable));
            tab.text = next.to_text();
            tab.start(walk);
            cx.notify();
        });
    }

    /// Toggles the inline skipped-files detail panel for the active tab.
    fn toggle_show_skipped(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.book().read(cx).active().map(|tab| tab.id) else {
            return;
        };
        if !self.show_skipped.remove(&id) {
            self.show_skipped.insert(id);
        }
        cx.notify();
    }

    fn bad_token_banner(&self, tab: &FindTab, t: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let message = first_bad_message(tab)?;
        let action = Button::new("find-state-edit-query", t!("find-state-edit-query"))
            .variant(ButtonVariant::Secondary)
            .on_click(cx.listener(|view, _, window, cx| view.start_edit(window, cx)));
        Some(
            notice_frame("find-state-bad-token", Role::Alert, &message, t.find.bad, t)
                .child(action)
                .into_any_element(),
        )
    }

    fn unreachable_banner(
        &self,
        tab: &FindTab,
        t: &Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if tab.unreachable.is_empty() {
            return None;
        }
        let count = tab.unreachable.len();
        let heading = t!("find-state-unreachable-title", count = count);
        let paths = format_unreachable_list(&tab.unreachable);
        let summary = t!(
            "find-state-unreachable-summary",
            heading = heading.as_str(),
            paths = paths.as_str()
        );
        let mut frame = notice_frame(
            "find-state-unreachable",
            Role::Alert,
            &summary,
            t.colors.warn,
            t,
        );
        if has_reachable_roots(tab) {
            let action = Button::new("find-state-search-rest", t!("find-state-search-rest"))
                .variant(ButtonVariant::Primary)
                .on_click(cx.listener(|view, _, _, cx| view.search_remaining_roots(cx)));
            frame = frame.child(action);
        }
        Some(frame.into_any_element())
    }

    fn skipped_banner(&self, tab: &FindTab, t: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        if tab.progress.skipped == 0 {
            return None;
        }
        let expanded = self.show_skipped.contains(&tab.id);
        let count_text = t!("find-state-skipped-count", count = tab.progress.skipped);
        let btn_label = if expanded {
            t!("find-state-hide-skipped")
        } else {
            t!("find-state-show-skipped")
        };
        let action = Button::new("find-state-show-skipped", btn_label)
            .variant(ButtonVariant::Ghost)
            .on_click(cx.listener(|view, _, _, cx| view.toggle_show_skipped(cx)));

        let header = notice_frame(
            "find-state-skipped",
            Role::Status,
            &count_text,
            t.colors.warn,
            t,
        )
        .child(action);

        let wrapper = div()
            .flex()
            .flex_col()
            .w_full()
            .child(header)
            .when(expanded, |el| el.child(skipped_details(tab, t)));
        Some(wrapper.into_any_element())
    }

    fn empty_state(&self, cx: &Context<Self>) -> AnyElement {
        let t = tokens::current(cx);
        let title = t!("find-state-empty-title");
        let fix = self
            .book()
            .read(cx)
            .active()
            .map(pick_empty_fix)
            .unwrap_or(EmptyFix::EditQuery);

        div()
            .id("find-state-empty")
            .role(Role::Status)
            .aria_label(title.clone())
            .test_support()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(t.spacing.sm)
            .p(t.spacing.lg)
            .bg(t.colors.background)
            .child(
                div()
                    .text_size(t.typography.body)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.muted)
                    .child(title),
            )
            .child(self.empty_fix_button(fix, cx))
            .into_any_element()
    }

    fn empty_fix_button(&self, fix: EmptyFix, cx: &Context<Self>) -> Button {
        match fix {
            EmptyFix::RemoveFilter { index, label } => Button::new(
                "find-state-empty-fix",
                t!("find-state-empty-remove-filter", token = label.as_str()),
            )
            .variant(ButtonVariant::Secondary)
            .on_click(cx.listener(move |view, _, _, cx| view.remove_token(index, cx))),
            EmptyFix::ShowLines => {
                Button::new("find-state-empty-fix", t!("find-state-empty-show-lines"))
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|view, _, _, cx| view.toggle_lines(cx)))
            }
            EmptyFix::EditQuery => Button::new("find-state-empty-fix", t!("find-state-empty-edit"))
                .variant(ButtonVariant::Secondary)
                .on_click(cx.listener(|view, _, window, cx| view.start_edit(window, cx))),
        }
    }
}

fn memory_notice_banner(notice: Option<Notice>, t: &Theme) -> Option<AnyElement> {
    let (id, text) = match notice? {
        Notice::Trimmed => ("find-state-trimmed", t!("find-state-trimmed")),
        Notice::LinesStopped => ("find-state-lines-stopped", t!("find-state-lines-stopped")),
        Notice::OffsetsFull => ("find-state-offsets-full", t!("find-state-offsets-full")),
    };
    Some(notice_frame(id, Role::Status, &text, t.colors.muted, t).into_any_element())
}

fn notice_frame(
    id: &'static str,
    role: Role,
    message: &str,
    accent: Hsla,
    t: &Theme,
) -> ObservedElement<Stateful<Div>> {
    notice_frame_with_icon(id, role, message, IconName::TriangleAlert, accent, t)
}

fn notice_frame_with_icon(
    id: &'static str,
    role: Role,
    message: &str,
    glyph: IconName,
    accent: Hsla,
    t: &Theme,
) -> ObservedElement<Stateful<Div>> {
    div()
        .id(id)
        .role(role)
        .aria_label(message.to_owned())
        .test_support()
        .w_full()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(t.spacing.sm)
        .px(t.spacing.sm)
        .py(t.spacing.xs)
        .bg(t.colors.surface)
        .border_b_1()
        .border_color(t.colors.line)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(t.spacing.xs)
                .child(icon(glyph, t.spacing.icon, accent))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(t.typography.tiny)
                        .text_color(t.colors.text)
                        .child(message.to_owned()),
                ),
        )
}

fn skipped_details(tab: &FindTab, t: &Theme) -> impl IntoElement + use<> {
    let names: Vec<String> = tab
        .store
        .skipped_sample()
        .iter()
        .filter_map(|&id| {
            if tab.is_multi_root()
                && let Some(location) = tab.file_location(id)
            {
                return Some(location.as_str().to_owned());
            }
            let file = tab.store.file(id)?;
            Some(if file.folder.is_empty() {
                file.name.to_owned()
            } else {
                format!("{}/{}", file.folder, file.name)
            })
        })
        .collect();
    let sep = t!("find-list-separator");
    let body = if names.is_empty() {
        t!("find-state-skipped-summary")
    } else {
        names.join(&sep)
    };

    div()
        .id("find-state-skipped-list")
        .role(Role::Status)
        .aria_label(body.clone())
        .test_support()
        .w_full()
        .px(t.spacing.lg)
        .py(t.spacing.xs)
        .bg(t.colors.rail)
        .border_b_1()
        .border_color(t.colors.line)
        .text_size(t.typography.tiny)
        .text_color(t.colors.muted)
        .child(body)
}

fn first_bad_message(tab: &FindTab) -> Option<String> {
    if let Some(error) = tab
        .query
        .tokens
        .iter()
        .find_map(|token| token.message.as_ref())
    {
        return Some(token_message(error).to_string());
    }
    tab.error.clone()
}

fn format_unreachable_list(roots: &[UnreachableRoot]) -> String {
    let shown: Vec<&str> = roots
        .iter()
        .take(MAX_UNREACHABLE_SHOWN)
        .map(UnreachableRoot::label)
        .collect();
    shown.join(&t!("find-list-separator"))
}

fn has_reachable_roots(tab: &FindTab) -> bool {
    !tab.query.within.is_empty()
        && tab
            .query
            .within
            .iter()
            .any(|within| !is_unreachable_within(within, &tab.base, &tab.unreachable))
}

fn is_unreachable_within(
    within: &str,
    base: &navo_core::Location,
    unreachable: &[UnreachableRoot],
) -> bool {
    let resolved = search_root(base, Some(within)).ok();
    unreachable.iter().any(|item| match item {
        UnreachableRoot::Unresolved { within: raw, .. } => raw == within,
        UnreachableRoot::WalkFailed { location, .. } => resolved.as_ref() == Some(location),
    })
}

fn pick_empty_fix(tab: &FindTab) -> EmptyFix {
    if let Some((index, label)) = last_active_filter(&tab.text, &tab.query) {
        return EmptyFix::RemoveFilter { index, label };
    }
    if tab.mode.lines == LinesShown::Off {
        return EmptyFix::ShowLines;
    }
    EmptyFix::EditQuery
}

fn last_active_filter(text: &str, query: &FindQuery) -> Option<(usize, String)> {
    query
        .tokens
        .iter()
        .enumerate()
        .rev()
        .find(|(_, token)| token.kind != TokenKind::Text && token.message.is_none())
        .and_then(|(index, token)| text.get(token.span.clone()).map(|s| (index, s.to_owned())))
}
