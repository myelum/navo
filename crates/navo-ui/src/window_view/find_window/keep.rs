//! Keep popover inside the floating find-results window: save a search or file snapshot.

use std::ops::Range;

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::input::InputEvent;
use gpui_kit::{Focusable, MouseButton, Role, Subscription, transparent_black};
use navo_core::{Location, ProviderPath};
use navo_l10n::t;

use super::FindWindow;
use super::keys;
use super::reveal::join_relative;
use crate::find_results::book::FindTab;
use crate::prelude::*;
use crate::primitives::{Button, ButtonVariant, TextField, TextFieldState, text_field_state};
use crate::tokens::{self, Theme};
use crate::window_view::search_hooks::FindHooks;

/// Maximum matched files accepted by a Snapshot collection.
pub(super) const SNAPSHOT_LIMIT: usize = 100_000;
/// Top anchor below title bar (36) + query row (36) + progress track (2) + summary row (28).
const POPOVER_TOP: f32 = 102.;
/// Popover card width that fits inside the 420 px minimum results window.
const POPOVER_WIDTH: f32 = 312.;

/// Collection type saved from the Keep popover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeepKind {
    Search,
    Snapshot,
}

/// Fluent notice shown in the results window after a Keep attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct KeepNotice {
    pub(super) text: SharedString,
    pub(super) is_error: bool,
}

/// Live UI state while the Keep popover is open inside [`FindWindow`].
pub(super) struct KeepPopover {
    tab_id: u64,
    name: Entity<TextFieldState>,
    kind: KeepKind,
    error: Option<SharedString>,
    saving: bool,
    _enter: Subscription,
}

/// Compact arena copy of folder and file names so snapshot resolution stays off the UI thread.
struct SnapshotPayload {
    roots: Vec<Location>,
    base: Location,
    folders: Vec<(u32, Range<usize>)>,
    files: Vec<(u32, Range<usize>)>,
    arena: String,
}

enum SaveJob {
    Search {
        name: String,
        query: String,
        base: String,
    },
    Snapshot {
        name: String,
        query: String,
        base: String,
        payload: SnapshotPayload,
    },
}

struct SaveSuccess {
    kind: KeepKind,
    name: String,
    count: usize,
}

struct KindOption {
    id: &'static str,
    title: String,
    hint: String,
    selected: bool,
}

