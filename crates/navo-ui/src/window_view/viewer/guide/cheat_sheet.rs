//! Quick Start 3-step cards and structured Keyboard Cheat Sheet view for the User Guide.

use gpui_kit::Role;
use gpui_kit::base::TestSupportExt;
use navo_l10n::tr;

use crate::commands::shown;
use crate::prelude::*;
use crate::primitives::{IconName, Kbd, icon};
use crate::tokens::Theme;

/// One Quick Start onboarding card shown at the top of the guide reading view.
pub(super) struct QuickStartCard {
    pub num: &'static str,
    pub icon: IconName,
    pub title_key: &'static str,
    pub desc_key: &'static str,
    pub keys: &'static [&'static str],
}

/// One shortcut row inside a Keyboard Cheat Sheet group.
pub(super) struct CheatItem {
    pub action_key: &'static str,
    pub keys: &'static [&'static str],
}

/// One logical group of shortcuts rendered as a card in the Keyboard Cheat Sheet.
pub(super) struct CheatGroup {
    pub id: &'static str,
    pub title_key: &'static str,
    pub items: &'static [CheatItem],
}

pub(super) const QUICK_START_CARDS: [QuickStartCard; 3] = [
    QuickStartCard {
        num: "01",
        icon: IconName::Layers,
        title_key: "guide-qs-1-title",
        desc_key: "guide-qs-1-desc",
        keys: &["tab", "enter", "backspace"],
    },
    QuickStartCard {
        num: "02",
        icon: IconName::Check,
        title_key: "guide-qs-2-title",
        desc_key: "guide-qs-2-desc",
        keys: &["space", "f5", "f6", "ctrl-z"],
    },
    QuickStartCard {
        num: "03",
        icon: IconName::Search,
        title_key: "guide-qs-3-title",
        desc_key: "guide-qs-3-desc",
        keys: &["ctrl-k", "alt-f7"],
    },
];

