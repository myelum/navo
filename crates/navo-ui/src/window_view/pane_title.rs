//! The title line of a pane (folder name, Git chip, totals) and the notice under its list.

use gpui_kit::base::TestSupportExt;
use gpui_kit::{ClickEvent, Role};
use navo_core::{PaneId, Tab};
use navo_fs::view::Rows;
use navo_l10n::t;

use super::NavoWindow;
use super::status::footer_parts;
use crate::file_list::git_text;
use crate::git::RepoBadge;
use crate::prelude::*;
use crate::primitives::{Button, IconName, Tooltip, icon};
use crate::settings::WindowParts;
use crate::status_bar::{StatusBar, StatusBarProps, StatusNotice};
use crate::tokens::{self, Theme};

const TITLE_LINE: f32 = 28.;
const CHIP_HEIGHT: f32 = 20.;
const CHIP_GLYPH: f32 = 12.;
const NOTICE_HEIGHT: f32 = 30.;

/// A pane's notice and the button that acts on it.
pub(super) type Notice = (StatusNotice, Option<Button>);

/// The title's size, relative to the body text so it follows the font settings.
fn title_size(t: &Theme) -> Pixels {
    t.typography.body + px(6.)
}

fn chip_counts(t: &Theme, chip: Div, badge: &RepoBadge) -> Div {
    let settled = git_text::is_settled(badge);
    let changed = badge.changed + badge.untracked;
    chip.children(git_text::counts(badge).map(|counts| div().flex_none().child(counts)))
        .when(settled && changed > 0, |chip| {
            chip.child(
                div()
                    .flex_none()
                    .text_color(t.colors.warn)
                    .child(t!("pane-git-changed", count = changed)),
            )
        })
        .when(settled && badge.conflicted > 0, |chip| {
            chip.child(
                div()
                    .flex_none()
                    .text_color(t.colors.mark)
                    .child(t!("pane-git-conflicts", count = badge.conflicted)),
            )
        })
}

/// The notice strip under the list.
pub(super) fn notice_strip(t: &Theme, pane: PaneId, (notice, action): Notice) -> AnyElement {
    let (glyph, ink) = if notice.is_error {
        (IconName::TriangleAlert, t.colors.mark)
    } else {
        (IconName::Info, t.colors.accent_text)
    };
    div()
        .id(("pane-notice", pane.get()))
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.md)
        .min_h(px(NOTICE_HEIGHT))
        .mx(t.spacing.sm)
        .mb(t.spacing.sm)
        .px(t.spacing.md)
        .rounded(t.radii.lg)
        .bg(t.colors.surface)
        .border_1()
        .border_color(t.colors.line)
        .text_size(t.typography.small)
        .child(icon(glyph, t.spacing.icon, ink))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(notice.is_error, |text| text.text_color(t.colors.mark))
                .child(notice.text),
        )
        .children(action)
        .into_any_element()
}

impl NavoWindow {
    pub(super) fn title_line(
        &self,
        pane: PaneId,
        status: Option<StatusBar>,
        cx: &mut Context<Self>,
    ) -> Div {
        let chip = self.git_chip(pane, cx);
        let title = self
            .browser
            .state()
            .pane(pane)
            .map(|p| self.tab_title(p.active()));
        let is_active = self.browser.state().focused_pane() == pane;
        let t = tokens::current(cx);
        div()
            .flex()
            .items_center()
            .gap(t.spacing.md)
            .min_w_0()
            .h(px(TITLE_LINE))
            .pl(t.spacing.xs)
            .child(
                div()
                    .id(("pane-title", pane.get()))
                    .test_support()
                    .min_w_0()
                    .truncate()
                    .font_family(t.typography.brand_font.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(title_size(t))
                    .line_height(title_size(t) + px(5.))
                    .when(!is_active, |title| title.text_color(t.colors.muted))
                    .children(title),
            )
            .children(chip)
            .child(div().flex_1())
            .children(status)
    }

    /// The branch of the folder's repository, with what is ahead and changed. A click opens
    /// the Git menu for the repository.
    fn git_chip(&self, pane: PaneId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let badges = self.git_badges.badges(pane)?;
        let badge = badges.repository.as_ref()?.badge.clone();
        let branch: SharedString = badge.branch.clone()?.into();
        let tip: SharedString = git_text::tooltip(&badge).into();
        let open = cx.listener(move |this: &mut Self, event: &ClickEvent, window, cx| {
            this.focus_pane(pane);
            // No row: the menu is the one of the folder's own repository.
            this.open_git_menu((u64::MAX, event.position()), window, cx);
        });
        let t = tokens::current(cx);
        let hover = t.colors.hover;
        let chip = div()
            .id(("pane-git", pane.get()))
            .role(Role::Button)
            .aria_label(tip.clone())
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.spacing.sm)
            .h(px(CHIP_HEIGHT))
            .px(t.spacing.md)
            .rounded_full()
            .bg(t.colors.surface)
            .text_size(t.typography.tiny)
            .text_color(t.colors.muted)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(open)
            .child(icon(IconName::GitBranch, px(CHIP_GLYPH), t.colors.muted))
            .child(
                div()
                    .max_w(px(160.))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text)
                    .child(branch),
            );
        let counts = chip_counts(t, div().flex().gap(t.spacing.sm), &badge);
        Some(chip.child(counts).into_any_element())
    }

    /// The pane's status line, and its notice, which the focused pane shows under its list.
    pub(super) fn pane_status_line(
        &self,
        pane: PaneId,
        status: StatusBarProps,
        cx: &mut Context<Self>,
    ) -> (StatusBar, Option<Notice>) {
        let is_active = self.browser.state().focused_pane() == pane;
        let notice = self
            .restart_wait_notice()
            .or_else(|| self.status_notice())
            .filter(|_| is_active);
        let action = self.restart_notice_action(notice.as_ref(), cx);
        let bar = StatusBar::new(("status", pane.get()), status)
            .inline()
            .parts(footer_parts(WindowParts::of(&self.values)))
            .notice(notice.clone())
            .note(self.slow_drive_note(pane))
            .find_chip(self.find_chip_for(pane, cx))
            .summary(self.find_status(pane));
        (bar, notice.map(|notice| (notice, action)))
    }

    pub(super) fn pane_status(&self, pane: PaneId, tab: &Tab, rows: &Rows) -> StatusBarProps {
        StatusBarProps {
            free_bytes: self.free_on_drive(pane),
            mark: self.listing_mark(tab),
            hidden_marks: self.browser.hidden_marks(tab.id()),
            ..self
                .totals
                .borrow_mut()
                .status_of(tab.id(), rows, tab.selection_arc())
        }
    }
}