impl FindWindow {
    /// Opens the Keep popover for the active tab, or dismisses it when already open.
    pub(super) fn trigger_keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.keep.is_some() {
            self.dismiss_keep(window, cx);
            return;
        }
        let Some((tab_id, default_name)) = self
            .book()
            .read(cx)
            .active()
            .map(|tab| (tab.id, tab.text.clone()))
        else {
            return;
        };
        self.edit = None;
        self.keep_notice = None;
        let name = text_field_state(t!("find-keep-name-placeholder"), window, cx);
        name.update(cx, |field, cx| {
            field.set_value(default_name, window, cx);
            field.select_all(window, cx);
        });
        let enter = cx.subscribe_in(&name, window, |view, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                view.submit_keep(window, cx);
            }
        });
        window.focus(&name.read(cx).focus_handle(cx), cx);
        self.keep = Some(KeepPopover {
            tab_id,
            name,
            kind: KeepKind::Search,
            error: None,
            saving: false,
            _enter: enter,
        });
        cx.notify();
    }

    /// Closes the Keep popover, cancels any in-flight save, and restores results list focus.
    pub(super) fn dismiss_keep(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.keep.take().is_none() {
            return false;
        }
        self.cancel_keep_task();
        self.focus(window, cx);
        cx.notify();
        true
    }

    /// Cancels any active Keep save task and bumps the generation guard against stale replies.
    pub(super) fn cancel_keep_task(&mut self) {
        self.keep_gen = self.keep_gen.wrapping_add(1);
        self.keep_task = None;
    }

    fn set_keep_kind(&mut self, kind: KeepKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popover) = self.keep.as_mut() else {
            return;
        };
        if popover.saving {
            return;
        }
        let focus = popover.name.read(cx).focus_handle(cx);
        if popover.kind != kind {
            popover.kind = kind;
            popover.error = None;
        }
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Validates inputs, checks the snapshot limit, and runs the selected save hook off-thread.
    pub(super) fn submit_keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, kind, name)) = self.keep.as_ref().and_then(|p| {
            (!p.saving).then(|| (p.tab_id, p.kind, p.name.read(cx).value().trim().to_owned()))
        }) else {
            return;
        };
        if name.is_empty() {
            self.set_keep_inline_error(t!("find-keep-name-empty").into(), cx);
            return;
        }
        match self.build_save_job(tab_id, kind, name, cx) {
            Ok(job) => self.spawn_keep_save(job, window, cx),
            Err(Some(message)) => {
                self.keep_notice = Some(KeepNotice {
                    text: message.clone(),
                    is_error: true,
                });
                self.set_keep_inline_error(message, cx);
            }
            Err(None) => {
                self.dismiss_keep(window, cx);
            }
        }
    }

    fn set_keep_inline_error(&mut self, message: SharedString, cx: &mut Context<Self>) {
        if let Some(popover) = self.keep.as_mut() {
            popover.error = Some(message);
        }
        cx.notify();
    }

    fn build_save_job(
        &self,
        tab_id: u64,
        kind: KeepKind,
        name: String,
        cx: &App,
    ) -> Result<SaveJob, Option<SharedString>> {
        let book = self.book().read(cx);
        let tab = book.tab(tab_id).ok_or(None)?;
        let query = tab.text.clone();
        let base = tab.base.as_str().to_owned();
        if kind == KeepKind::Search {
            return Ok(SaveJob::Search { name, query, base });
        }
        let count = tab.store.file_count();
        if count > SNAPSHOT_LIMIT {
            return Err(Some(
                t!(
                    "find-keep-snapshot-too-many",
                    count = count,
                    limit = SNAPSHOT_LIMIT
                )
                .into(),
            ));
        }
        Ok(SaveJob::Snapshot {
            name,
            query,
            base,
            payload: collect_snapshot_payload(tab),
        })
    }

    fn spawn_keep_save(&mut self, job: SaveJob, window: &mut Window, cx: &mut Context<Self>) {
        let hooks = self
            .navo()
            .read_with(cx, |navo, _| navo.find.hooks().clone())
            .unwrap_or_else(|_| FindHooks::none());
        self.cancel_keep_task();
        let generation = self.keep_gen;
        if let Some(popover) = self.keep.as_mut() {
            popover.error = None;
            popover.saving = true;
        }
        self.keep_task = Some(cx.spawn_in(window, async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move { run_save_job(job, &hooks) })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.finish_keep(generation, outcome, window, cx);
            });
        }));
        cx.notify();
    }

    fn finish_keep(
        &mut self,
        generation: u64,
        outcome: Result<SaveSuccess, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.keep_gen != generation {
            return;
        }
        self.keep_task = None;
        match outcome {
            Ok(saved) => {
                let text = match saved.kind {
                    KeepKind::Search => t!("find-keep-saved-search", name = saved.name.as_str()),
                    KeepKind::Snapshot => t!(
                        "find-keep-saved-snapshot",
                        name = saved.name.as_str(),
                        count = saved.count
                    ),
                };
                self.keep = None;
                self.keep_notice = Some(KeepNotice {
                    text: text.into(),
                    is_error: false,
                });
                self.focus(window, cx);
            }
            Err(error) => {
                let text: SharedString = t!("find-keep-save-failed", error = error.as_str()).into();
                self.keep_notice = Some(KeepNotice {
                    text: text.clone(),
                    is_error: true,
                });
                if let Some(popover) = self.keep.as_mut() {
                    popover.saving = false;
                    popover.error = Some(text);
                }
            }
        }
        cx.notify();
    }

    /// Renders the Keep popover and click-outside backdrop when open.
    pub(super) fn keep_popover_overlay(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let popover = self.keep.as_ref()?;
        let t = tokens::current(cx).clone();
        let file_count = self
            .book()
            .read(cx)
            .tab(popover.tab_id)
            .map_or(0, |tab| tab.store.file_count());
        let backdrop = div()
            .id("find-keep-backdrop")
            .absolute()
            .inset_0()
            .bg(transparent_black())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| {
                    cx.stop_propagation();
                    view.dismiss_keep(window, cx);
                }),
            )
            .child(self.keep_card(popover, file_count, &t, cx));
        Some(backdrop.into_any_element())
    }

    fn keep_card(
        &self,
        popover: &KeepPopover,
        file_count: usize,
        t: &Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let title = t!("find-keep-title");
        div()
            .id("find-keep-popover")
            .role(Role::Dialog)
            .aria_label(title.clone())
            .test_support()
            .occlude()
            .absolute()
            .top(px(POPOVER_TOP))
            .right(t.spacing.sm)
            .w(px(POPOVER_WIDTH))
            .rounded(t.radii.md)
            .border_1()
            .border_color(t.colors.line)
            .bg(t.colors.surface)
            .shadow_md()
            .flex()
            .flex_col()
            .gap(t.spacing.xs)
            .p(t.spacing.sm)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|view, _: &keys::RunAgain, window, cx| {
                view.submit_keep(window, cx);
            }))
            .child(
                div()
                    .text_size(t.typography.small)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text)
                    .child(title),
            )
            .child(keep_name_field(&popover.name, t))
            .child(self.keep_kind_row(popover.kind, file_count, t, cx))
            .when_some(popover.error.clone(), |el, msg| {
                el.child(keep_error(msg, t))
            })
            .child(self.keep_actions(popover.saving, t, cx))
    }

    fn keep_kind_row(
        &self,
        selected: KeepKind,
        file_count: usize,
        t: &Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("find-keep-kind-group")
            .role(Role::RadioGroup)
            .aria_label(t!("find-keep-kind-label"))
            .test_support()
            .flex()
            .gap(t.spacing.xs)
            .child(kind_option(
                KindOption {
                    id: "find-keep-kind-search",
                    title: t!("find-keep-saved-search-label"),
                    hint: t!("find-keep-saved-search-hint"),
                    selected: selected == KeepKind::Search,
                },
                t,
                cx.listener(|view, _, window, cx| view.set_keep_kind(KeepKind::Search, window, cx)),
            ))
            .child(kind_option(
                KindOption {
                    id: "find-keep-kind-snapshot",
                    title: t!("find-keep-snapshot-label"),
                    hint: t!("find-keep-snapshot-hint", count = file_count),
                    selected: selected == KeepKind::Snapshot,
                },
                t,
                cx.listener(|view, _, window, cx| {
                    view.set_keep_kind(KeepKind::Snapshot, window, cx);
                }),
            ))
    }

    fn keep_actions(&self, saving: bool, t: &Theme, cx: &Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .justify_end()
            .gap(t.spacing.xs)
            .pt(t.spacing.xxs)
            .child(
                Button::new("find-keep-cancel", t!("find-keep-cancel"))
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.dismiss_keep(window, cx);
                    })),
            )
            .child(
                Button::new("find-keep-save", t!("find-keep-save"))
                    .variant(ButtonVariant::Primary)
                    .disabled(saving)
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.submit_keep(window, cx);
                    })),
            )
    }
}

