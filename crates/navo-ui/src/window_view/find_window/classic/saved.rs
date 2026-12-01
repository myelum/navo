//! Saved tab for Classic Find: background loading from `hooks.saved`, Load into `ClassicForm`,
//! Delete via `hooks.delete_saved`, and Save current via `hooks.save_search`.

use gpui_kit::base::TestSupportExt;
use gpui_kit::{Role, Task};
use navo_core::Location;
use navo_core::find::FindQuery;
use navo_l10n::t;

use super::{ClassicOverlay, ClassicTab};
use crate::find_results::classic::ClassicForm;
use crate::prelude::*;
use crate::primitives::{Button, ButtonVariant, IconName, TextField, icon};
use crate::tokens::Theme;
use crate::window_view::NavoWindow;
use crate::window_view::search_hooks::SavedSearch;

/// Status or error message shown inside the Saved tab after Save or Delete.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SavedNotice {
    pub(super) text: SharedString,
    pub(super) is_error: bool,
}

/// Completed background save-search result paired with its generation guard.
struct SaveDone {
    generation: u64,
    name: String,
    outcome: Result<Vec<SavedSearch>, String>,
}

/// Async state for the Classic Find Saved tab; dropping it cancels any active background task.
#[derive(Default)]
pub(super) struct SavedState {
    pub(super) items: Vec<SavedSearch>,
    pub(super) loading: bool,
    pub(super) busy: bool,
    pub(super) notice: Option<SavedNotice>,
    generation: u64,
    task: Option<Task<()>>,
}

impl SavedState {
    fn next_gen(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.task = None;
        self.generation
    }
}

