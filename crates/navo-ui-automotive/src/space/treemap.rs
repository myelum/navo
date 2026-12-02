use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::base::{TestSupportExt, TestTextExt};
use gpui_kit::{FocusHandle, KeyDownEvent, RenderOnce, Role, StatefulInteractiveElement, relative};
use navo_automotive::space::{KIND_BAR_PX, Kind, Rect, Target, Tile};
use navo_l10n::{t, tr};

use self::palette::{GroupColours, Shade, palette};
use navo_ui::format;
use navo_ui::prelude::*;
use navo_ui::primitives::{IconName, icon};
use navo_ui::tokens::{self, Theme};

mod palette;

const GAP: f32 = 1.;
const SELECTED_WIDTH: f32 = 2.;
const CURSOR_INSET: f64 = 3.;
const CRUMB_CHEVRON: f32 = 12.;

#[derive(Clone, Debug, PartialEq)]
pub struct TreemapPart {
    pub id: u32,
    pub name: SharedString,
    pub by_kind: [u64; Kind::COUNT],
}

#[derive(Clone, Debug, PartialEq)]
pub struct TreemapGroup {
    pub id: u32,
    pub name: SharedString,
    pub by_kind: [u64; Kind::COUNT],
    pub parts: Vec<TreemapPart>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreemapEvent {
    Pick(u32),
}

type OnEvent = Rc<dyn Fn(TreemapEvent, &mut Window, &mut App)>;
type OnDrill = Rc<dyn Fn(u32, &mut Window, &mut App)>;
type OnHover = Rc<dyn Fn(Option<u32>, &mut Window, &mut App)>;
type OnZoomOut = Rc<dyn Fn(&mut Window, &mut App)>;

/// Clickable `All > <Group>` breadcrumb bar shown while drilled into a treemap group.
#[derive(IntoElement)]
pub struct TreemapBreadcrumb {
    group: SharedString,
    on_reset: Option<OnZoomOut>,
}

impl TreemapBreadcrumb {
    /// Creates a breadcrumb bar for `group` whose root target invokes `on_reset`.
    pub fn new(
        group: impl Into<SharedString>,
        on_reset: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            group: group.into(),
            on_reset: Some(Rc::new(on_reset)),
        }
    }

    fn with_handler(group: SharedString, on_reset: Option<OnZoomOut>) -> Self {
        Self { group, on_reset }
    }
}

impl RenderOnce for TreemapBreadcrumb {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let all = tr("space-treemap-all");
        let label = t!(
            "space-treemap-breadcrumb-label",
            group = self.group.to_string()
        );
        let root_button = div()
            .id("treemap-breadcrumb-root")
            .role(Role::Button)
            .aria_label(all.clone())
            .test_support()
            .flex_none()
            .px(t.spacing.xs)
            .py(t.spacing.xxs)
            .rounded(t.radii.xs)
            .text_color(t.colors.accent_text)
            .cursor_pointer()
            .hover(|style| style.bg(t.colors.hover))
            .when_some(self.on_reset, |el, on_reset| {
                el.on_click(move |_, window, cx| on_reset(window, cx))
            })
            .child(all.clone().test_text(all));
        let current = div()
            .id("treemap-breadcrumb-current")
            .role(Role::Label)
            .aria_label(self.group.clone())
            .test_support()
            .min_w_0()
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.colors.text)
            .child(self.group.clone().test_text(self.group));
        div()
            .id("treemap-breadcrumb")
            .role(Role::Group)
            .aria_label(label)
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.spacing.xs)
            .text_size(t.typography.small)
            .child(root_button)
            .child(icon(
                IconName::ChevronRight,
                px(CRUMB_CHEVRON),
                t.colors.muted,
            ))
            .child(current)
    }
}

#[derive(IntoElement)]
pub struct Treemap {
    id: ElementId,
    groups: Rc<[TreemapGroup]>,
    tiles: Rc<[Tile]>,
    total: u64,
    selected: Option<u32>,
    stripped: bool,
    focus: Option<FocusHandle>,
    cursor: Option<u32>,
    breadcrumb: Option<SharedString>,
    on_event: Option<OnEvent>,
    on_drill: Option<OnDrill>,
    on_hover: Option<OnHover>,
    on_zoom_out: Option<OnZoomOut>,
}

