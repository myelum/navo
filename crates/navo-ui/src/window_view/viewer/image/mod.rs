mod colour;
mod copy;
use sidewise_ui::window_view::viewer::image::decode;
mod draw;
mod eyedropper;
use sidewise_ui::window_view::viewer::image::exif;
mod grid;
#[cfg(test)]
use sidewise_ui::window_view::viewer::image::svg;
mod svg_source;
mod view;
mod zoom;

use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{AnyView, FocusHandle, Focusable, RenderImage, Task, point};

pub use decode::{IMAGE_LIMIT, Picture, decode_image};
pub use exif::ExifEntry;

use super::body::{BodyKeys, MenuEntry, ViewerBody};
use super::keys_bar::{hint, next_previous, pair};
use super::parts::{IMAGE, PartSet};
use crate::prelude::*;
use crate::settings::{Field, Values};
use eyedropper::Eyedropper;
use zoom::{STEP, Viewport, Zoom};

const PAN_STEP: f32 = 64.;
const IMAGE_CONTEXT: &str = "Image";
pub struct ImageView {
    title: SharedString,
    picture: Picture,
    pixels: Arc<RenderImage>,
    pub(super) zoom: Zoom,
    viewport: Rc<Cell<Viewport>>,
    pub(super) info: bool,
    note: Option<SharedString>,
    drag: Option<Point<Pixels>>,
    focus: FocusHandle,
    copying: Option<Task<()>>,
    eyedropper: Eyedropper,
    svg_source: Option<svg_source::SvgSourcePane>,
}

impl ImageView {
    pub fn new(
        title: impl Into<SharedString>,
        mut picture: Picture,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|view: &mut Self, cx| {
            crate::primitives::release_image(view.pixels.clone(), cx);
        })
        .detach();
        let pixels = crate::primitives::new_image(
            std::mem::take(&mut picture.pixels),
            &crate::primitives::gpu_images(cx),
        );
        let svg_source = picture
            .svg_source
            .take()
            .map(svg_source::SvgSourcePane::new);
        let zoom = Zoom::new(picture.width, picture.height, picture.vector);
        Self {
            title: title.into(),
            picture,
            pixels,
            zoom,
            viewport: Rc::default(),
            info: false,
            note: None,
            drag: None,
            focus: cx.focus_handle(),
            copying: None,
            eyedropper: Eyedropper::default(),
            svg_source,
        }
    }

    pub fn show_info(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.info = shown;
        cx.notify();
    }

    fn viewport(&self) -> Viewport {
        self.viewport.get()
    }

    pub(super) fn zoom_label(&self) -> String {
        self.zoom.label(&self.viewport())
    }

    fn fit(&mut self, cx: &mut Context<Self>) {
        self.zoom.fit();
        cx.notify();
    }

    fn actual_size(&mut self, cx: &mut Context<Self>) {
        let viewport = self.viewport();
        self.zoom.zoom_to(1., Zoom::centre_of(&viewport), &viewport);
        cx.notify();
    }

    fn zoom_step(&mut self, inward: bool, anchor: Option<Point<f32>>, cx: &mut Context<Self>) {
        let viewport = self.viewport();
        let factor = if inward { STEP } else { 1. / STEP };
        let anchor = anchor.unwrap_or_else(|| Zoom::centre_of(&viewport));
        self.zoom.zoom_by(factor, anchor, &viewport);
        cx.notify();
    }

    fn pan_by(&mut self, delta: Point<f32>, cx: &mut Context<Self>) {
        let viewport = self.viewport();
        self.zoom.pan_by(delta, &viewport);
        cx.notify();
    }

    fn pan_step(&mut self, columns: f32, rows: f32, cx: &mut Context<Self>) {
        self.pan_by(point(columns * PAN_STEP, rows * PAN_STEP), cx);
    }

    fn set_note(&mut self, note: SharedString, cx: &mut Context<Self>) {
        self.note = Some(note);
        cx.notify();
    }
}

#[cfg(test)]
impl ImageView {
    pub(super) fn pan(&self) -> Point<f32> {
        self.zoom.pan
    }

    pub(super) fn pixels(&self) -> Arc<RenderImage> {
        self.pixels.clone()
    }
}

impl Focusable for ImageView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub(super) struct ImageBody(pub Entity<ImageView>);

#[cfg(test)]
impl ImageBody {
    pub(super) fn of(body: &dyn ViewerBody) -> Option<&Self> {
        body.as_any().downcast_ref::<Self>()
    }
}

impl ViewerBody for ImageBody {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus_handle(cx)
    }

    fn keys(&self, cx: &App) -> BodyKeys {
        let has_svg = self.0.read(cx).has_svg_source();
        let keys = [
            hint(cx, "image.fit", IMAGE_CONTEXT, "Fit"),
            hint(cx, "image.actual_size", IMAGE_CONTEXT, "100 %"),
            pair(
                cx,
                ("image.zoom_in", "image.zoom_out"),
                IMAGE_CONTEXT,
                "Zoom",
            ),
            Some(("Arrows/Drag", "Pan")),
            next_previous(cx),
            has_svg
                .then(|| hint(cx, "image.toggle_svg_source", IMAGE_CONTEXT, "Source"))
                .flatten(),
            hint(cx, "view.right_drawer", "Viewer", "Details"),
        ];
        BodyKeys::Normal(keys.into_iter().flatten().collect())
    }

    fn find_again(&self, _: bool, _: &mut Window, _: &mut App) {}

    fn menu(&self, _: bool, cx: &mut App) -> Vec<MenuEntry> {
        let mut entries = vec![
            MenuEntry::Run("Copy image".into(), Box::new(super::CopyImage), false),
            MenuEntry::Run("Copy path".into(), Box::new(super::CopyFilePath), false),
        ];
        if self.0.read(cx).eyedropper.is_on {
            entries.extend(eyedropper::copy_entries());
        }
        entries.extend([
            MenuEntry::Break,
            MenuEntry::Run("Fit".into(), Box::new(super::FitImage), false),
            MenuEntry::Run("100 %".into(), Box::new(super::ActualSize), false),
        ]);
        entries
    }

    fn view_tools(&self, cx: &App) -> Vec<MenuEntry> {
        let view = self.0.read(cx);
        let mut entries = vec![MenuEntry::Run(
            navo_l10n::tr("viewer-image-eyedropper").into(),
            Box::new(super::ToggleEyedropper),
            view.eyedropper.is_on,
        )];
        if view.has_svg_source() {
            entries.push(MenuEntry::Run(
                navo_l10n::tr("viewer-image-svg-source").into(),
                Box::new(super::ToggleSvgSource),
                view.is_svg_source_shown(),
            ));
        }
        entries
    }

    fn set_note(&self, note: SharedString, cx: &mut App) {
        self.0.update(cx, |view, cx| view.set_note(note, cx));
    }

    fn parts(&self, _: &App) -> Option<&'static PartSet> {
        Some(&IMAGE)
    }

    fn show_parts(&self, values: &Values, cx: &mut App) {
        let shown = values.flag(Field::ImageDetails);
        self.0.update(cx, |view, cx| view.show_info(shown, cx));
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
pub(super) mod fixtures;
#[cfg(test)]
mod tests;
