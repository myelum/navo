//! F3 power-editor commands wired for Command Center (`Ctrl+K`, E9): line transforms, case
//! conversion, codecs, invisible-character scanning, structured formatting, and EOL conversion.

use gpui_kit::Stateful;
use navo_core::transforms::{
    CodecError, InvisibleKind, SortKind, SortSpec, TextCase, base64_decode, base64_encode,
    convert_case, dedup_lines, join_lines, json_escape, json_unescape, scan_invisible, sort_lines,
    trim_trailing, url_decode, url_encode,
};
use navo_l10n::{t, tr};
use navo_structured::lint::{LintKind, format as format_structured};

use super::EditorView;
use super::lint::positions;
use super::ops::apply_single_edit;
use crate::prelude::*;
use crate::window_view::viewer::keys::{
    ConvertCamelCase, ConvertEolCrlf, ConvertEolLf, ConvertKebabCase, ConvertLowercase,
    ConvertPascalCase, ConvertSentenceCase, ConvertSnakeCase, ConvertTitleCase, ConvertUppercase,
    DecodeBase64, DecodeUrl, DedupLines, EncodeBase64, EncodeUrl, EscapeJsonString, FormatDocument,
    JoinLines, ReverseLines, ScanInvisibleCharacters, SortLinesAlpha, SortLinesDescending,
    SortLinesLength, SortLinesNatural, TrimTrailingWhitespace, UnescapeJsonString,
};
use crate::window_view::viewer::{LineEnding, SaveAs};

/// Pure text transformation applied to the active selection (or whole buffer when empty).
#[derive(Clone, Copy)]
enum TextTransform {
    Sort(SortSpec),
    Dedup,
    Join,
    TrimTrailing,
    Case(TextCase),
    Base64Encode,
    Base64Decode,
    UrlEncode,
    UrlDecode,
    JsonEscape,
    JsonUnescape,
}

impl TextTransform {
    fn run(self, text: &str) -> Result<String, CodecError> {
        Ok(match self {
            Self::Sort(spec) => sort_lines(text, spec),
            Self::Dedup => dedup_lines(text),
            Self::Join => join_lines(text, " "),
            Self::TrimTrailing => trim_trailing(text),
            Self::Case(case) => convert_case(text, case),
            Self::Base64Encode => base64_encode(text),
            Self::Base64Decode => base64_decode(text)?,
            Self::UrlEncode => url_encode(text),
            Self::UrlDecode => url_decode(text)?,
            Self::JsonEscape => json_escape(text),
            Self::JsonUnescape => json_unescape(text)?,
        })
    }
}

fn codec_error_text(error: &CodecError) -> String {
    match error {
        CodecError::Invalid { at, reason } => {
            t!("editor-codec-invalid", at = *at, reason = *reason)
        }
        CodecError::NotUtf8 => tr("editor-codec-not-utf8"),
    }
}

fn invisible_kind_label(kind: InvisibleKind) -> String {
    tr(match kind {
        InvisibleKind::ZeroWidth => "editor-invisible-zero-width",
        InvisibleKind::BidiMark => "editor-invisible-bidi",
        InvisibleKind::Bom => "editor-invisible-bom",
        InvisibleKind::NoBreakSpace => "editor-invisible-nbsp",
        InvisibleKind::SmartQuote => "editor-invisible-smart-quote",
    })
}

fn sort_spec(kind: SortKind, descending: bool) -> SortSpec {
    SortSpec {
        kind,
        descending,
        ignore_case: false,
    }
}

fn run_transform_in_state(
    state: &mut gpui_kit::component::input::EditorState,
    transform: TextTransform,
    window: &mut Window,
    cx: &mut Context<gpui_kit::component::input::EditorState>,
) -> Option<String> {
    let rope = state.text();
    let sel = state.selected_range();
    let had_sel = !sel.is_empty();
    let span = if had_sel { sel } else { 0..rope.len() };
    let source = rope.slice(span.clone()).to_string();
    let next = match transform.run(&source) {
        Ok(next) => next,
        Err(error) => return Some(codec_error_text(&error)),
    };
    if next != source {
        let final_sel = if had_sel {
            span.start..(span.start + next.len())
        } else {
            0..0
        };
        apply_single_edit(state, span, next, final_sel, window, cx);
    }
    None
}