impl NavoWindow {
    /// Loads saved searches from `hooks.saved` on the background executor with generation guard.
    pub(super) fn load_classic_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved_hook = self.find.hooks().saved.clone();
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        let generation = open.saved.next_gen();
        open.saved.loading = true;
        open.saved.task = Some(cx.spawn_in(window, async move |this, cx| {
            let items = cx
                .background_executor()
                .spawn(async move { saved_hook() })
                .await;
            let _ = this.update_in(cx, |view, _, cx| {
                view.finish_classic_saved_load(generation, items, cx);
            });
        }));
        cx.notify();
    }

    fn finish_classic_saved_load(
        &mut self,
        generation: u64,
        items: Vec<SavedSearch>,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        if open.saved.generation != generation {
            return;
        }
        open.saved.loading = false;
        open.saved.task = None;
        open.saved.items = items;
        cx.notify();
    }

    /// Loads `saved` into [`ClassicForm`] via `from_query`, fills inputs, and switches to General.
    fn apply_classic_saved(
        &mut self,
        saved: SavedSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = FindQuery::parse(&saved.query);
        let mut form = ClassicForm::from_query(&query);
        let saved_base = saved.base.filter(|text| !text.trim().is_empty());
        if form.folders.is_empty()
            && let Some(base) = saved_base.as_ref()
        {
            form.folders.push(base.clone());
        }
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        if let Some(loc) = saved_base.as_deref().and_then(|b| Location::new(b).ok()) {
            open.base = loc;
        }
        open.inputs.fill_from_form(&form, window, cx);
        open.form = form;
        open.depth_error = None;
        open.errors = open.form.to_query().err().unwrap_or_default();
        self.select_classic_tab(ClassicTab::General, window, cx);
    }

    /// Deletes a saved search by `id` on the background executor and refreshes the list.
    fn delete_classic_saved(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let hooks = self.find.hooks().clone();
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        if open.saved.busy {
            return;
        }
        let generation = open.saved.next_gen();
        open.saved.busy = true;
        open.saved.notice = None;
        open.saved.task = Some(cx.spawn_in(window, async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    (hooks.delete_saved)(id)?;
                    Ok::<Vec<SavedSearch>, String>((hooks.saved)())
                })
                .await;
            let _ = this.update_in(cx, |view, _, cx| {
                let ok_msg = t!("find-classic-saved-deleted").into();
                view.finish_classic_saved_mutation(generation, outcome, ok_msg, cx);
            });
        }));
        cx.notify();
    }

    /// Validates and saves the current Classic Find query on the background executor.
    pub(super) fn save_current_classic_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_classic_form(cx);
        let hooks = self.find.hooks().clone();
        let Some((name, query, base)) = self.prepare_classic_save(cx) else {
            return;
        };
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        let generation = open.saved.next_gen();
        open.saved.busy = true;
        open.saved.notice = None;
        let saved_name = name.clone();
        open.saved.task = Some(cx.spawn_in(window, async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    (hooks.save_search)(&name, &query, Some(base.as_str()))?;
                    Ok::<Vec<SavedSearch>, String>((hooks.saved)())
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.finish_classic_saved_save(
                    SaveDone {
                        generation,
                        name: saved_name,
                        outcome,
                    },
                    window,
                    cx,
                );
            });
        }));
        cx.notify();
    }

    fn finish_classic_saved_save(
        &mut self,
        done: SaveDone,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if done.outcome.is_ok()
            && let Some(open) = self.find.classic.as_ref()
            && open.saved.generation == done.generation
        {
            open.inputs
                .save_name
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        let ok_msg = t!("find-classic-saved-ok", name = done.name.as_str()).into();
        self.finish_classic_saved_mutation(done.generation, done.outcome, ok_msg, cx);
    }

    fn prepare_classic_save(&mut self, cx: &mut Context<Self>) -> Option<(String, String, String)> {
        let open = self.find.classic.as_mut()?;
        if open.saved.busy {
            return None;
        }
        if open.depth_error.is_some() || !open.errors.is_empty() {
            open.saved.notice = Some(SavedNotice {
                text: t!("find-classic-save-invalid").into(),
                is_error: true,
            });
            cx.notify();
            return None;
        }
        let query = open.form.to_text();
        let typed = open.inputs.save_name.read(cx).value().trim().to_owned();
        let name = if typed.is_empty() {
            query.trim().to_owned()
        } else {
            typed
        };
        if name.is_empty() {
            open.saved.notice = Some(SavedNotice {
                text: t!("find-classic-save-name-empty").into(),
                is_error: true,
            });
            cx.notify();
            return None;
        }
        Some((name, query, open.base.as_str().to_owned()))
    }

    fn finish_classic_saved_mutation(
        &mut self,
        generation: u64,
        outcome: Result<Vec<SavedSearch>, String>,
        success_text: SharedString,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        if open.saved.generation != generation {
            return;
        }
        open.saved.busy = false;
        open.saved.loading = false;
        open.saved.task = None;
        match outcome {
            Ok(items) => {
                open.saved.items = items;
                open.saved.notice = Some(SavedNotice {
                    text: success_text,
                    is_error: false,
                });
            }
            Err(error) => {
                open.saved.notice = Some(SavedNotice {
                    text: t!("find-classic-saved-failed", error = error.as_str()).into(),
                    is_error: true,
                });
            }
        }
        cx.notify();
    }

    /// Renders the Saved tab: Save current query bar, status notice, and saved searches list.
    pub(super) fn classic_saved_tab(
        &self,
        open: &ClassicOverlay,
        t: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .id("find-classic-saved-pane")
            .flex()
            .flex_col()
            .gap(t.spacing.md)
            .child(self.classic_save_bar(open, t, cx))
            .when_some(open.saved.notice.clone(), |col, notice| {
                col.child(saved_notice_banner(&notice, t))
            })
            .child(self.classic_saved_list(&open.saved, t, cx))
            .into_any_element()
    }

    fn classic_save_bar(&self, open: &ClassicOverlay, t: &Theme, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(t.spacing.xxs)
            .child(
                div()
                    .text_size(t.typography.small)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text)
                    .child(t!("find-classic-save-name-label")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.spacing.xs)
                    .child(div().flex_1().min_w_0().child(TextField::new(
                        "find-classic-save-name",
                        &open.inputs.save_name,
                        t!("find-classic-save-name-label"),
                    )))
                    .child(
                        Button::new("find-classic-save-btn", t!("find-classic-save-btn"))
                            .variant(ButtonVariant::Secondary)
                            .disabled(open.saved.busy)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.save_current_classic_search(window, cx);
                            })),
                    ),
            )
    }

    fn classic_saved_list(&self, saved: &SavedState, t: &Theme, cx: &Context<Self>) -> Div {
        let mut col = div().flex().flex_col().gap(t.spacing.xs).child(
            div()
                .text_size(t.typography.small)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text)
                .child(t!("find-classic-saved-list-label")),
        );
        if saved.loading {
            return col.child(
                div()
                    .text_size(t.typography.small)
                    .text_color(t.colors.muted)
                    .child(t!("find-classic-saved-loading")),
            );
        }
        if saved.items.is_empty() {
            return col.child(
                div()
                    .text_size(t.typography.small)
                    .text_color(t.colors.muted)
                    .child(t!("find-classic-saved-empty")),
            );
        }
        for item in &saved.items {
            col = col.child(self.classic_saved_row(item, saved.busy, t, cx));
        }
        col
    }

    fn classic_saved_row(
        &self,
        item: &SavedSearch,
        busy: bool,
        t: &Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let row_key = usize::try_from(item.id).unwrap_or(0);
        let load_item = item.clone();
        let delete_id = item.id;
        div()
            .id(("find-classic-saved-row", row_key))
            .role(Role::ListItem)
            .aria_label(item.name.clone())
            .test_support()
            .flex()
            .items_center()
            .justify_between()
            .gap(t.spacing.sm)
            .px(t.spacing.sm)
            .py(t.spacing.xs)
            .rounded(t.radii.sm)
            .border_1()
            .border_color(t.colors.line)
            .bg(t.surfaces.field)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(t.typography.small)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.colors.text)
                            .child(item.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family(t.typography.mono_font.clone())
                            .text_size(t.typography.tiny)
                            .text_color(t.colors.muted)
                            .child(item.query.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(t.spacing.xs)
                    .child(
                        Button::new(
                            ("find-classic-saved-load", row_key),
                            t!("find-classic-saved-load"),
                        )
                        .variant(ButtonVariant::Secondary)
                        .disabled(busy)
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.apply_classic_saved(load_item.clone(), window, cx);
                            },
                        )),
                    )
                    .child(
                        Button::new(
                            ("find-classic-saved-delete", row_key),
                            t!("find-classic-saved-delete"),
                        )
                        .variant(ButtonVariant::Ghost)
                        .disabled(busy)
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.delete_classic_saved(delete_id, window, cx);
                            },
                        )),
                    ),
            )
    }
}

fn saved_notice_banner(notice: &SavedNotice, t: &Theme) -> impl IntoElement {
    let (role, glyph, accent) = if notice.is_error {
        (Role::Alert, IconName::TriangleAlert, t.find.bad)
    } else {
        (Role::Status, IconName::CircleCheck, t.colors.accent)
    };
    div()
        .id("find-classic-saved-notice")
        .role(role)
        .aria_label(notice.text.clone())
        .test_support()
        .flex()
        .items_center()
        .gap(t.spacing.xs)
        .px(t.spacing.sm)
        .py(t.spacing.xs)
        .rounded(t.radii.sm)
        .border_1()
        .border_color(accent)
        .bg(t.surfaces.field)
        .text_size(t.typography.small)
        .text_color(t.colors.text)
        .child(icon(glyph, t.spacing.icon, accent))
        .child(notice.text.clone())
}
