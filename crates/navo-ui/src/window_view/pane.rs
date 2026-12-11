use std::sync::Arc;

use gpui_kit::Role;
use gpui_kit::base::TestSupportExt;
use navo_core::{Command, PaneId, Tab};

use super::NavoWindow;
use super::chrome_state::Hidden;
use super::clipboard::ClipboardEffect;
use super::compare_keys::compare_keys;
use super::keys::{
    BrowsePreview, DriveMenuFirst, DriveMenuSecond, EditPath, NewTab, PANE, ResetSplit,
    ShowHiddenPath, ShowHiddenTabs,
};
use super::list_columns::{column_keys, list_parts, user_widths};
use super::pane_header::HeaderParts;
use super::pane_title::notice_strip;
use super::selection_bar;
use super::user_commands::user_command_keys;
use crate::FocusHandle;
use crate::file_list::{
    ClearFilter, FileList, FileListAction, FileListProps, FilterEdit, GoBack, OpenParent, OpenRow,
    Refresh, SwitchPane,
};
use crate::pane_chrome::{PaneTabs, StateCard, pane_card, path_segments, state_card};
use crate::prelude::*;
use crate::primitives::{Button, ButtonVariant, IconName, icon};
use crate::settings::WindowParts;
use crate::tokens;

pub(super) fn title_of(tab: &Tab) -> SharedString {
    if let Some(label) = tab.label() {
        return label.to_owned().into();
    }
    path_segments(tab.location())
        .pop()
        .map(|segment| segment.label)
        .unwrap_or_else(|| tab.location().as_str().to_owned().into())
}

fn error_line(t: &tokens::Theme, pane: PaneId, message: SharedString) -> impl IntoElement {
    div()
        .id(("pane-error", pane.get()))
        .role(Role::Alert)
        .aria_label(message.clone())
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.sm)
        .px(t.spacing.xl)
        .py(t.spacing.sm)
        .bg(t.colors.mark.opacity(0.08))
        .border_b_1()
        .border_color(t.colors.line)
        .text_size(t.typography.small)
        .text_color(t.colors.mark)
        .child(icon(IconName::TriangleAlert, t.spacing.icon, t.colors.mark))
        .child(div().min_w_0().flex_1().truncate().child(message))
}

impl NavoWindow {
    pub(super) fn filter(&mut self, edit: FilterEdit) {
        if self.prompt.is_some()
            || matches!(edit, FilterEdit::Push(_))
                && (self.dialog_is_open() || self.dialog_input.blocked)
        {
            return;
        }
        if edit == FilterEdit::Clear && self.stop_find() {
            return;
        }
        let _ = match edit {
            FilterEdit::Push(ch) => self.browser.filter_push(ch),
            FilterEdit::Pop => self.browser.filter_pop(),
            FilterEdit::Clear => self.browser.filter_clear(),
        };
    }

    pub(super) fn pane_error(&self, pane: PaneId, tab: &Tab) -> Option<SharedString> {
        let is_focused = self.browser.state().focused_pane() == pane;
        self.drives
            .error(pane, tab)
            .or_else(|| self.browser.error(tab.id()).map(|e| e.message().into()))
            .or_else(|| self.saver.error.clone().filter(|_| is_focused))
    }

