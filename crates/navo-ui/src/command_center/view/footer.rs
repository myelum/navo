use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Selectable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, WeakEntity, div, px,
};
use navo_l10n::{t, tr};

use super::super::Mode;
use super::super::query::{Query, Scope};
use super::super::results::Row;
use super::super::source::{Group, Hit, Target};
use super::{CommandCenter, CommandCenterEvent};
use crate::commands::{ArgKind, Keymap};
use crate::primitives::{Button as ActionButton, ButtonVariant, IconName, Kbd, icon};
use crate::tokens::Theme;

const HEIGHT: f32 = 30.;
const EMPTY_BADGE: f32 = 40.;
const SEPARATOR: &str = " · ";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hint {
    pub keys: &'static str,
    pub command: &'static str,
    pub label: &'static str,
}

const fn hint(keys: &'static str, command: &'static str, label: &'static str) -> Hint {
    Hint {
        keys,
        command,
        label,
    }
}

const RUN_COMMAND: &str = "command_center.run";
const NEXT_COMMAND: &str = "command_center.next_group";
pub(super) const BACK_COMMAND: &str = "command_center.back";
pub(super) const FIND_CONTENT_COMMAND: &str = "command_center.find_content";

const RUN: Hint = hint("enter", RUN_COMMAND, "command-center-key-run");
const CHOOSE: Hint = hint("enter", RUN_COMMAND, "command-center-key-choose");
const OPEN: Hint = hint("enter", RUN_COMMAND, "command-center-key-open");
const GO: Hint = hint("enter", RUN_COMMAND, "command-center-key-go");
const SHOW_ALL: Hint = hint("enter", RUN_COMMAND, "command-center-key-show-all");
const REVEAL: Hint = hint(
    "shift-enter",
    "command_center.reveal",
    "command-center-key-reveal",
);
const OTHER_PANE: Hint = hint(
    "ctrl-enter",
    "command_center.other_pane",
    "command-center-key-other-pane",
);
const NEW_TAB: Hint = hint(
    "alt-enter",
    "command_center.run_in_new_tab",
    "command-center-key-new-tab",
);
const NEXT_GROUP: Hint = hint("ctrl-down", NEXT_COMMAND, "command-center-key-next-group");
const MODE: Hint = hint("tab", "command_center.next_mode", "command-center-key-mode");
const ARG_COMPLETE: Hint = hint(
    "tab",
    "command_center.next_mode",
    "command-center-key-complete",
);
const CLOSE: Hint = hint("escape", BACK_COMMAND, "command-center-key-close");
const BACK: Hint = hint("escape", BACK_COMMAND, "command-center-key-back");

