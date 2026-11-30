use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::{Hsla, IntoElement, ParentElement, Pixels, Styled, div, svg};

use crate::assets::{FOLDER_BACK, FOLDER_FRONT};

pub fn icon(name: IconName, size: Pixels, color: Hsla) -> impl IntoElement {
    Icon::new(name).size(size).flex_none().text_color(color)
}

/// The filled two-tone folder: the back leaf with its tab, the front leaf over it.
pub fn folder_icon(size: Pixels, front: Hsla, back: Hsla) -> impl IntoElement {
    let leaf = |path: &'static str, color: Hsla| {
        svg()
            .path(path)
            .absolute()
            .top_0()
            .left_0()
            .size(size)
            .text_color(color)
    };
    div()
        .relative()
        .flex_none()
        .size(size)
        .child(leaf(FOLDER_BACK, back))
        .child(leaf(FOLDER_FRONT, front))
}