fn keep_name_field(input: &Entity<TextFieldState>, t: &Theme) -> impl IntoElement {
    let label = t!("find-keep-name-label");
    div()
        .flex()
        .flex_col()
        .gap(t.spacing.xxs)
        .child(
            div()
                .text_size(t.typography.tiny)
                .text_color(t.colors.muted)
                .child(label.clone()),
        )
        .child(TextField::new("find-keep-name", input, label))
}

fn kind_option(
    spec: KindOption,
    t: &Theme,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (bg, border, title_fg) = if spec.selected {
        (t.colors.hover, t.colors.accent, t.colors.accent_text)
    } else {
        (t.surfaces.field, t.colors.line, t.colors.text)
    };
    let hover = t.colors.hover;
    div()
        .id(spec.id)
        .role(Role::RadioButton)
        .aria_label(spec.title.clone())
        .aria_selected(spec.selected)
        .test_support()
        .tab_stop(false)
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(1.))
        .px(t.spacing.sm)
        .py(t.spacing.xs)
        .rounded(t.radii.sm)
        .border_1()
        .border_color(border)
        .bg(bg)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_click(on_click)
        .child(
            div()
                .truncate()
                .text_size(t.typography.tiny)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(title_fg)
                .child(spec.title),
        )
        .child(
            div()
                .truncate()
                .text_size(t.typography.tiny)
                .text_color(t.colors.muted)
                .child(spec.hint),
        )
}

