//! Right-click context menu for the built-in terminal grid: Copy, Paste, Select all, Clear.

use std::rc::Rc;

use gpui_kit::base::Button as BaseButton;
use gpui_kit::{Anchor, Entity, Pixels, Point, Role, anchored, deferred};

use crate::prelude::*;
use crate::primitives::popup_menu::{ChooseHandler, Keys, PopupMenu, choose, wire_keys};
use crate::primitives::{IconName, Kbd, icon};
use crate::tokens::{self, Theme};

const MENU_WIDTH: f32 = 220.0;
const ROW_HEIGHT: f32 = 30.0;
const ICON_SIZE: f32 = 14.0;

type Callback = Rc<dyn Fn(&mut Window, &mut App)>;

/// State required to render the terminal grid context menu.
pub(crate) struct ContextMenuModel {
    pub menu: Entity<PopupMenu>,
    pub position: Point<Pixels>,
    pub has_selection: bool,
}

/// Action callbacks wired to the four terminal context menu entries.
pub(crate) struct ContextMenuActions {
    pub on_copy: Callback,
    pub on_paste: Callback,
    pub on_select_all: Callback,
    pub on_clear: Callback,
}

/// Renders the anchored terminal context menu (`Copy`, `Paste`, `Select all`, `Clear`).
pub(crate) fn render_context_menu(
    model: ContextMenuModel,
    actions: ContextMenuActions,
    cx: &App,
) -> AnyElement {
    let t = tokens::current(cx);
    let selected = model.menu.read(cx).selected;
    let has_selection = model.has_selection;
    let on_choose = build_choose_handler(has_selection, actions);

    let items = [
        MenuEntry {
            id: "terminal-ctx-copy",
            icon: IconName::Copy,
            label: SharedString::from(navo_l10n::tr("terminal-menu-copy")),
            keys: Some("ctrl-shift-c"),
            disabled: !has_selection,
        },
        MenuEntry {
            id: "terminal-ctx-paste",
            icon: IconName::FileText,
            label: SharedString::from(navo_l10n::tr("terminal-menu-paste")),
            keys: Some("ctrl-shift-v"),
            disabled: false,
        },
        MenuEntry {
            id: "terminal-ctx-select-all",
            icon: IconName::Frame,
            label: SharedString::from(navo_l10n::tr("terminal-menu-select-all")),
            keys: None,
            disabled: false,
        },
        MenuEntry {
            id: "terminal-ctx-clear",
            icon: IconName::Ban,
            label: SharedString::from(navo_l10n::tr("terminal-menu-clear")),
            keys: None,
            disabled: false,
        },
    ];

    let rows: Vec<AnyElement> = items
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            render_row(
                entry,
                RowState {
                    index,
                    is_selected: index == selected,
                    menu: model.menu.clone(),
                    on_choose: Rc::clone(&on_choose),
                },
                t,
            )
        })
        .collect();

    let keys = Keys {
        state: model.menu,
        count: 4,
        on_choose,
    };
    let panel = wire_keys(div().id("terminal-context-menu"), keys, cx)
        .role(Role::Menu)
        .aria_label(navo_l10n::tr("terminal-menu-label"))
        .occlude()
        .flex()
        .flex_col()
        .w(px(MENU_WIDTH))
        .p(t.spacing.xs)
        .rounded(t.radii.md)
        .border_1()
        .border_color(t.colors.line)
        .bg(t.surfaces.sheet)
        .shadow(t.shadows.menu.clone())
        .text_color(t.colors.text)
        .text_size(t.typography.small)
        .children(rows);

    deferred(
        anchored()
            .anchor(Anchor::TopLeft)
            .position(model.position)
            .snap_to_window_with_margin(px(8.0))
            .child(panel),
    )
    .with_priority(1)
    .into_any_element()
}

fn build_choose_handler(has_selection: bool, actions: ContextMenuActions) -> ChooseHandler {
    Rc::new(move |index, window, cx| match index {
        0 if has_selection => (actions.on_copy)(window, cx),
        1 => (actions.on_paste)(window, cx),
        2 => (actions.on_select_all)(window, cx),
        3 => (actions.on_clear)(window, cx),
        _ => {}
    })
}

struct MenuEntry {
    id: &'static str,
    icon: IconName,
    label: SharedString,
    keys: Option<&'static str>,
    disabled: bool,
}

struct RowState {
    index: usize,
    is_selected: bool,
    menu: Entity<PopupMenu>,
    on_choose: ChooseHandler,
}

fn render_row(entry: MenuEntry, state: RowState, theme: &Theme) -> AnyElement {
    let highlight = state.is_selected && !entry.disabled;
    let resolved = theme.selected_content(highlight);
    let t = &resolved;
    let hover = if highlight && t.is_contrast {
        t.colors.selection
    } else {
        t.colors.hover
    };
    let ink = if entry.disabled {
        t.colors.faint
    } else if highlight {
        t.colors.on_selection
    } else {
        t.colors.text
    };
    let glyph_color = if entry.disabled {
        t.colors.faint
    } else {
        t.colors.muted
    };
    let kbd = entry
        .keys
        .and_then(|keys| Kbd::new(("terminal-ctx-kbd", state.index), keys));
    let index = state.index;
    let menu = state.menu;
    let on_choose = state.on_choose;

    BaseButton::new(entry.id)
        .role(Role::MenuItem)
        .disabled(entry.disabled)
        .focusable(false)
        .accessibility_label(entry.label.clone())
        .flex()
        .items_center()
        .gap(t.spacing.sm)
        .h(px(ROW_HEIGHT))
        .px(t.spacing.sm)
        .rounded(t.radii.sm)
        .text_color(ink)
        .when(highlight, |d| d.bg(t.colors.selection))
        .when(!entry.disabled, |d| {
            d.cursor_pointer().hover(move |style| style.bg(hover))
        })
        .on_click(move |_, window, cx| choose(&menu, (index, &on_choose), window, cx))
        .child(icon(entry.icon, px(ICON_SIZE), glyph_color))
        .child(div().flex_1().min_w_0().truncate().child(entry.label))
        .children(kbd)
        .into_any_element()
}