    pub(super) fn pane_view(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens::current(cx).clone();
        let state = self.browser.state();
        let Some(core_pane) = state.pane(pane) else {
            return div().into_any_element();
        };
        let tab = core_pane.active();
        let waited = self.waited(pane, tab);
        let is_active = state.focused_pane() == pane;
        let folder_failed = tab.listing().is_none()
            || (self.browser.error(tab.id()).is_some()
                && tab.listing().is_none_or(|l| l.is_empty()));
        let error = self.pane_error(pane, tab);
        let has_cursor = is_active && !self.preview.is_browsing(window, cx);
        let props = self.list_props(pane, tab, has_cursor);
        let cover = self.hint_cover(window, cx).filter(|_| has_cursor);
        let status = self.pane_status(pane, tab, &self.browser.rows(tab.id()));
        let focus = self.handle(pane, cx);
        let chrome = self.ensure_chrome(pane, window, cx);
        let parts = WindowParts::of(&self.values);
        let path = self.path_row(pane, parts, cx);
        let compare = self.compare_list(pane, &focus, cx);
        let inline_error = error
            .clone()
            .filter(|_| !folder_failed || compare.is_some());
        let shows_files = !folder_failed && waited.is_none() && compare.is_none();
        let bar = (has_cursor && shows_files)
            .then(|| self.selection_bar(pane, (&status, chrome.list_width.get()), cx))
            .flatten();
        let foot = bar.as_ref().map(|_| px(selection_bar::COVERED));
        let list = match (compare, waited, error) {
            (Some(list), _, _) => list,
            (None, Some(waited), _) => Self::waiting_view(&waited, &focus, cx),
            (None, None, Some(message)) if folder_failed => {
                Self::error_card((&t, &focus), pane, message, cx)
            }
            (None, None, _) => self
                .file_list((pane, props), &focus, cx)
                .parts(list_parts(parts))
                .column_widths(user_widths(&self.values))
                .remember_width(chrome.list_width)
                .lift_above(cover)
                .covered_bottom(foot)
                .into_any_element(),
        };
        let (status, notice) = self.pane_status_line(pane, status, cx);
        let status = status.quiet_marks(bar.is_some());
        let parts = HeaderParts {
            marks: self.pane_marks(pane, window),
            path,
            status: (!status.is_empty()).then_some(status),
        };
        let header = self.pane_header(pane, parts, window, cx);
        let body = Self::pane_keys(div().key_context(PANE), cx)
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .child(Self::pane_swap_header(pane, header, cx))
            .when_some(inline_error, |this, message| {
                this.child(error_line(&t, pane, message))
            })
            .child(floating_over(list, bar))
            .children(notice.map(|notice| notice_strip(&t, pane, notice)));
        pane_card(("pane", pane.get()), self.card_label(pane), is_active, cx)
            .relative()
            .child(body)
            .child(self.pane_swap_target(pane, window, cx))
            .into_any_element()
    }

    fn error_card(
        (t, focus): (&tokens::Theme, &FocusHandle),
        pane: PaneId,
        message: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let retry = Button::new(
            ("pane-error-retry", pane.get()),
            navo_l10n::tr("pane-error-retry"),
        )
        .variant(ButtonVariant::Primary)
        .on_click(cx.listener(move |this: &mut Self, _, window, cx| {
            this.focus_pane(pane);
            this.apply(&Command::PaneRefresh, window, cx);
        }))
        .into_any_element();
        div()
            .id(("pane-error", pane.get()))
            .key_context(crate::list_actions::LIST_CONTEXT)
            .role(Role::Alert)
            .aria_label(message.clone())
            .test_support()
            .track_focus(focus)
            .on_action(cx.listener(|this: &mut Self, _: &SwitchPane, window, cx| {
                this.switch_pane(window, cx);
            }))
            .on_action(
                cx.listener(move |this: &mut Self, _: &Refresh, window, cx| {
                    this.focus_pane(pane);
                    this.apply(&Command::PaneRefresh, window, cx);
                }),
            )
            .on_action(
                cx.listener(move |this: &mut Self, _: &OpenRow, window, cx| {
                    this.focus_pane(pane);
                    this.apply(&Command::PaneRefresh, window, cx);
                }),
            )
            .on_action(cx.listener(move |this: &mut Self, _: &GoBack, window, cx| {
                this.focus_pane(pane);
                this.apply(&Command::PaneBack, window, cx);
            }))
            .on_action(cx.listener(move |this: &mut Self, _: &OpenParent, _, cx| {
                this.focus_pane(pane);
                this.browser.go_up();
                cx.notify();
            }))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(state_card(
                t,
                StateCard {
                    card_id: ("pane-error-card", pane.get()).into(),
                    icon: IconName::TriangleAlert,
                    is_error: true,
                    title: navo_l10n::tr("pane-error-title").into(),
                    subtitle: message,
                    action: Some(retry),
                },
            ))
            .into_any_element()
    }

    fn list_props(&self, pane: PaneId, tab: &Tab, is_active: bool) -> FileListProps {
        FileListProps {
            folder: self.tab_title(tab),
            rows: self.browser.rows(tab.id()),
            view: tab.view(),
            marked: Arc::clone(tab.selection_arc()),
            is_active,
            filter: self
                .browser
                .filter_text(tab.id())
                .map(|text| text.to_owned().into()),
            sort: self.browser.sort_key(tab.id()),
            git: self.git_badges.badges(pane),
        }
    }