const HINTED: [&str; 8] = [
    RUN_COMMAND,
    "command_center.run_in_new_tab",
    NEXT_COMMAND,
    "command_center.next_mode",
    BACK_COMMAND,
    "command_center.reveal",
    "command_center.other_pane",
    FIND_CONTENT_COMMAND,
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HintKeys(Rc<[(&'static str, SharedString)]>);

impl HintKeys {
    #[must_use]
    pub fn of(keymap: &Keymap) -> Self {
        let keys = HINTED
            .iter()
            .filter_map(|command| {
                let key = keymap.keys_of(command).next()?;
                Some((*command, SharedString::from(key.to_owned())))
            })
            .collect();
        Self(keys)
    }

    #[must_use]
    pub fn key(&self, command: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(name, _)| *name == command)
            .map(|(_, key)| key.as_ref())
    }
}

pub(crate) fn hints(row: Option<&Row>, argument: Option<ArgKind>) -> Vec<Hint> {
    let mut hints = match (argument, row) {
        (Some(ArgKind::Text), _) => vec![RUN, BACK],
        (Some(ArgKind::Path), _) => vec![GO, ARG_COMPLETE, BACK],
        (None, Some(Row::ShowAll { .. })) => vec![SHOW_ALL, NEXT_GROUP],
        (None, Some(Row::TopHit(hit) | Row::Hit(hit))) => hit_hints(hit),
        (None, _) => vec![CLOSE],
    };
    if argument.is_none() {
        hints.push(MODE);
    }
    hints
}

fn hit_hints(hit: &Hit) -> Vec<Hint> {
    match hit.target {
        Target::Content { .. } | Target::Open { .. } | Target::GoTo(_) => {
            vec![OPEN, REVEAL, OTHER_PANE, NEW_TAB]
        }
        Target::ShowAll(_) => vec![SHOW_ALL, NEXT_GROUP],
        Target::Arg(..) => vec![CHOOSE, NEXT_GROUP, CLOSE],
        Target::Action(_) | Target::Core(_) | Target::User(_) => vec![RUN, NEXT_GROUP, CLOSE],
    }
}

pub(crate) fn result_count(rows: &[Row]) -> usize {
    let top_group = rows.iter().find_map(|row| match row {
        Row::TopHit(hit) => Some(hit.group),
        _ => None,
    });
    let shown = |group: Group| {
        rows.iter()
            .filter(|row| matches!(row, Row::Hit(hit) if hit.group == group))
            .count()
            + usize::from(top_group == Some(group))
    };
    rows.iter()
        .map(|row| match row {
            Row::TopHit(_) | Row::Hit(_) => 1,
            Row::ShowAll { group, total } => total.saturating_sub(shown(*group)),
            Row::Header(_) | Row::Hint => 0,
        })
        .sum()
}

pub(super) fn empty_parts(query: &str, is_path: bool) -> (String, String) {
    let parsed = Query::parse(query);
    let (id, term) = match (is_path || parsed.path.is_some(), parsed.scope) {
        (true, _) => ("command-center-none-path", query),
        (false, Scope::Mixed) => ("command-center-none-mixed", query),
        (false, Scope::Commands) => ("command-center-none-commands", &query[1..]),
        (false, Scope::Files) => ("command-center-none-files", &query[1..]),
    };
    (tr(id), term.trim().to_owned())
}

pub(super) struct EmptyState<'a> {
    pub theme: &'a Theme,
    pub query: &'a str,
    pub is_path: bool,
    pub can_search_content: bool,
    pub content_key: Option<&'a str>,
    pub view: WeakEntity<CommandCenter>,
}

fn empty_actions(state: &EmptyState<'_>) -> Div {
    let t = state.theme;
    let (clear_view, content_view) = (state.view.clone(), state.view.clone());
    let clear_btn = ActionButton::new(
        "command-center-empty-clear",
        tr("command-center-empty-clear"),
    )
    .variant(ButtonVariant::Secondary)
    .on_click(move |_, window, cx| {
        let _ = clear_view.update(cx, |center, cx| center.clear_query(window, cx));
    });
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap(t.spacing.md)
        .mt(t.spacing.xs)
        .child(clear_btn)
        .when(state.can_search_content, |row| {
            let content_btn = ActionButton::new(
                "command-center-empty-content",
                tr("command-center-empty-search-files"),
            )
            .variant(ButtonVariant::Primary)
            .on_click(move |_, _, cx| {
                let _ = content_view.update(cx, |_, cx| {
                    cx.emit(CommandCenterEvent::ModeChanged(Mode::Content));
                });
            });
            let key = state
                .content_key
                .and_then(|key| Kbd::new("command-center-empty-content-key", key))
                .map(Kbd::keycap);
            row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.spacing.xs)
                    .child(content_btn)
                    .children(key),
            )
        })
}

pub(super) fn empty_message(state: &EmptyState<'_>) -> impl IntoElement {
    let t = state.theme;
    let (lead, term) = empty_parts(state.query, state.is_path);
    let badge = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(EMPTY_BADGE))
        .rounded(t.radii.full)
        .border_1()
        .border_color(t.colors.line)
        .bg(t.surfaces.field)
        .child(icon(IconName::Search, t.spacing.icon, t.colors.muted));
    let heading = div()
        .id("command-center-empty-title")
        .role(Role::Heading)
        .aria_label(tr("command-center-empty-title"))
        .test_support()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap(t.spacing.xs)
        .text_size(t.typography.body)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.text)
        .child(tr("command-center-empty-title"))
        .when(!term.is_empty(), |title| {
            title.child(
                div()
                    .font_family(t.typography.mono_font.clone())
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.colors.accent_text)
                    .child(format!("“{term}”")),
            )
        });
    div()
        .id("command-center-empty")
        .role(Role::Status)
        .aria_label(format!("{lead} {term}."))
        .test_support()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(t.spacing.md)
        .px(t.spacing.xxl)
        .py(t.spacing.xxl)
        .border_t_1()
        .border_color(t.colors.line)
        .child(badge)
        .child(heading)
        .child(
            div()
                .text_size(t.typography.small)
                .text_color(t.colors.muted)
                .child(format!("{lead} {term}.")),
        )
        .child(empty_actions(state))
}

pub(super) struct FooterLook<'a> {
    pub theme: &'a Theme,
    pub note: Option<SharedString>,
    pub index_note: Option<SharedString>,
    pub error: Option<SharedString>,
    pub count: Option<usize>,
    pub hints: Option<(Vec<Hint>, &'a HintKeys)>,
}

