use std::collections::HashMap;

use gpui_kit::{EntityId, WeakEntity};
use navo_core::PaneId;

use super::NavoWindow;
use crate::prelude::*;
use crate::tokens;

#[derive(Clone, Copy)]
pub(super) enum Part {
    Title,
    Pane(PaneId),
}

pub(super) struct CachedPart {
    owner: WeakEntity<NavoWindow>,
    part: Part,
}

pub(super) struct CachedViews {
    title: Entity<CachedPart>,
    panes: HashMap<PaneId, Entity<CachedPart>>,
}

fn cached(view: &Entity<CachedPart>, mut layout: Div) -> AnyElement {
    #[cfg(debug_assertions)]
    if std::env::var_os("NAVO_NO_VIEW_CACHE").is_some_and(|value| value == "1") {
        return view.clone().into_any_element();
    }
    view.clone()
        .cached(layout.style().clone())
        .into_any_element()
}

impl CachedViews {
    pub(super) fn new(cx: &mut Context<NavoWindow>) -> Self {
        Self {
            title: Self::part(Part::Title, cx),
            panes: HashMap::new(),
        }
    }

    fn part(part: Part, cx: &mut Context<NavoWindow>) -> Entity<CachedPart> {
        let owner = cx.weak_entity();
        cx.new(|_| CachedPart { owner, part })
    }

    /// The entity ids of the cached pane views.
    pub(super) fn pane_ids(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.panes.values().map(Entity::entity_id)
    }

    pub(super) fn title(&self, cx: &App) -> AnyElement {
        cached(
            &self.title,
            div()
                .h(tokens::current(cx).spacing.header_height)
                .flex_none(),
        )
    }

    /// Marks the cached title bar dirty so trailing controls (e.g. Terminal button) repaint.
    pub(super) fn refresh_title(&self, cx: &mut App) {
        self.title.update(cx, |_, cx| cx.notify());
    }

    /// Marks only `pane`'s cached view dirty for the current frame; returns false before first render.
    pub(super) fn refresh_pane(&self, pane: PaneId, cx: &mut App) -> bool {
        let Some(child) = self.panes.get(&pane) else {
            return false;
        };
        child.update(cx, |_, cx| cx.notify());
        true
    }
}

impl NavoWindow {
    pub(super) fn cached_pane(&mut self, pane: PaneId, cx: &mut Context<Self>) -> AnyElement {
        let child = self
            .cached
            .panes
            .entry(pane)
            .or_insert_with(|| CachedViews::part(Part::Pane(pane), cx));
        cached(child, div().size_full())
    }

    /// Marks the cached title bar and every active pane dirty for the current frame.
    pub(super) fn refresh_cached(&mut self, cx: &mut Context<Self>) {
        self.cached.title.update(cx, |_, cx| cx.notify());
        let panes = self.panes();
        self.cached.panes.retain(|pane, _| panes.contains(pane));
        for child in self.cached.panes.values() {
            child.update(cx, |_, cx| cx.notify());
        }
    }
}

impl Render for CachedPart {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        super::tests::mouse_cost::note_child_render(self.part);
        let part = self.part;
        self.owner
            .update(cx, |owner, cx| match part {
                Part::Title => owner.title_bar(window, cx).into_any_element(),
                Part::Pane(pane) => owner.pane_view(pane, window, cx),
            })
            .unwrap_or_else(|_| div().into_any_element())
    }
}
