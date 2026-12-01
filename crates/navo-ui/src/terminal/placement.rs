//! Built-in terminal placement state, header switcher controls, and pop-out opacity helper.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::{Hsla, Role};
use navo_store::TerminalCursor;
use navo_term::grid::CursorShape;

use crate::prelude::*;
use crate::primitives::{Button, ButtonVariant, IconName, Tooltip, icon};
use crate::tokens::{TerminalScheme, Theme};

/// Default docked side-panel width in logical pixels (SPEC / NV13j).
pub const DEFAULT_SIDE_WIDTH: u16 = 440;
/// Minimum docked side-panel width in logical pixels.
pub const MIN_SIDE_WIDTH: Pixels = px(320.0);
/// Window width below which the side panel stacks under the active pane (SPEC / NV13j).
pub const SIDE_STACK_BELOW: Pixels = px(760.0);

const SWITCH_BTN_SIZE: f32 = 24.0;
const SWITCH_ICON_SIZE: f32 = 13.0;

type Callback = Rc<dyn Fn(&mut Window, &mut App)>;
pub(crate) type PlacementHandler = Rc<dyn Fn(TerminalPlacement, &mut Window, &mut App)>;

/// Where the built-in terminal view is hosted while keeping the same live sessions (D161.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TerminalPlacement {
    /// Bottom drawer spanning the file panes.
    #[default]
    Drawer,
    /// Docked side panel beside the file panes (stacks below [`SIDE_STACK_BELOW`]).
    Side,
    /// Popped-out normal GPUI window with its own title bar.
    Window,
}

impl TerminalPlacement {
    /// Cycles `Drawer -> Side -> Window -> Drawer` (`Ctrl+Shift+M`).
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Drawer => Self::Side,
            Self::Side => Self::Window,
            Self::Window => Self::Drawer,
        }
    }
}

/// Visual appearance settings mirrored from Settings → Terminal onto a live [`super::TerminalDrawer`].
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalAppearance {
    pub font: SharedString,
    pub font_size: u16,
    pub line_height: f32,
    pub cursor: TerminalCursor,
    pub blink: bool,
    pub scheme: TerminalScheme,
    pub keep_readable: bool,
    pub padding: u16,
}

impl Default for TerminalAppearance {
    fn default() -> Self {
        Self {
            font: SharedString::new_static(navo_store::Terminal::DEFAULT_FONT),
            font_size: 13,
            line_height: 1.4,
            cursor: TerminalCursor::Block,
            blink: true,
            scheme: TerminalScheme::Navo,
            keep_readable: true,
            padding: 8,
        }
    }
}

impl TerminalAppearance {
    /// Converts the stored cursor choice into the grid's [`CursorShape`].
    #[must_use]
    pub const fn cursor_shape(&self) -> CursorShape {
        match self.cursor {
            TerminalCursor::Block => CursorShape::Block,
            TerminalCursor::Bar => CursorShape::Bar,
            TerminalCursor::Underline => CursorShape::Underline,
        }
    }
}

/// Applies `opacity_pct` (`30..=100`) to the terminal background for the pop-out window only.
///
/// High-contrast themes and values `>= 100` stay fully opaque.
#[must_use]
pub fn popout_background(base: Hsla, opacity_pct: u16, is_contrast: bool) -> Hsla {
    if is_contrast || opacity_pct >= 100 {
        return base;
    }
    let alpha = f32::from(opacity_pct.clamp(30, 100)) / 100.0;
    base.opacity(alpha)
}

/// Renders the segmented placement switcher (`Drawer`, `Side`, `Window`) in the terminal header.
pub(crate) fn render_placement_switcher(
    current: TerminalPlacement,
    on_pick: PlacementHandler,
    t: &Theme,
) -> AnyElement {
    let options = [
        (
            TerminalPlacement::Drawer,
            "terminal-place-drawer",
            IconName::PanelBottom,
            "terminal-place-drawer",
        ),
        (
            TerminalPlacement::Side,
            "terminal-place-side",
            IconName::PanelRight,
            "terminal-place-side",
        ),
        (
            TerminalPlacement::Window,
            "terminal-place-window",
            IconName::AppWindow,
            "terminal-place-window",
        ),
    ];

    let buttons = options.into_iter().map(|(target, id, glyph, label_key)| {
        let is_active = target == current;
        let label = SharedString::from(navo_l10n::tr(label_key));
        let tip = label.clone();
        let on_pick = Rc::clone(&on_pick);
        let hover = t.colors.hover;
        let tint = if is_active {
            t.colors.accent_text
        } else {
            t.colors.muted
        };

        div()
            .id(id)
            .role(Role::RadioButton)
            .aria_label(label)
            .aria_selected(is_active)
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(SWITCH_BTN_SIZE))
            .rounded(t.radii.sm)
            .cursor_pointer()
            .when(is_active, |el| {
                el.bg(t.surfaces.sheet)
                    .border_1()
                    .border_color(t.colors.accent)
            })
            .when(!is_active, |el| el.hover(move |s| s.bg(hover)))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(move |_, window, cx| on_pick(target, window, cx))
            .child(icon(glyph, px(SWITCH_ICON_SIZE), tint))
    });

    div()
        .id("terminal-placement-switcher")
        .role(Role::RadioGroup)
        .aria_label(navo_l10n::tr("terminal-place-group"))
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(t.radii.md)
        .border_1()
        .border_color(t.colors.line)
        .bg(t.colors.rail)
        .children(buttons)
        .into_any_element()
}

/// Renders the "Dock back" header button shown inside the popped-out terminal window.
pub(crate) fn render_dock_back_button(on_dock: Callback) -> AnyElement {
    let label = SharedString::from(navo_l10n::tr("terminal-dock-back"));
    let tip = SharedString::from(navo_l10n::tr("terminal-dock-back-tip"));
    Button::new("terminal-dock-back", label)
        .variant(ButtonVariant::Secondary)
        .icon(IconName::PanelBottom)
        .tooltip(tip)
        .on_click(move |_, window, cx| on_dock(window, cx))
        .into_any_element()
}