fn status(t: &Theme, look: &FooterLook) -> Option<Div> {
    if let Some(error) = look.error.clone() {
        let line = div()
            .id("command-center-error")
            .role(Role::Alert)
            .aria_label(error.clone())
            .test_support()
            .min_w_0()
            .truncate()
            .text_color(t.colors.mark)
            .child(error);
        return Some(div().min_w_0().child(line));
    }
    let (text, badge) = match (look.note.clone(), look.index_note.clone(), look.count) {
        (Some(note), _, _) => (note, Some(IconName::Loader)),
        (None, Some(calm), Some(count)) => (
            format!(
                "{}{SEPARATOR}{calm}",
                t!("command-center-results", count = count)
            )
            .into(),
            Some(IconName::Info),
        ),
        (None, Some(calm), None) => (calm, Some(IconName::Info)),
        (None, None, Some(count)) => (t!("command-center-results", count = count).into(), None),
        (None, None, None) => return None,
    };
    let line = div()
        .id("command-center-note")
        .role(Role::Status)
        .aria_label(text.clone())
        .test_support()
        .flex()
        .items_center()
        .gap(t.spacing.sm)
        .min_w_0()
        .when_some(badge, |line, badge| {
            line.child(icon(badge, t.spacing.icon, t.colors.muted))
        })
        .child(div().min_w_0().truncate().child(text));
    Some(div().min_w_0().child(line))
}

fn key_hints(t: &Theme, hints: &[Hint], keys: &HintKeys) -> impl IntoElement {
    let caps: Vec<_> = hints
        .iter()
        .filter_map(|hint| Some((keys.key(hint.command)?, hint)))
        .enumerate()
        .map(|(index, (key, hint))| (Kbd::new(("command-center-hint-key", index), key), hint))
        .collect();
    let label = caps
        .iter()
        .map(|(key, hint)| {
            let key = key.as_ref().map(Kbd::text).unwrap_or_default();
            format!("{key} {}", tr(hint.label))
        })
        .collect::<Vec<_>>()
        .join(SEPARATOR);
    div()
        .id("command-center-hints")
        .role(Role::Group)
        .aria_label(label)
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.xl)
        .ml_auto()
        .children(caps.into_iter().map(|(key, hint)| {
            div()
                .flex()
                .items_center()
                .gap(t.spacing.xs)
                .children(key)
                .child(tr(hint.label))
        }))
}

pub(super) fn render(look: &FooterLook) -> Div {
    let t = look.theme;
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(t.spacing.xl)
        .h(px(HEIGHT))
        .px(t.spacing.xl)
        .border_t_1()
        .border_color(t.colors.line)
        .bg(t.colors.rail)
        .text_size(t.typography.tiny)
        .text_color(t.colors.muted)
        .whitespace_nowrap()
        .children(status(t, look))
        .when_some(look.hints.as_ref(), |footer, (hints, keys)| {
            footer.child(key_hints(t, hints, keys))
        })
}

impl CommandCenter {
    pub(super) fn mode_row(&self, t: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        if self.props.argument.is_some() {
            return None;
        }
        let current = self.mode(cx);
        Some(
            div()
                .flex()
                .items_center()
                .gap(t.spacing.xs)
                .px(t.spacing.md)
                .pb(t.spacing.xs)
                .children(Mode::ALL.into_iter().enumerate().map(|(index, mode)| {
                    Button::new(("command-center-mode", index))
                        .label(tr(mode.label()))
                        .ghost()
                        .small()
                        .selected(mode == current)
                        .toggled(mode == current)
                        .text_size(t.typography.small)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(CommandCenterEvent::ModeChanged(mode));
                        }))
                })),
        )
    }
}

pub(super) fn mode_empty(t: &Theme, mode: Mode) -> impl IntoElement {
    let label = tr(if mode == Mode::Content {
        "command-center-empty-content"
    } else {
        "command-center-empty-collections"
    });
    div()
        .id("command-center-empty")
        .role(Role::Status)
        .aria_label(label.clone())
        .test_support()
        .px(t.spacing.md)
        .py(t.spacing.xl)
        .border_t_1()
        .border_color(t.colors.line)
        .text_color(t.colors.muted)
        .child(label)
}

pub(super) fn content_footer(
    t: &Theme,
    error: Option<SharedString>,
    keys: Option<&HintKeys>,
) -> impl IntoElement {
    let key = |command: &str| {
        let key = Kbd::new("command-center-content-footer-key", keys?.key(command)?)?;
        Some(key.text())
    };
    let text = [
        key(RUN_COMMAND).map(|key| t!("command-center-content-footer-open", key = key)),
        key("command_center.other_pane")
            .map(|key| t!("command-center-content-footer-pane", key = key)),
        Some(tr("command-center-content-footer-flags")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(SEPARATOR);
    div()
        .id("command-center-content-footer")
        .role(Role::Group)
        .aria_label(text.clone())
        .test_support()
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(t.spacing.sm)
        .min_h(px(HEIGHT))
        .px(t.spacing.md)
        .border_t_1()
        .border_color(t.colors.line)
        .text_size(t.typography.tiny)
        .text_color(t.colors.muted)
        .when_some(error, |footer, error| {
            footer.child(div().text_color(t.colors.mark).child(error))
        })
        .child(text)
}
