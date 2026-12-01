//! Text tab for Classic Find: find text, case/regex/word/not toggles, hex bytes, and encodings.

use navo_core::find::TextEncoding;
use navo_l10n::t;

use super::ClassicOverlay;
use super::view::{FieldSpec, classic_field_group, classic_inline_error};
use crate::find_results::classic::ClassicField;
use crate::prelude::*;
use crate::primitives::CheckBox;
use crate::tokens::Theme;
use crate::window_view::NavoWindow;

/// Canonical order of text encodings offered on the Text tab.
const ENCODINGS: [(TextEncoding, &str, &str); 5] = [
    (
        TextEncoding::Auto,
        "find-classic-enc-auto",
        "find-classic-enc-auto",
    ),
    (
        TextEncoding::Ansi,
        "find-classic-enc-ansi",
        "find-classic-enc-ansi",
    ),
    (
        TextEncoding::Dos,
        "find-classic-enc-dos",
        "find-classic-enc-dos",
    ),
    (
        TextEncoding::Utf8,
        "find-classic-enc-utf8",
        "find-classic-enc-utf8",
    ),
    (
        TextEncoding::Utf16,
        "find-classic-enc-utf16",
        "find-classic-enc-utf16",
    ),
];

impl NavoWindow {
    /// Toggles one boolean flag on the Classic Find Text tab.
    pub(super) fn toggle_classic_text_flag(&mut self, field: ClassicField, cx: &mut Context<Self>) {
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        match field {
            ClassicField::Case => open.form.case = !open.form.case,
            ClassicField::Regex => open.form.regex = !open.form.regex,
            ClassicField::Word => open.form.word = !open.form.word,
            ClassicField::Not => open.form.not = !open.form.not,
            _ => return,
        }
        open.focused_field = Some(field);
        self.sync_classic_form(cx);
    }

    /// Adds or removes `encoding` from the Classic Find encoding list in canonical order.
    fn toggle_classic_encoding(&mut self, encoding: TextEncoding, cx: &mut Context<Self>) {
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        if let Some(pos) = open
            .form
            .encodings
            .iter()
            .position(|item| *item == encoding)
        {
            open.form.encodings.remove(pos);
        } else {
            open.form.encodings.push(encoding);
            open.form.encodings.sort_by_key(|item| {
                ENCODINGS
                    .iter()
                    .position(|(candidate, _, _)| candidate == item)
                    .unwrap_or(ENCODINGS.len())
            });
        }
        open.focused_field = Some(ClassicField::Encodings);
        self.sync_classic_form(cx);
    }

    /// Renders the Text tab: Find text, match options, Hex bytes, and Text encodings.
    pub(super) fn classic_text_tab(
        &self,
        open: &ClassicOverlay,
        t: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .id("find-classic-text-pane")
            .flex()
            .flex_col()
            .gap(t.spacing.md)
            .child(classic_field_group(
                FieldSpec {
                    id: "find-classic-text",
                    label: t!("find-classic-text-label"),
                    input: &open.inputs.text,
                    hint: None,
                    error: open.field_error(ClassicField::Text),
                },
                t,
            ))
            .child(self.classic_text_options(open, t, cx))
            .child(classic_field_group(
                FieldSpec {
                    id: "find-classic-hex",
                    label: t!("find-classic-hex-label"),
                    input: &open.inputs.hex,
                    hint: None,
                    error: open.field_error(ClassicField::Hex),
                },
                t,
            ))
            .child(self.classic_encodings_row(open, t, cx))
            .into_any_element()
    }

    fn classic_text_options(&self, open: &ClassicOverlay, t: &Theme, cx: &Context<Self>) -> Div {
        let flags = [
            (
                "find-classic-case",
                t!("find-classic-case"),
                open.form.case,
                ClassicField::Case,
            ),
            (
                "find-classic-regex",
                t!("find-classic-regex"),
                open.form.regex,
                ClassicField::Regex,
            ),
            (
                "find-classic-word",
                t!("find-classic-word"),
                open.form.word,
                ClassicField::Word,
            ),
            (
                "find-classic-not",
                t!("find-classic-not"),
                open.form.not,
                ClassicField::Not,
            ),
        ];
        let mut grid = div()
            .flex()
            .flex_wrap()
            .gap_x(t.spacing.lg)
            .gap_y(t.spacing.xs);
        for (id, label, checked, field) in flags {
            grid = grid.child(
                CheckBox::new(id, label)
                    .checked(checked)
                    .show_keys(true)
                    .on_toggle(cx.listener(move |view, _, _, cx| {
                        view.toggle_classic_text_flag(field, cx);
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(t.spacing.xxs)
            .child(
                div()
                    .text_size(t.typography.small)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text)
                    .child(t!("find-classic-options-label")),
            )
            .child(grid)
            .when_some(open.field_error(ClassicField::Not), |col, msg| {
                col.child(classic_inline_error(msg, t))
            })
    }

    fn classic_encodings_row(&self, open: &ClassicOverlay, t: &Theme, cx: &Context<Self>) -> Div {
        let mut row = div().flex().flex_wrap().gap(t.spacing.md);
        for (encoding, id, key) in ENCODINGS {
            let checked = open.form.encodings.contains(&encoding);
            row = row.child(
                CheckBox::new(id, navo_l10n::tr(key))
                    .checked(checked)
                    .on_toggle(cx.listener(move |view, _, _, cx| {
                        view.toggle_classic_encoding(encoding, cx);
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(t.spacing.xxs)
            .child(
                div()
                    .text_size(t.typography.small)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text)
                    .child(t!("find-classic-encodings-label")),
            )
            .child(row)
            .when_some(open.field_error(ClassicField::Encodings), |col, msg| {
                col.child(classic_inline_error(msg, t))
            })
    }
}
