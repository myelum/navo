//! Read-only syntax-highlighted SVG XML source split pane for the Image viewer (E13b).
//! Starts hidden (calm by default) and constructs the editor widget lazily on first toggle.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::input::{Editor, EditorState};

use super::ImageView;
use crate::prelude::*;
use crate::tokens::Theme;

/// Holds the decompressed SVG XML source and its lazily built read-only editor widget.
pub(super) struct SvgSourcePane {
    raw: String,
    shown: bool,
    editor: Option<Entity<EditorState>>,
}

impl SvgSourcePane {
    pub(super) fn new(raw: String) -> Self {
        Self {
            raw,
            shown: false,
            editor: None,
        }
    }

    pub(super) fn is_shown(&self) -> bool {
        self.shown
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<ImageView>) {
        self.shown = !self.shown;
        if self.shown && self.editor.is_none() {
            crate::languages::register_languages();
            crate::assets::load_mono_fonts(cx);
            let source = self.raw.clone();
            let editor = cx.new(|cx| {
                let mut state = EditorState::new(window, cx)
                    .soft_wrap(true)
                    .language("xml")
                    .default_value(source);
                state.set_readonly(true, cx);
                state.set_searchable(false, cx);
                state.set_context_menu_enabled(false);
                state.set_line_number(true, window, cx);
                state
            });
            self.editor = Some(editor);
        }
    }

    fn panel(&self, t: &Theme) -> Option<AnyElement> {
        let editor = self.shown.then_some(self.editor.as_ref())??;
        let label = navo_l10n::tr("viewer-image-svg-source");
        Some(
            div()
                .id("image-svg-source")
                .test_support()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .border_l_1()
                .border_color(t.colors.line)
                .bg(t.colors.surface)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .px(t.spacing.lg)
                        .py(t.spacing.xs)
                        .border_b_1()
                        .border_color(t.colors.line)
                        .bg(t.colors.rail)
                        .text_size(t.typography.small)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.colors.muted)
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .overflow_hidden()
                        .child(Editor::new(editor).h_full().readonly(true)),
                )
                .into_any_element(),
        )
    }

    #[cfg(test)]
    pub(super) fn editor(&self) -> Option<&Entity<EditorState>> {
        self.editor.as_ref()
    }
}

impl ImageView {
    pub(super) fn has_svg_source(&self) -> bool {
        self.svg_source.is_some()
    }

    pub(super) fn is_svg_source_shown(&self) -> bool {
        self.svg_source
            .as_ref()
            .is_some_and(SvgSourcePane::is_shown)
    }

    pub(super) fn toggle_svg_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.svg_source.as_mut() {
            pane.toggle(window, cx);
            cx.notify();
        }
    }

    pub(super) fn svg_source_panel(&self, t: &Theme) -> Option<AnyElement> {
        self.svg_source.as_ref()?.panel(t)
    }

    #[cfg(test)]
    pub(in crate::window_view::viewer) fn svg_source_editor(&self) -> Option<&Entity<EditorState>> {
        self.svg_source.as_ref()?.editor()
    }
}