impl Treemap {
    pub fn new(id: impl Into<ElementId>, groups: Rc<[TreemapGroup]>, tiles: Rc<[Tile]>) -> Self {
        let total = tiles.iter().map(|tile| tile.value).sum();
        Self {
            id: id.into(),
            groups,
            tiles,
            total,
            selected: None,
            stripped: false,
            focus: None,
            cursor: None,
            breadcrumb: None,
            on_event: None,
            on_drill: None,
            on_hover: None,
            on_zoom_out: None,
        }
    }

    pub fn selected(mut self, group: Option<u32>) -> Self {
        self.selected = group;
        self
    }

    pub fn focus(mut self, focus: Option<FocusHandle>, cursor: Option<u32>) -> Self {
        self.focus = focus;
        self.cursor = cursor;
        self
    }

    pub fn stripped(mut self, stripped: bool) -> Self {
        self.stripped = stripped;
        self
    }

    /// Shows an inline `All > <group>` breadcrumb header inside the standalone treemap.
    pub fn breadcrumb(mut self, group: Option<SharedString>) -> Self {
        self.breadcrumb = group;
        self
    }

    pub fn on_event(mut self, f: impl Fn(TreemapEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_event = Some(Rc::new(f));
        self
    }

    /// Fires when a tile is double-clicked to drill down into its children.
    pub fn on_drill(mut self, f: impl Fn(u32, &mut Window, &mut App) + 'static) -> Self {
        self.on_drill = Some(Rc::new(f));
        self
    }

    /// Fires when the pointer enters or leaves a treemap tile.
    pub fn on_hover(mut self, f: impl Fn(Option<u32>, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Rc::new(f));
        self
    }

    /// Fires when zooming out via breadcrumb click or Escape/Backspace in standalone mode.
    pub fn on_zoom_out(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_zoom_out = Some(Rc::new(f));
        self
    }
}

fn shade_of(
    t: &Theme,
    tile: &Tile,
    (colours, rank): (Option<&GroupColours>, Option<usize>),
) -> Shade {
    if matches!(tile.target, Target::More { .. }) {
        return Shade {
            bg: t.mem.free,
            ink: t.colors.muted,
        };
    }
    match (colours, rank) {
        (Some(colours), Some(rank)) => colours.part(rank),
        (Some(colours), None) => colours.base(),
        (None, _) => Shade {
            bg: t.mem.other.tint,
            ink: t.mem.other.text,
        },
    }
}

fn group_index(groups: &[TreemapGroup], id: u32) -> Option<usize> {
    groups.iter().position(|group| group.id == id)
}

fn pick_of(tile: &Tile) -> Option<u32> {
    match tile.target {
        Target::Item(id) => Some(id),
        Target::More { .. } => None,
    }
}

fn share(value: u64, total: u64) -> String {
    let percent = if total == 0 {
        0.
    } else {
        value as f64 * 100. / total as f64
    };
    t!("viewer-space-share", percent = format!("{percent:.1}"))
}

fn caption(tile: &Tile, name: &str, total: u64) -> Option<(String, String)> {
    tile.text.then(|| {
        let detail = format!(
            "{} · {}",
            format::size(tile.value),
            share(tile.value, total)
        );
        (name.to_owned(), detail)
    })
}

fn inner_name(name: String, parent: &str) -> Option<String> {
    (name != parent).then_some(name)
}

fn place(rect: Rect) -> Div {
    div()
        .absolute()
        .left(px(rect.x as f32))
        .top(px(rect.y as f32))
        .w(px((rect.w as f32 - GAP).max(0.)))
        .h(px((rect.h as f32 - GAP).max(0.)))
        .overflow_hidden()
}

fn selection_outline(t: &Theme, rect: Rect) -> Div {
    let width = f64::from(SELECTED_WIDTH);
    place(Rect::new(
        rect.x - width,
        rect.y - width,
        rect.w + 2. * width,
        rect.h + 2. * width,
    ))
    .border(px(SELECTED_WIDTH))
    .border_color(t.colors.accent)
    .rounded(t.radii.xs)
}

fn label(t: &Theme, color: Hsla, (name, detail): (String, String), detail_line: bool) -> Div {
    let head = div()
        .truncate()
        .text_size(t.typography.small)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(name);
    let body = div().flex().flex_col().px(t.spacing.sm).py(t.spacing.xs);
    if detail_line {
        body.child(head).child(
            div()
                .truncate()
                .text_size(t.typography.tiny)
                .text_color(color)
                .child(detail),
        )
    } else {
        body.child(head)
    }
}

fn kind_bar(t: &Theme, rect: Rect, by_kind: &[u64; Kind::COUNT]) -> Div {
    let total: u64 = by_kind.iter().sum();
    let kinds = t.mem.kinds();
    let bar = div()
        .absolute()
        .left_0()
        .bottom_0()
        .w_full()
        .h(px(KIND_BAR_PX as f32))
        .flex();
    if total == 0 || rect.h < f64::from(2. * KIND_BAR_PX as f32) {
        return bar;
    }
    by_kind
        .iter()
        .zip(kinds)
        .filter(|(bytes, _)| **bytes > 0)
        .fold(bar, |bar, (bytes, (_, kind))| {
            bar.child(
                div()
                    .h_full()
                    .w(relative(*bytes as f32 / total as f32))
                    .bg(kind.strong),
            )
        })
}

fn part_of(group: Option<&TreemapGroup>, id: u32) -> Option<&TreemapPart> {
    group?.parts.iter().find(|part| part.id == id)
}

fn name_of(tile: &Tile, group: Option<&TreemapGroup>, inner: bool) -> String {
    match (tile.target, group) {
        (Target::More { count }, _) => t!("viewer-space-more", count = count as i64),
        (Target::Item(id), group) if inner => part_of(group, id)
            .map(|part| part.name.to_string())
            .unwrap_or_default(),
        (_, Some(group)) if !inner => group.name.to_string(),
        _ => String::new(),
    }
}

struct Parent<'a> {
    group: Option<&'a TreemapGroup>,
    colours: Option<&'a GroupColours>,
    origin: Rect,
    name: &'a str,
}

