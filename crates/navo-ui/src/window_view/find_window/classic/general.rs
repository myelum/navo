//! General tab for Classic Find: Search for (names/globs), Search in (multi-folder list with
//! add/remove and drive picker), and subfolder Depth.

use gpui_kit::Role;
use gpui_kit::base::TestSupportExt;
use navo_l10n::t;

use super::ClassicOverlay;
use super::view::{FieldSpec, classic_field_group};
use crate::find_results::classic::ClassicField;
use crate::prelude::*;
use crate::primitives::{Button, ButtonVariant, IconName, TextField, icon};
use crate::tokens::Theme;
use crate::window_view::NavoWindow;

/// Size of the small remove glyph inside each folder chip.
const REMOVE_ICON_SIZE: f32 = 12.;

impl NavoWindow {
    /// Adds the typed folder path from `folder_add` if non-empty; returns whether one was added.
    pub(super) fn add_classic_folder_if_typed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(open) = self.find.classic.as_mut() else {
            return false;
        };
        let path = open.inputs.folder_add.read(cx).value().trim().to_owned();
        if path.is_empty() {
            return false;
        }
        if !open.form.folders.iter().any(|existing| existing == &path) {
            open.form.folders.push(path);
        }
        open.inputs
            .folder_add
            .update(cx, |input, cx| input.set_value("", window, cx));
        open.focused_field = Some(ClassicField::Folders);
        self.sync_classic_form(cx);
        true
    }

    /// Removes the folder at `index` from Classic Find's "Search in" list.
    fn remove_classic_folder(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        if index < open.form.folders.len() {
            open.form.folders.remove(index);
            open.focused_field = Some(ClassicField::Folders);
            self.sync_classic_form(cx);
        }
    }

    /// Toggles a drive's root path inside Classic Find's "Search in" list.
    fn toggle_classic_drive(&mut self, root: String, cx: &mut Context<Self>) {
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        if let Some(pos) = open.form.folders.iter().position(|item| item == &root) {
            open.form.folders.remove(pos);
        } else {
            open.form.folders.push(root);
        }
        open.focused_field = Some(ClassicField::Folders);
        self.sync_classic_form(cx);
    }

    /// Renders the General tab: Search for (names), Search in (folders + drives), and Depth.
    pub(super) fn classic_general_tab(
        &self,
        open: &ClassicOverlay,
        t: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .id("find-classic-general-pane")
            .flex()
            .flex_col()
            .gap(t.spacing.md)
            .child(classic_field_group(
                FieldSpec {
                    id: "find-classic-names",
                    label: t!("find-classic-names-label"),
                    input: &open.inputs.names,
                    hint: Some(t!("find-classic-names-hint")),
                    error: open.field_error(ClassicField::Names),
                },
                t,
            ))
            .child(self.classic_folders_section(open, t, cx))
            .child(classic_field_group(
                FieldSpec {
                    id: "find-classic-depth",
                    label: t!("find-classic-depth-label"),
                    input: &open.inputs.depth,
                    hint: None,
                    error: open.field_error(ClassicField::Depth),
                },
                t,
            ))
            .into_any_element()
    }

    fn classic_folders_section(&self, open: &ClassicOverlay, t: &Theme, cx: &Context<Self>) -> Div {
        let add_row = div()
            .flex()
            .items_center()
            .gap(t.spacing.xs)
            .child(div().flex_1().min_w_0().child(TextField::new(
                "find-classic-folder-add",
                &open.inputs.folder_add,
                t!("find-classic-folder-add-placeholder"),
            )))
            .child(
                Button::new("find-classic-folder-add-btn", t!("find-classic-folder-add"))
                    .variant(ButtonVariant::Secondary)
                    .icon(IconName::Plus)
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.add_classic_folder_if_typed(window, cx);
                    })),
            );
        div()
            .flex()
            .flex_col()
            .gap(t.spacing.xs)
            .child(
                div()
                    .text_size(t.typography.small)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text)
                    .child(t!("find-classic-folders-label")),
            )
            .child(self.classic_folder_list(&open.form.folders, t, cx))
            .child(add_row)
            .children(self.classic_drive_picker(&open.form.folders, t, cx))
    }

    fn classic_folder_list(&self, folders: &[String], t: &Theme, cx: &Context<Self>) -> Div {
        if folders.is_empty() {
            return div()
                .text_size(t.typography.tiny)
                .text_color(t.colors.muted)
                .child(t!("find-classic-folders-empty"));
        }
        let mut list = div().flex().flex_wrap().gap(t.spacing.xs);
        for (index, folder) in folders.iter().enumerate() {
            let remove_label = t!("find-classic-folder-remove", folder = folder.as_str());
            let hover = t.colors.hover;
            list = list.child(
                div()
                    .id(("find-classic-folder", index))
                    .flex()
                    .items_center()
                    .gap(t.spacing.xs)
                    .px(t.spacing.sm)
                    .py(t.spacing.xxs)
                    .rounded(t.radii.sm)
                    .border_1()
                    .border_color(t.colors.line)
                    .bg(t.surfaces.field)
                    .child(icon(IconName::Folder, t.spacing.icon, t.colors.folder))
                    .child(
                        div()
                            .font_family(t.typography.mono_font.clone())
                            .text_size(t.typography.small)
                            .text_color(t.colors.text)
                            .child(folder.clone()),
                    )
                    .child(
                        div()
                            .id(("find-classic-folder-remove", index))
                            .role(Role::Button)
                            .aria_label(remove_label)
                            .test_support()
                            .p(px(2.))
                            .rounded(t.radii.xs)
                            .cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.remove_classic_folder(index, cx);
                            }))
                            .child(icon(IconName::X, px(REMOVE_ICON_SIZE), t.colors.muted)),
                    ),
            );
        }
        list
    }

    fn classic_drive_picker(
        &self,
        folders: &[String],
        t: &Theme,
        cx: &Context<Self>,
    ) -> Option<Div> {
        if self.drives.list.is_empty() {
            return None;
        }
        let mut row = div().flex().flex_wrap().items_center().gap(t.spacing.xs);
        row = row.child(
            div()
                .text_size(t.typography.tiny)
                .text_color(t.colors.muted)
                .child(t!("find-classic-drives-label")),
        );
        for (index, drive) in self.drives.list.iter().enumerate() {
            let root = drive.root.as_str().to_owned();
            let active = folders.iter().any(|folder| folder == &root);
            let (bg, border, fg) = if active {
                (t.colors.hover, t.colors.accent, t.colors.accent_text)
            } else {
                (t.surfaces.field, t.colors.line, t.colors.text)
            };
            let hover = t.colors.hover;
            let name = drive.name();
            row = row.child(
                div()
                    .id(("find-classic-drive", index))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .aria_selected(active)
                    .test_support()
                    .flex()
                    .items_center()
                    .gap(t.spacing.xxs)
                    .px(t.spacing.sm)
                    .py(t.spacing.xxs)
                    .rounded(t.radii.sm)
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .text_size(t.typography.tiny)
                    .text_color(fg)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.toggle_classic_drive(root.clone(), cx);
                    }))
                    .child(icon(drive.icon.glyph(), px(REMOVE_ICON_SIZE), fg))
                    .child(name),
            );
        }
        Some(row)
    }
}
