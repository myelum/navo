use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Div, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    Role, SharedString, StatefulInteractiveElement, Styled, Window, div, px, relative,
};

use navo_core::Location;

use super::drives::DriveInfo;
use crate::drag::Landing;
use crate::file_list::DropPayload;
use crate::file_list::row::inset_ring;
use crate::primitives::{IconName, Tooltip, icon};
use crate::tokens::{self, Theme};

type OpenHandler = Rc<dyn Fn(&mut Window, &mut App)>;

const USAGE_HEIGHT: f32 = 2.;
const DIMMED: f32 = 0.55;
const LABEL_WIDTH: f32 = 96.;
const GLYPH: f32 = 14.;
const COMPACT_GLYPH: f32 = 12.;
const COMPACT_HEIGHT: f32 = 20.;

#[derive(IntoElement)]
pub struct DrivePill {
    id: ElementId,
    drive: Option<DriveInfo>,
    is_busy: bool,
    is_open: bool,
    is_compact: bool,
    is_named: bool,
    on_open: Option<OpenHandler>,
    landing: Landing<Location>,
}

impl DrivePill {
    pub fn new(id: impl Into<ElementId>, drive: Option<DriveInfo>) -> Self {
        Self {
            id: id.into(),
            drive,
            is_busy: false,
            is_open: false,
            is_compact: false,
            is_named: true,
            on_open: None,
            landing: Landing::default(),
        }
    }

    #[must_use]
    pub fn busy(mut self, is_busy: bool) -> Self {
        self.is_busy = is_busy;
        self
    }

    #[must_use]
    pub fn open(mut self, is_open: bool) -> Self {
        self.is_open = is_open;
        self
    }

    /// A quiet, ringless pill that fits a pane's header line.
    #[must_use]
    pub fn compact(mut self) -> Self {
        self.is_compact = true;
        self
    }

    /// Whether the face names the drive. Beside crumbs that start at the drive it does not.
    #[must_use]
    pub fn named(mut self, is_named: bool) -> Self {
        self.is_named = is_named;
        self
    }

    pub fn on_open(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }

    pub fn on_drop(
        mut self,
        handler: impl Fn(&Location, &DropPayload, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.landing.on_drop(handler);
        self
    }

    pub fn on_hover(
        mut self,
        handler: impl Fn(&Location, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.landing.on_hover(handler);
        self
    }
}

pub(super) fn usage_bar(t: &Theme, drive: &DriveInfo) -> Div {
    let c = &t.colors;
    let fill = if drive.is_nearly_full() {
        c.warn
    } else {
        c.accent
    };
    div()
        .h(px(USAGE_HEIGHT))
        .w_full()
        .rounded(px(1.))
        .bg(c.line)
        .when_some(drive.used(), |track, used| {
            track.child(div().h_full().w(relative(used)).rounded(px(1.)).bg(fill))
        })
}

pub(super) fn status_value(drive: &DriveInfo, is_busy: bool) -> &'static str {
    match (is_busy, drive.connected) {
        (true, _) => "reconnecting",
        (false, true) => "connected",
        (false, false) => "disconnected",
    }
}

fn face(
    t: &Theme,
    drive: Option<&DriveInfo>,
    (is_busy, is_compact, is_named): (bool, bool, bool),
) -> Div {
    let c = &t.colors;
    let (size, ink) = if is_compact {
        (px(COMPACT_GLYPH), c.muted)
    } else {
        (px(GLYPH), c.text)
    };
    let glyph = match (is_busy, drive) {
        (true, _) => IconName::RefreshCw,
        (false, Some(drive)) => drive.icon.glyph(),
        (false, None) => IconName::HardDrive,
    };
    let letter: SharedString = match drive {
        Some(drive) if drive.letter.is_some() => format!("{}:", drive.name()).into(),
        Some(drive) => drive.name(),
        None => "Drives".into(),
    };
    // The compact pill keeps only the letter; the tooltip and the drive menu name the volume.
    let label = drive
        .filter(|drive| !is_compact && drive.letter.is_some())
        .and_then(|drive| drive.label.clone());
    let letter = is_named.then_some(letter);
    div()
        .flex()
        .items_center()
        .gap(t.spacing.sm)
        .child(icon(glyph, size, ink))
        .children(letter.map(|letter| div().font_weight(FontWeight::SEMIBOLD).child(letter)))
        .when_some(label, |face, label| {
            face.child(
                div()
                    .max_w(px(LABEL_WIDTH))
                    .truncate()
                    .text_color(c.muted)
                    .child(label),
            )
        })
        .child(icon(IconName::ChevronDown, size, c.muted))
}

fn spoken_name(drive: &DriveInfo) -> SharedString {
    let name = match drive.letter {
        Some(_) => format!("{}:", drive.name()),
        None => drive.name().to_string(),
    };
    match &drive.label {
        Some(label) if drive.letter.is_some() => format!("Drive {name} {label}").into(),
        _ => format!("Drive {name}").into(),
    }
}

impl RenderOnce for DrivePill {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let was_open = window.use_keyed_state(self.id.clone(), cx, |_, _| false);
        let pressed = was_open.clone();
        let is_open = self.is_open;
        let t = tokens::current(cx);
        let c = &t.colors;
        let drive = self.drive.as_ref();
        let name = drive.map_or_else(|| "Drives".into(), spoken_name);
        let tip: Option<SharedString> = drive.map(|drive| drive.tooltip().into());
        let is_dimmed = self.is_busy || drive.is_some_and(|drive| !drive.connected);
        let target = drive
            .filter(|drive| drive.connected)
            .map(|drive| (drive.root.clone(), c.accent));
        let pill = div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(name)
            .aria_expanded(self.is_open)
            .when_some(drive, |d, drive| {
                d.aria_value(status_value(drive, self.is_busy))
            })
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .rounded(t.radii.md)
            .cursor_pointer()
            .map(|pill| {
                if self.is_compact {
                    return pill
                        .h(px(COMPACT_HEIGHT))
                        .px(t.spacing.sm)
                        .text_size(t.typography.small)
                        .text_color(c.muted);
                }
                pill.h(t.spacing.tab_height)
                    .px(t.spacing.md)
                    .text_color(c.text)
                    .shadow(inset_ring(t.surfaces.card_edge))
            })
            .hover(|style| style.bg(c.hover))
            .when(is_dimmed, |d| d.opacity(DIMMED))
            .when_some(tip, |d, tip| {
                d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .capture_any_mouse_down(move |_, _, cx| {
                pressed.update(cx, |state, _| *state = is_open);
            })
            .when_some(self.on_open, |d, handler| {
                d.on_click(move |_, window, cx| {
                    let was_open = *was_open.read(cx);
                    (!was_open).then(|| handler(window, cx));
                })
            })
            .child(face(
                t,
                drive,
                (self.is_busy, self.is_compact, self.is_named),
            ));
        match target {
            Some(target) => self.landing.accept(pill, target),
            None => pill,
        }
    }
}