impl Treemap {
    fn tile(
        &self,
        t: &Theme,
        tile: &Tile,
        (group, colours): (Option<&TreemapGroup>, Option<&GroupColours>),
    ) -> impl IntoElement + Styled + use<> {
        let more = matches!(tile.target, Target::More { .. });
        let shade = shade_of(t, tile, (colours, None));
        let name = name_of(tile, group, false);
        let nested = !tile.inner.is_empty();
        let mut cell = place(tile.rect).bg(shade.bg).rounded(t.radii.xs);
        if more {
            cell = cell.border_1().border_color(t.mem.free_line);
        }
        if let Some(text) = caption(tile, &name, self.total) {
            cell = cell.child(label(t, shade.ink, text, !nested));
        }
        if let (Some(group), false) = (group, more) {
            cell = cell.child(kind_bar(t, tile.rect, &group.by_kind));
        }
        let parent = Parent {
            group,
            colours,
            origin: tile.rect,
            name: &name,
        };
        let cell = tile
            .inner
            .iter()
            .enumerate()
            .fold(cell, |cell, (rank, inner)| {
                cell.child(self.inner_tile(t, inner, (&parent, rank)))
            });
        let id = pick_of(tile).map_or(usize::MAX, |id| id as usize);
        let described = format!(
            "{name}, {} · {}",
            format::size(tile.value),
            share(tile.value, self.total)
        );
        let on_event = self.on_event.clone();
        let on_drill = self.on_drill.clone();
        let on_hover = self.on_hover.clone();
        let cell = cell
            .id(("treemap-tile", id))
            .role(Role::Button)
            .aria_label(described)
            .test_support();
        let Some(tile_id) = pick_of(tile) else {
            return cell;
        };
        attach_tile_events(cell, tile_id, (on_event, on_drill, on_hover))
    }