impl EditorView {
    /// Applies `transform` to the selected range (or the full buffer when empty) in one undo step.
    fn apply_transform(
        &mut self,
        transform: TextTransform,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing {
            self.set_note(tr("editor-transform-edit-first"));
            cx.notify();
            return;
        }
        let mut problem = None;
        self.editor.update(cx, |state, cx| {
            problem = run_transform_in_state(state, transform, window, cx);
        });
        if let Some(note) = problem {
            self.set_note(note);
            cx.notify();
        }
    }

    /// Scans for invisible or look-alike characters, jumps to the first match, and reports the count.
    fn scan_invisible_chars(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).value().to_string();
        let found = scan_invisible(&text);
        let Some(first) = found.first() else {
            self.set_note(tr("editor-invisible-none"));
            cx.notify();
            return;
        };
        let pos = positions(&text, &[first.at])
            .into_iter()
            .next()
            .unwrap_or_default();
        self.editor.update(cx, |state, cx| {
            state.set_cursor_position(pos, window, cx);
        });
        let kind = invisible_kind_label(first.kind);
        let line = pos.line + 1;
        let count = found.len();
        self.set_note(t!(
            "editor-invisible-found",
            count = count,
            kind = kind,
            line = line
        ));
        cx.notify();
    }

    /// Formats the active JSON, TOML, or XML buffer via `navo_structured::lint::format` (E4c).
    fn format_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing {
            self.set_note(tr("editor-transform-edit-first"));
            cx.notify();
            return;
        }
        let Some(kind) = self
            .lint
            .kind()
            .filter(|k| matches!(k, LintKind::Json | LintKind::Toml | LintKind::Xml))
        else {
            self.set_note(tr("editor-format-unsupported"));
            cx.notify();
            return;
        };
        let source = self.editor.read(cx).value().to_string();
        match format_structured(kind, &source) {
            Ok(formatted) if formatted != source => {
                self.editor.update(cx, |state, cx| {
                    let len = state.text().len();
                    apply_single_edit(state, 0..len, formatted, 0..0, window, cx);
                });
            }
            Ok(_) => {}
            Err(diag) => {
                self.set_note(t!(
                    "editor-format-error",
                    line = diag.line,
                    message = diag.message
                ));
                cx.notify();
            }
        }
    }

    /// Arms a line-ending conversion for the next `Ctrl+S` save (E7c).
    fn convert_eol(&mut self, line_ending: LineEnding, cx: &mut Context<Self>) {
        if !self.editing {
            self.set_note(tr("editor-transform-edit-first"));
            cx.notify();
            return;
        }
        let plan = SaveAs {
            line_ending,
            ..self.save_as
        };
        self.set_save_as(plan, cx);
    }

    /// Wires all power-editor transform, codec, invisible-scan, format, and EOL commands.
    pub(super) fn transform_keys(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let root = Self::line_transform_keys(root, cx);
        let root = Self::case_transform_keys(root, cx);
        Self::codec_and_format_keys(root, cx)
    }

    fn line_transform_keys(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|view, _: &SortLinesAlpha, window, cx| {
            view.apply_transform(
                TextTransform::Sort(sort_spec(SortKind::Alpha, false)),
                window,
                cx,
            );
        }))
        .on_action(cx.listener(|view, _: &SortLinesDescending, window, cx| {
            view.apply_transform(
                TextTransform::Sort(sort_spec(SortKind::Alpha, true)),
                window,
                cx,
            );
        }))
        .on_action(cx.listener(|view, _: &SortLinesNatural, window, cx| {
            view.apply_transform(
                TextTransform::Sort(sort_spec(SortKind::Natural, false)),
                window,
                cx,
            );
        }))
        .on_action(cx.listener(|view, _: &SortLinesLength, window, cx| {
            view.apply_transform(
                TextTransform::Sort(sort_spec(SortKind::Length, false)),
                window,
                cx,
            );
        }))
        .on_action(cx.listener(|view, _: &ReverseLines, window, cx| {
            view.apply_transform(
                TextTransform::Sort(sort_spec(SortKind::Reverse, false)),
                window,
                cx,
            );
        }))
        .on_action(cx.listener(|view, _: &DedupLines, window, cx| {
            view.apply_transform(TextTransform::Dedup, window, cx);
        }))
        .on_action(cx.listener(|view, _: &JoinLines, window, cx| {
            view.apply_transform(TextTransform::Join, window, cx);
        }))
        .on_action(cx.listener(|view, _: &TrimTrailingWhitespace, window, cx| {
            view.apply_transform(TextTransform::TrimTrailing, window, cx);
        }))
    }

    fn case_transform_keys(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|view, _: &ConvertLowercase, window, cx| {
            view.apply_transform(TextTransform::Case(TextCase::Lower), window, cx);
        }))
        .on_action(cx.listener(|view, _: &ConvertUppercase, window, cx| {
            view.apply_transform(TextTransform::Case(TextCase::Upper), window, cx);
        }))
        .on_action(cx.listener(|view, _: &ConvertTitleCase, window, cx| {
            view.apply_transform(TextTransform::Case(TextCase::Title), window, cx);
        }))
        .on_action(cx.listener(|view, _: &ConvertSentenceCase, window, cx| {
            view.apply_transform(TextTransform::Case(TextCase::Sentence), window, cx);
        }))
        .on_action(cx.listener(|view, _: &ConvertSnakeCase, window, cx| {
            view.apply_transform(TextTransform::Case(TextCase::Snake), window, cx);
        }))
        .on_action(cx.listener(|view, _: &ConvertCamelCase, window, cx| {
            view.apply_transform(TextTransform::Case(TextCase::Camel), window, cx);
        }))
        .on_action(cx.listener(|view, _: &ConvertPascalCase, window, cx| {
            view.apply_transform(TextTransform::Case(TextCase::Pascal), window, cx);
        }))
        .on_action(cx.listener(|view, _: &ConvertKebabCase, window, cx| {
            view.apply_transform(TextTransform::Case(TextCase::Kebab), window, cx);
        }))
    }

    fn codec_and_format_keys(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|view, _: &EncodeBase64, window, cx| {
            view.apply_transform(TextTransform::Base64Encode, window, cx);
        }))
        .on_action(cx.listener(|view, _: &DecodeBase64, window, cx| {
            view.apply_transform(TextTransform::Base64Decode, window, cx);
        }))
        .on_action(cx.listener(|view, _: &EncodeUrl, window, cx| {
            view.apply_transform(TextTransform::UrlEncode, window, cx);
        }))
        .on_action(cx.listener(|view, _: &DecodeUrl, window, cx| {
            view.apply_transform(TextTransform::UrlDecode, window, cx);
        }))
        .on_action(cx.listener(|view, _: &EscapeJsonString, window, cx| {
            view.apply_transform(TextTransform::JsonEscape, window, cx);
        }))
        .on_action(cx.listener(|view, _: &UnescapeJsonString, window, cx| {
            view.apply_transform(TextTransform::JsonUnescape, window, cx);
        }))
        .on_action(
            cx.listener(|view, _: &ScanInvisibleCharacters, window, cx| {
                view.scan_invisible_chars(window, cx);
            }),
        )
        .on_action(cx.listener(|view, _: &FormatDocument, window, cx| {
            view.format_document(window, cx);
        }))
        .on_action(cx.listener(|view, _: &ConvertEolLf, _, cx| {
            view.convert_eol(LineEnding::Lf, cx);
        }))
        .on_action(cx.listener(|view, _: &ConvertEolCrlf, _, cx| {
            view.convert_eol(LineEnding::Crlf, cx);
        }))
    }
}