fn keep_error(message: SharedString, t: &Theme) -> impl IntoElement {
    div()
        .id("find-keep-error")
        .role(Role::Alert)
        .aria_label(message.clone())
        .test_support()
        .text_size(t.typography.tiny)
        .text_color(t.find.bad)
        .child(message)
}

fn collect_snapshot_payload(tab: &FindTab) -> SnapshotPayload {
    let mut arena = String::new();
    let folders = (0..tab.store.folder_count())
        .filter_map(|index| {
            u32::try_from(index)
                .ok()
                .and_then(|id| tab.store.folder(id))
        })
        .map(|folder| (folder.root, push_arena(&mut arena, folder.path)))
        .collect();
    let files = (0..tab.store.file_count())
        .filter_map(|index| u32::try_from(index).ok().and_then(|id| tab.store.file(id)))
        .map(|file| (file.folder_id, push_arena(&mut arena, file.name)))
        .collect();
    SnapshotPayload {
        roots: tab.roots.clone(),
        base: tab.base.clone(),
        folders,
        files,
        arena,
    }
}

fn push_arena(arena: &mut String, value: &str) -> Range<usize> {
    let start = arena.len();
    arena.push_str(value);
    start..arena.len()
}

fn resolve_snapshot_paths(payload: &SnapshotPayload) -> Vec<String> {
    let folders: Vec<Option<Location>> = payload
        .folders
        .iter()
        .map(|(root_idx, range)| {
            let root = payload
                .roots
                .get(*root_idx as usize)
                .unwrap_or(&payload.base);
            join_relative(root, payload.arena.get(range.clone())?)
        })
        .collect();
    payload
        .files
        .iter()
        .filter_map(|(folder_id, name_range)| {
            let folder = folders.get(*folder_id as usize)?.as_ref()?;
            let name = payload.arena.get(name_range.clone())?;
            folder
                .join(&ProviderPath::from_text(name))
                .ok()
                .map(|loc| loc.as_str().to_owned())
        })
        .collect()
}

fn run_save_job(job: SaveJob, hooks: &FindHooks) -> Result<SaveSuccess, String> {
    match job {
        SaveJob::Search { name, query, base } => {
            (hooks.save_search)(&name, &query, Some(base.as_str()))?;
            Ok(SaveSuccess {
                kind: KeepKind::Search,
                name,
                count: 0,
            })
        }
        SaveJob::Snapshot {
            name,
            query,
            base,
            payload,
        } => {
            let paths = resolve_snapshot_paths(&payload);
            let count = paths.len();
            (hooks.save_snapshot)(&name, &query, Some(base.as_str()), &paths)?;
            Ok(SaveSuccess {
                kind: KeepKind::Snapshot,
                name,
                count,
            })
        }
    }
}