pub(super) const CHEAT_GROUPS: [CheatGroup; 6] = [
    CheatGroup {
        id: "navigation",
        title_key: "guide-cheat-group-navigation",
        items: &[
            CheatItem {
                action_key: "guide-cheat-switch-pane",
                keys: &["tab"],
            },
            CheatItem {
                action_key: "guide-cheat-open-item",
                keys: &["enter"],
            },
            CheatItem {
                action_key: "guide-cheat-parent",
                keys: &["backspace"],
            },
            CheatItem {
                action_key: "guide-cheat-history",
                keys: &["alt-left", "alt-right"],
            },
            CheatItem {
                action_key: "guide-cheat-layout",
                keys: &["ctrl-l"],
            },
            CheatItem {
                action_key: "guide-cheat-reload",
                keys: &["ctrl-r"],
            },
        ],
    },
    CheatGroup {
        id: "tabs",
        title_key: "guide-cheat-group-tabs",
        items: &[
            CheatItem {
                action_key: "guide-cheat-new-tab",
                keys: &["ctrl-t"],
            },
            CheatItem {
                action_key: "guide-cheat-close-tab",
                keys: &["ctrl-w"],
            },
            CheatItem {
                action_key: "guide-cheat-next-tab",
                keys: &["ctrl-tab"],
            },
            CheatItem {
                action_key: "guide-cheat-clone-tab",
                keys: &["ctrl-shift-up"],
            },
            CheatItem {
                action_key: "guide-cheat-edit-path",
                keys: &["alt-d"],
            },
            CheatItem {
                action_key: "guide-cheat-drives",
                keys: &["alt-f1", "alt-f2"],
            },
            CheatItem {
                action_key: "guide-cheat-copy-path",
                keys: &["f9"],
            },
        ],
    },
    CheatGroup {
        id: "marking",
        title_key: "guide-cheat-group-marking",
        items: &[
            CheatItem {
                action_key: "guide-cheat-toggle-mark",
                keys: &["space"],
            },
            CheatItem {
                action_key: "guide-cheat-mark-step",
                keys: &["insert"],
            },
            CheatItem {
                action_key: "guide-cheat-range-mark",
                keys: &["shift-up", "shift-down"],
            },
            CheatItem {
                action_key: "guide-cheat-mark-all",
                keys: &["ctrl-a", "ctrl-shift-a"],
            },
        ],
    },
    CheatGroup {
        id: "file-ops",
        title_key: "guide-cheat-group-file-ops",
        items: &[
            CheatItem {
                action_key: "guide-cheat-copy",
                keys: &["f5"],
            },
            CheatItem {
                action_key: "guide-cheat-move",
                keys: &["f6"],
            },
            CheatItem {
                action_key: "guide-cheat-new-folder",
                keys: &["f7"],
            },
            CheatItem {
                action_key: "guide-cheat-rename",
                keys: &["f2", "ctrl-m"],
            },
            CheatItem {
                action_key: "guide-cheat-delete",
                keys: &["f8", "delete"],
            },
            CheatItem {
                action_key: "guide-cheat-delete-perm",
                keys: &["shift-delete"],
            },
            CheatItem {
                action_key: "guide-cheat-undo",
                keys: &["ctrl-z"],
            },
        ],
    },
    CheatGroup {
        id: "find",
        title_key: "guide-cheat-group-find",
        items: &[
            CheatItem {
                action_key: "guide-cheat-command-center",
                keys: &["ctrl-k"],
            },
            CheatItem {
                action_key: "guide-cheat-find-content",
                keys: &["alt-f7"],
            },
            CheatItem {
                action_key: "guide-cheat-reveal",
                keys: &["shift-enter"],
            },
            CheatItem {
                action_key: "guide-cheat-other-pane",
                keys: &["ctrl-enter"],
            },
            CheatItem {
                action_key: "guide-cheat-new-tab-hit",
                keys: &["alt-enter"],
            },
            CheatItem {
                action_key: "guide-cheat-clipboard",
                keys: &["ctrl-shift-v"],
            },
        ],
    },
    CheatGroup {
        id: "viewers",
        title_key: "guide-cheat-group-viewers",
        items: &[
            CheatItem {
                action_key: "guide-cheat-view-file",
                keys: &["f3"],
            },
            CheatItem {
                action_key: "guide-cheat-edit-file",
                keys: &["f4", "ctrl-e"],
            },
            CheatItem {
                action_key: "guide-cheat-find-viewer",
                keys: &["ctrl-f"],
            },
            CheatItem {
                action_key: "guide-cheat-follow",
                keys: &["alt-f"],
            },
            CheatItem {
                action_key: "guide-cheat-compare",
                keys: &["ctrl-shift-d"],
            },
            CheatItem {
                action_key: "guide-cheat-diff-change",
                keys: &["alt-down", "alt-up"],
            },
            CheatItem {
                action_key: "guide-cheat-git",
                keys: &["alt-g"],
            },
            CheatItem {
                action_key: "guide-cheat-settings",
                keys: &["ctrl-,"],
            },
        ],
    },
];

/// Renders a horizontal list of Navo `Kbd` keycaps for shortcut strings.
pub(super) fn key_pills(t: &Theme, prefix: &str, keys: &[&str]) -> Div {
    let items = keys.iter().enumerate().map(|(at, key)| {
        let id = ElementId::Name(format!("{prefix}-{at}").into());
        match Kbd::new(id, key) {
            Some(kbd) => kbd.into_any_element(),
            None => div()
                .px(t.spacing.xs)
                .rounded(t.radii.sm)
                .border_1()
                .border_color(t.surfaces.keycap_edge)
                .bg(t.surfaces.keycap_face)
                .font_family(t.typography.mono_font.clone())
                .text_size(t.typography.key)
                .text_color(t.colors.text)
                .child(shown(key).unwrap_or_else(|| (*key).to_owned()))
                .into_any_element(),
        }
    });
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(t.spacing.xs)
        .children(items)
}

