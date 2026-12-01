//! Filters tab for Classic Find: extensions, size, modified date, attributes, and scope toggles
//! (archives, gitignore bypass, and Office documents).

use navo_l10n::t;

use super::ClassicOverlay;
use super::view::{FieldSpec, classic_field_group};
use crate::find_results::classic::ClassicField;
use crate::prelude::*;
use crate::primitives::CheckBox;
use crate::tokens::Theme;
use crate::window_view::NavoWindow;

impl NavoWindow {
    /// Toggles one boolean scope flag on the Classic Find Filters tab.
    pub(super) fn toggle_classic_filter_flag(
        &mut self,
        field: ClassicField,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        match field {
            ClassicField::Archives => open.form.archives = !open.form.archives,
            ClassicField::GitOff => open.form.git_off = !open.form.git_off,
            ClassicField::Docs => open.form.docs = !open.form.docs,
            _ => return,
        }
        open.focused_field = Some(field);
        self.sync_classic_form(cx);
    }

    /// Renders the Filters tab: ext, size, modified, attributes, and scope checkboxes.
    pub(super) fn classic_filters_tab(
        &self,
        open: &ClassicOverlay,
        t: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let row_one = div()
            .flex()
            .gap(t.spacing.md)
            .child(div().flex_1().min_w_0().child(classic_field_group(
                FieldSpec {
                    id: "find-classic-ext",
                    label: t!("find-classic-ext-label"),
                    input: &open.inputs.ext,
                    hint: None,
                    error: open.field_error(ClassicField::Ext),
                },
                t,
            )))
            .child(div().flex_1().min_w_0().child(classic_field_group(
                FieldSpec {
                    id: "find-classic-size",
                    label: t!("find-classic-size-label"),
                    input: &open.inputs.size,
                    hint: None,
                    error: open.field_error(ClassicField::Size),
                },
                t,
            )));
        let row_two = div()
            .flex()
            .gap(t.spacing.md)
            .child(div().flex_1().min_w_0().child(classic_field_group(
                FieldSpec {
                    id: "find-classic-modified",
                    label: t!("find-classic-modified-label"),
                    input: &open.inputs.modified,
                    hint: None,
                    error: open.field_error(ClassicField::Modified),
                },
                t,
            )))
            .child(div().flex_1().min_w_0().child(classic_field_group(
                FieldSpec {
                    id: "find-classic-attrs",
                    label: t!("find-classic-attrs-label"),
                    input: &open.inputs.attrs,
                    hint: None,
                    error: open.field_error(ClassicField::Attrs),
                },
                t,
            )));
        div()
            .id("find-classic-filters-pane")
            .flex()
            .flex_col()
            .gap(t.spacing.md)
            .child(row_one)
            .child(row_two)
            .child(self.classic_filter_toggles(open, t, cx))
            .into_any_element()
    }

    fn classic_filter_toggles(&self, open: &ClassicOverlay, t: &Theme, cx: &Context<Self>) -> Div {
        let toggles = [
            (
                "find-classic-archives",
                t!("find-classic-archives"),
                open.form.archives,
                ClassicField::Archives,
            ),
            (
                "find-classic-git-off",
                t!("find-classic-git-off"),
                open.form.git_off,
                ClassicField::GitOff,
            ),
            (
                "find-classic-docs",
                t!("find-classic-docs"),
                open.form.docs,
                ClassicField::Docs,
            ),
        ];
        let mut row = div()
            .flex()
            .flex_wrap()
            .gap_x(t.spacing.lg)
            .gap_y(t.spacing.xs);
        for (id, label, checked, field) in toggles {
            row = row.child(
                CheckBox::new(id, label)
                    .checked(checked)
                    .show_keys(true)
                    .on_toggle(cx.listener(move |view, _, _, cx| {
                        view.toggle_classic_filter_flag(field, cx);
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
                    .child(t!("find-classic-scope-label")),
            )
            .child(row)
    }
}