    fn inner_tile(&self, t: &Theme, tile: &Tile, (parent, rank): (&Parent<'_>, usize)) -> Div {
        let shade = shade_of(t, tile, (parent.colours, Some(rank)));
        let local = Rect::new(
            tile.rect.x - parent.origin.x,
            tile.rect.y - parent.origin.y,
            tile.rect.w,
            tile.rect.h,
        );
        let mut cell = place(local).bg(shade.bg).rounded(t.radii.xs);
        let name = inner_name(name_of(tile, parent.group, true), parent.name);
        if let Some(text) = name.and_then(|name| caption(tile, &name, self.total)) {
            cell = cell.child(label(t, shade.ink, text, true));
        }
        match tile.target {
            Target::More { .. } => cell.border_1().border_color(t.mem.free_line),
            Target::Item(id) => match part_of(parent.group, id) {
                Some(part) => cell.child(kind_bar(t, local, &part.by_kind)),
                None => cell,
            },
        }
    }
}

fn attach_tile_events(
    cell: gpui_kit::base::ObservedElement<gpui_kit::Stateful<Div>>,
    id: u32,
    (on_event, on_drill, on_hover): (Option<OnEvent>, Option<OnDrill>, Option<OnHover>),
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<Div>> {
    let cell = cell.cursor_pointer().on_click(move |event, window, cx| {
        dispatch_tile_click(
            event.click_count(),
            id,
            (on_event.as_ref(), on_drill.as_ref()),
            window,
            cx,
        );
    });
    match on_hover {
        Some(hover) => cell.on_hover(move |hovered, window, cx| {
            hover(hovered.then_some(id), window, cx);
        }),
        None => cell,
    }
}

fn dispatch_tile_click(
    clicks: usize,
    id: u32,
    (on_event, on_drill): (Option<&OnEvent>, Option<&OnDrill>),
    window: &mut Window,
    cx: &mut App,
) {
    if clicks >= 2
        && let Some(drill) = on_drill
    {
        drill(id, window, cx);
    } else {
        emit(on_event, TreemapEvent::Pick(id), window, cx);
    }
}

fn emit(on_event: Option<&OnEvent>, event: TreemapEvent, window: &mut Window, cx: &mut App) {
    if let Some(f) = on_event {
        f(event, window, cx);
    }
}

impl Treemap {
    fn cursor_ring(&self, t: &Theme, window: &Window) -> Option<Div> {
        self.focus
            .as_ref()
            .filter(|focus| focus.is_focused(window))?;
        let tile = self
            .tiles
            .iter()
            .find(|tile| self.cursor.is_some() && pick_of(tile) == self.cursor)?;
        let inset = CURSOR_INSET.min(tile.rect.w / 2.).min(tile.rect.h / 2.);
        let rect = Rect::new(
            tile.rect.x + inset,
            tile.rect.y + inset,
            tile.rect.w - 2. * inset,
            tile.rect.h - 2. * inset,
        );
        Some(
            place(rect)
                .rounded(t.radii.xs)
                .border(px(SELECTED_WIDTH))
                .border_color(t.colors.accent),
        )
    }
}

fn handle_zoom_out_key(event: &KeyDownEvent, zoom: &OnZoomOut, window: &mut Window, cx: &mut App) {
    if is_zoom_out_key(event) {
        cx.stop_propagation();
        zoom(window, cx);
    }
}

fn is_zoom_out_key(event: &KeyDownEvent) -> bool {
    let ks = &event.keystroke;
    !ks.modifiers.control
        && !ks.modifiers.alt
        && !ks.modifiers.platform
        && !ks.modifiers.shift
        && matches!(ks.key.as_str(), "escape" | "backspace")
}

impl RenderOnce for Treemap {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let breadcrumb = self.breadcrumb.clone();
        let on_zoom_out = self.on_zoom_out.clone();
        let root = div()
            .id(self.id.clone())
            .relative()
            .size_full()
            .overflow_hidden()
            .when_some(self.focus.clone(), |root, focus| {
                root.track_focus(&focus)
                    .key_context(super::keys::TREEMAP_CONTEXT)
            });
        if self.stripped {
            return root
                .flex()
                .items_center()
                .justify_center()
                .p(t.spacing.xl)
                .text_size(t.typography.small)
                .text_color(t.colors.muted)
                .child(t!("viewer-space-stripped"))
                .into_any_element();
        }
        let by_id: HashMap<u32, &TreemapGroup> =
            self.groups.iter().map(|group| (group.id, group)).collect();
        let colours = palette(self.groups.len(), t.mode);
        let tiles = self.tiles.iter().map(|tile| {
            let id = pick_of(tile);
            let group = id.and_then(|id| by_id.get(&id).copied());
            let hue = id.and_then(|id| colours.get(group_index(&self.groups, id)?));
            self.tile(&t, tile, (group, hue))
        });
        let outline = self
            .tiles
            .iter()
            .find(|tile| pick_of(tile) == self.selected && self.selected.is_some());
        let ring = self.cursor_ring(&t, window);
        let canvas = root
            .children(tiles)
            .when_some(outline, |root, tile| {
                root.child(selection_outline(&t, tile.rect))
            })
            .children(ring);
        let Some(group_name) = breadcrumb else {
            return canvas.into_any_element();
        };
        let key_zoom = on_zoom_out.clone();
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(t.spacing.xs)
            .when_some(key_zoom, |el, zoom| {
                el.on_key_down(move |event, window, cx| {
                    handle_zoom_out_key(event, &zoom, window, cx);
                })
            })
            .child(TreemapBreadcrumb::with_handler(group_name, on_zoom_out))
            .child(div().relative().flex_1().min_h_0().child(canvas))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