/// Renders the 3 Quick Start cards at the top of the guide reading pane.
pub(super) fn quick_start_strip(t: &Theme) -> AnyElement {
    let cards = QUICK_START_CARDS.iter().map(|card| {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(180.))
            .gap(t.spacing.sm)
            .p(t.spacing.lg)
            .rounded(t.radii.card)
            .border_1()
            .border_color(t.surfaces.card_edge)
            .bg(t.surfaces.card)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .px(t.spacing.sm)
                            .py(t.spacing.xxs)
                            .rounded(t.radii.full)
                            .bg(t.colors.selection)
                            .font_family(t.typography.mono_font.clone())
                            .text_size(t.typography.tiny)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.colors.accent_text)
                            .child(card.num),
                    )
                    .child(icon(card.icon, t.spacing.icon, t.colors.muted)),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text)
                    .child(tr(card.title_key)),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(t.typography.small)
                    .text_color(t.colors.muted)
                    .child(tr(card.desc_key)),
            )
            .child(key_pills(t, card.num, card.keys))
    });
    div()
        .id("guide-quickstart-cards")
        .role(Role::Region)
        .aria_label(tr("guide-quickstart-heading"))
        .test_support()
        .flex()
        .flex_none()
        .flex_wrap()
        .gap(t.spacing.lg)
        .px(t.spacing.xxl)
        .py(t.spacing.lg)
        .border_b_1()
        .border_color(t.colors.line)
        .bg(t.colors.background)
        .children(cards)
        .into_any_element()
}

fn cheat_group_card(t: &Theme, group: &CheatGroup) -> AnyElement {
    let title = tr(group.title_key);
    let rows = group.items.iter().enumerate().map(|(ix, item)| {
        let prefix = format!("cheat-{}-{ix}", group.id);
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(t.spacing.lg)
            .px(t.spacing.lg)
            .py(t.spacing.sm)
            .border_t_1()
            .border_color(t.colors.line)
            .hover(|row| row.bg(t.colors.hover))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(t.typography.small)
                    .text_color(t.colors.text)
                    .child(tr(item.action_key)),
            )
            .child(key_pills(t, &prefix, item.keys))
    });
    div()
        .id(ElementId::Name(
            format!("guide-cheat-group-{}", group.id).into(),
        ))
        .role(Role::Region)
        .aria_label(title.clone())
        .test_support()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(280.))
        .rounded(t.radii.card)
        .border_1()
        .border_color(t.surfaces.card_edge)
        .bg(t.surfaces.card)
        .overflow_hidden()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(t.spacing.lg)
                .py(t.spacing.sm)
                .rounded_t(t.radii.card)
                .bg(t.colors.rail)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(t.typography.small)
                        .text_color(t.colors.text)
                        .child(title),
                )
                .child(
                    div()
                        .font_family(t.typography.mono_font.clone())
                        .text_size(t.typography.tiny)
                        .text_color(t.colors.muted)
                        .child(group.items.len().to_string()),
                ),
        )
        .children(rows)
        .into_any_element()
}

/// Renders the full structured Keyboard Cheat Sheet section inside the reading pane.
pub(super) fn cheat_sheet_view(t: &Theme) -> AnyElement {
    let cards = CHEAT_GROUPS.iter().map(|group| cheat_group_card(t, group));
    div()
        .id("guide-cheatsheet")
        .role(Role::Region)
        .aria_label(tr("guide-cheatsheet-title"))
        .test_support()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_y_scroll()
        .p(t.spacing.xxl)
        .gap(t.spacing.xl)
        .bg(t.colors.background)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(t.spacing.xs)
                .pb(t.spacing.lg)
                .border_b_1()
                .border_color(t.colors.line)
                .child(
                    div()
                        .font_family(t.typography.brand_font.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.colors.text)
                        .child(tr("guide-cheatsheet-title")),
                )
                .child(
                    div()
                        .text_size(t.typography.small)
                        .text_color(t.colors.muted)
                        .child(tr("guide-cheatsheet-lead")),
                ),
        )
        .child(div().flex().flex_wrap().gap(t.spacing.lg).children(cards))
        .into_any_element()
}
