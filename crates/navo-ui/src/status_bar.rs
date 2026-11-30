use gpui_kit::base::TestSupportExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};

use navo_l10n::t;

use crate::format;
use crate::tokens;

mod chips;

pub(crate) use chips::FindChip;
use chips::{find_chip, marked_chip, marked_part, notice_text, quiet_note};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListingMark {
    #[default]
    Fresh,
    Cached,
    Offline {
        cached_at_ms: Option<i64>,
    },
}

impl ListingMark {
    fn text(self) -> Option<String> {
        match self {
            Self::Fresh => None,
            Self::Cached => Some("cached".to_owned()),
            Self::Offline {
                cached_at_ms: Some(ms),
            } => Some(format!(
                "Offline · showing cached from {}",
                format::read_time(ms)
            )),
            Self::Offline { cached_at_ms: None } => Some("Offline · showing cached".to_owned()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FooterParts {
    pub free_space: bool,
    pub marked_totals: bool,
    pub contents: bool,
}

impl Default for FooterParts {
    fn default() -> Self {
        Self {
            free_space: true,
            marked_totals: true,
            contents: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatusBarProps {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    pub marked: u64,
    pub marked_bytes: u64,
    pub hidden_marks: u64,
    pub free_bytes: Option<u64>,
    pub mark: ListingMark,
}

impl StatusBarProps {
    fn marked_text(&self) -> Option<String> {
        (self.marked > 0).then(|| {
            format!(
                "{} marked, {}",
                format::bytes(self.marked),
                format::size(self.marked_bytes)
            )
        })
    }

    fn hidden_text(&self) -> Option<String> {
        (self.hidden_marks > 0).then(|| t!("files-marks-hidden", count = self.hidden_marks))
    }

    fn contents_text(&self) -> String {
        format!(
            "{}, {} · {}",
            format::count(self.files, "file", "files"),
            format::count(self.folders, "folder", "folders"),
            format::size(self.bytes)
        )
    }

    fn free_text(&self) -> String {
        match self.free_bytes {
            Some(free) => format!("{} free", format::size(free)),
            None => "– free".to_owned(),
        }
    }

    pub fn text(&self) -> String {
        self.text_in(FooterParts::default())
    }

    pub fn text_in(&self, parts: FooterParts) -> String {
        let shown = [
            parts.contents.then(|| self.contents_text()),
            self.mark.text(),
            parts.free_space.then(|| self.free_text()),
        ];
        self.marked_text()
            .into_iter()
            .chain(self.hidden_text())
            .filter(|_| parts.marked_totals)
            .chain(shown.into_iter().flatten())
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusNotice {
    pub text: SharedString,
    pub is_error: bool,
}

#[derive(IntoElement)]
pub struct StatusBar {
    id: ElementId,
    props: StatusBarProps,
    notice: Option<StatusNotice>,
    note: Option<SharedString>,
    parts: FooterParts,
    find_chip: Option<FindChip>,
    summary: Option<SharedString>,
    is_inline: bool,
    quiet_marks: bool,
}

impl StatusBar {
    pub fn new(id: impl Into<ElementId>, props: StatusBarProps) -> Self {
        Self {
            id: id.into(),
            props,
            notice: None,
            note: None,
            parts: FooterParts::default(),
            find_chip: None,
            summary: None,
            is_inline: false,
            quiet_marks: false,
        }
    }

    /// Draws the status inside a pane's title line: no bar of its own. The pane shows the
    /// notice itself; the spoken label keeps it.
    #[must_use]
    pub fn inline(mut self) -> Self {
        self.is_inline = true;
        self
    }

    /// Leaves the marked totals to something else on screen; the spoken label keeps them.
    #[must_use]
    pub(crate) fn quiet_marks(mut self, quiet: bool) -> Self {
        self.quiet_marks = quiet;
        self
    }

    #[must_use]
    pub(crate) fn summary(mut self, summary: Option<SharedString>) -> Self {
        if summary.is_some() {
            self.props = StatusBarProps::default();
            self.parts = FooterParts {
                contents: true,
                free_space: false,
                marked_totals: false,
            };
        }
        self.summary = summary;
        self
    }

    #[must_use]
    pub fn parts(mut self, parts: FooterParts) -> Self {
        self.parts = parts;
        self
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.summary.is_none()
            && self.props.text_in(self.parts).is_empty()
            && self.notice.is_none()
            && self.note.is_none()
    }

    #[must_use]
    pub fn notice(mut self, notice: Option<StatusNotice>) -> Self {
        self.notice = notice;
        self
    }

    /// A quiet note that fades in; a notice replaces it, so the two never stack.
    #[must_use]
    pub fn note(mut self, note: Option<SharedString>) -> Self {
        self.note = note;
        self
    }

    #[must_use]
    pub(crate) fn find_chip(mut self, chip: Option<FindChip>) -> Self {
        self.find_chip = chip;
        self
    }

    fn text(&self) -> (String, String) {
        let text = self
            .summary
            .as_ref()
            .map_or_else(|| self.props.text_in(self.parts), ToString::to_string);
        let contents = self
            .summary
            .as_ref()
            .map_or_else(|| self.props.contents_text(), |text| text.to_string());
        let first = match (&self.notice, &self.note) {
            (Some(notice), _) => Some(notice.text.clone()),
            (None, note) => note.clone(),
        };
        let label = match first {
            Some(first) if text.is_empty() => first.to_string(),
            Some(first) => format!("{first} · {text}"),
            None => text,
        };
        (label, contents)
    }
}

impl RenderOnce for StatusBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens::current(cx);
        let c = &t.colors;
        let props = self.props;
        let parts = self.parts;
        let inline = self.is_inline;
        let (label, contents) = self.text();
        let more = parts.contents || props.mark.text().is_some() || parts.free_space;
        let hidden = props.hidden_text().filter(|_| parts.marked_totals);
        let note = self.note.filter(|_| self.notice.is_none());
        let still = cx.reduce_motion();
        let notice = self.notice.filter(|_| !inline);
        let bar = div()
            .id(self.id)
            .role(Role::Status)
            .aria_label(label)
            .test_support()
            .flex()
            .items_center()
            .gap(t.spacing.md)
            .text_size(t.typography.small)
            .text_color(c.muted);
        let bar = if inline {
            bar.min_w_0().justify_end().text_color(c.faint)
        } else {
            bar.flex_none()
                .h(t.spacing.status_height)
                .px(t.spacing.xl)
                .border_t_1()
                .border_color(t.surfaces.card_edge)
        };
        bar.when_some(notice, |d, notice| d.child(notice_text(t, notice)))
            .when_some(note, |d, note| d.child(quiet_note(t, note, still)))
            .when_some(
                props
                    .marked_text()
                    .filter(|_| parts.marked_totals && !self.quiet_marks),
                |d, marked| {
                    let more = more || hidden.is_some();
                    d.child(marked_chip(t.panes.mark_text, marked, more))
                },
            )
            .when_some(hidden, |d, hidden| {
                d.child(div().flex_none().child(marked_part(hidden, more)))
            })
            .child(
                div()
                    .when(!inline, |d| d.flex_1())
                    .min_w_0()
                    .truncate()
                    .when(parts.contents, |d| d.child(contents)),
            )
            .when_some(props.mark.text(), |d, mark| {
                d.child(div().flex_none().child(mark))
            })
            .when(parts.free_space, |d| {
                d.child(div().flex_none().child(props.free_text()))
            })
            .when_some(self.find_chip, |d, chip| d.child(find_chip(t, chip)))
    }
}

#[cfg(test)]
mod tests;