    fn card_label(&self, pane: PaneId) -> &'static str {
        let panes = self.panes();
        match (panes.len(), panes.iter().position(|p| *p == pane)) {
            (2, Some(0)) => "Left pane",
            (2, Some(1)) => "Right pane",
            _ => "Pane",
        }
    }

    /// Esc in the list closes an open preview before it clears a filter or a find.
    fn escape_open_preview(&mut self, cx: &mut Context<Self>) {
        if !self.workspace_keys.pinned && self.preview.is_open() {
            self.escape_preview(cx);
            cx.stop_propagation();
        }
    }

    fn pane_keys(root: Div, cx: &mut Context<Self>) -> Div {
        let root = super::workspace_keys::workspace_keys(root, cx);
        let root = user_command_keys(compare_keys(root, cx), cx);
        column_keys(super::tab_keys::tab_keys(root, cx), cx)
            .on_action(cx.listener(
                |this: &mut Self, _: &super::keys::OpenTerminal, window, cx| {
                    this.open_terminal(window, cx);
                    cx.notify();
                },
            ))
            .on_action(
                cx.listener(|this: &mut Self, _: &DriveMenuFirst, window, cx| {
                    this.open_drive_menu(0, window, cx);
                }),
            )
            .on_action(
                cx.listener(|this: &mut Self, _: &DriveMenuSecond, window, cx| {
                    this.open_drive_menu(1, window, cx);
                }),
            )
            .on_action(cx.listener(|this: &mut Self, _: &NewTab, window, cx| {
                this.apply(&Command::PaneOpenTab { location: None }, window, cx);
            }))
            .on_action(cx.listener(|this: &mut Self, _: &ResetSplit, window, cx| {
                this.apply(&Command::LayoutEven, window, cx);
            }))
            .on_action(cx.listener(|this: &mut Self, _: &EditPath, _, cx| {
                let pane = this.browser.state().focused_pane();
                this.open_path_edit(pane, cx);
            }))
            .on_action(
                cx.listener(|this: &mut Self, _: &BrowsePreview, window, cx| {
                    this.browse_preview(window, cx);
                }),
            )
            .capture_action(cx.listener(|this: &mut Self, _: &ClearFilter, _, cx| {
                this.escape_open_preview(cx);
            }))
            .on_action(cx.listener(|this: &mut Self, _: &ClearFilter, _, cx| {
                this.escape_pane(cx);
            }))
            .on_action(
                cx.listener(|this: &mut Self, _: &ShowHiddenTabs, window, cx| {
                    this.show_hidden(Hidden::Tabs, window, cx);
                }),
            )
            .on_action(
                cx.listener(|this: &mut Self, _: &ShowHiddenPath, window, cx| {
                    this.show_hidden(Hidden::Path, window, cx);
                }),
            )
    }

    pub(super) fn tabs(
        pane: PaneId,
        titles: Vec<SharedString>,
        active: usize,
        cx: &mut Context<Self>,
    ) -> PaneTabs {
        let tabs = PaneTabs::new(("tabs", pane.get()), titles, active).on_command(cx.listener(
            move |this: &mut Self, command: &Command, window, cx| {
                this.focus_pane(pane);
                this.apply(command, window, cx);
            },
        ));
        let this = cx.weak_entity();
        let tabs = tabs.on_tab_bounds(move |index, bounds, _, cx| {
            let _ = this.update(cx, |view, _| view.note_tab_bounds(pane, index, bounds));
        });
        let weak = cx.weak_entity();
        let tabs = tabs.on_menu(move |index, position, window, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.open_tab_menu(pane, index, position, window, cx);
            });
        });
        Self::wire_tab_drops(tabs, pane, cx)
    }

    fn list_action(
        &mut self,
        action: &FileListAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.refuse_action(action) {
            return true;
        }
        match action {
            FileListAction::Open(row) => {
                self.browser.open_row(*row);
                self.note_seen(cx);
            }
            FileListAction::Up => {
                self.browser.go_up();
            }
            FileListAction::SwitchPane => self.switch_pane(window, cx),
            FileListAction::Operate(kind) => self.prepare_operation(*kind),
            FileListAction::CopyToClipboard => self.put_on_clipboard(ClipboardEffect::Copy),
            FileListAction::CutToClipboard => self.put_on_clipboard(ClipboardEffect::Move),
            FileListAction::Paste => self.paste(),
            FileListAction::Filter(edit) => {
                self.filter(*edit);
            }
            FileListAction::Rename(row) => return self.rename_row(*row, window, cx),
            FileListAction::NewFolder => self.ask_new_folder(),
            FileListAction::NewFile => self.ask_new_file(),
            FileListAction::CopyPath => self.copy_full_paths(cx),
            FileListAction::SelectPattern { add } => self.ask_pattern(*add),
            FileListAction::Edit { row, choose } => self.edit_row((*row, *choose), window, cx),
            FileListAction::View(row) => return self.view_or_preview(*row, window, cx),
            FileListAction::Sort(by) => {
                self.browser.sort_by(*by);
            }
            FileListAction::ResizeColumn { by, width } => {
                self.resize_column((*by, *width), window, cx);
            }
            FileListAction::ContextMenu { .. }
            | FileListAction::BackgroundMenu { .. }
            | FileListAction::MenuPrefetch { .. }
            | FileListAction::MenuCancel
            | FileListAction::GitMenu { .. }
            | FileListAction::GitRun { .. } => {}
        }
        true
    }

    fn file_list(
        &self,
        (pane, props): (PaneId, FileListProps),
        focus: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> FileList {
        let find = self
            .browser
            .state()
            .pane(pane)
            .and_then(|pane| self.browser.find_results(pane.active().id()))
            .map(crate::browser::FindResults::running);
        let list = FileList::new(("list", pane.get()), props)
            .listing(self.pane_listing(pane))
            .track_focus(focus)
            .find_results(find)
            .note_of(self.browser.row_notes(pane))
            .right_button(self.values.right_button());
        Self::wire_drops(list, pane, cx)
            .on_command(
                cx.listener(move |this: &mut Self, command: &Command, window, cx| {
                    let switched = this.browser.state().focused_pane() != pane;
                    this.focus_pane(pane);
                    if switched {
                        this.apply(command, window, cx);
                    } else {
                        this.apply_in_pane(pane, command, window, cx);
                    }
                }),
            )
            .on_list_action(cx.listener(
                move |this: &mut Self, action: &FileListAction, window, cx| {
                    this.focus_pane(pane);
                    if this.route_menu_action((pane, action), window, cx) {
                        return;
                    }
                    if this.list_action(action, window, cx) {
                        this.focus_core_pane(window, cx);
                    }
                    cx.notify();
                },
            ))
            .on_page_rows(cx.listener(move |this: &mut Self, rows: &u64, _, cx| {
                this.browser
                    .event(navo_core::Event::PageRowsChanged { pane, rows: *rows });
                cx.notify();
            }))
            .on_scroll_sync(cx.listener(move |this: &mut Self, top: &u64, window, cx| {
                if this.browser.state().focused_pane() == pane {
                    this.sync_pane_scroll(pane, *top, window, cx);
                }
            }))
    }
}

impl NavoWindow {
    pub(super) fn panes(&self) -> Vec<PaneId> {
        let state = self.browser.state();
        state
            .window(state.focused_window())
            .map(|w| w.panes().iter().map(|p| p.id()).collect())
            .unwrap_or_default()
    }

    pub(super) fn switch_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.step_pane(PaneStep::Next, window, cx);
    }

    pub(super) fn step_pane(
        &mut self,
        step: PaneStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.browser.target_pane().is_none() {
            return;
        }
        self.close_popups(window, cx);
        let result = match step {
            PaneStep::Next => self.browser.focus_next_pane(false),
            PaneStep::Previous => self.browser.focus_next_pane(true),
            PaneStep::Target => self.browser.focus_target_pane(),
        };
        self.show_refusal(result);
        self.focus_core_pane(window, cx);
        cx.notify();
    }
}

#[derive(Clone, Copy)]
pub(super) enum PaneStep {
    Next,
    Previous,
    Target,
}

/// The list with the selection bar floating over its foot.
fn floating_over(list: AnyElement, bar: Option<AnyElement>) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .child(list)
        .children(bar)
}
