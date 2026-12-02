//! Narrow public SDK seam for first-party viewer module crates (such as `navo-ui-automotive`).
//!
//! Keeps `window_view::viewer` private while exposing the exact shared actions, background job
//! helpers, layout parts, rich header, key-bar hints, and search-bar row.

pub use super::viewer::view_menu::view_button;
pub use super::viewer::{CONTEXT, Load, named};

/// Shared viewer action types bound under the `Viewer` context.
pub mod actions {
    pub use super::super::viewer::{
        Back, FindOnEnter, GoEnd, GoStart, LeftDrawer, OpenGoTo, PageDown, PageUp, RightDrawer,
        RowDown, RowUp, ScrollLeft, ScrollRight, ViewRich,
    };
}

/// Cancellable background job runner and ranged byte-reader helpers for viewers.
pub mod background {
    pub use super::super::viewer::background::{Job, Ranged, Throttle, ranged, spawn_job};
}

/// View-menu part sets and layout flags shared by automotive viewers.
pub mod parts {
    pub use super::super::viewer::parts::{
        AUTOMOTIVE, AUTOMOTIVE_LAYOUT, AUTOMOTIVE_OUTLINE, AUTOMOTIVE_TABLE, LayoutParts, Part,
        PartSet,
    };
}

/// Standard top header builder for rich viewer bodies.
pub mod rich_header {
    pub use super::super::viewer::rich_header::{HeaderParts, header};
}

/// Keymap-aware key-bar hint builders.
pub mod keys_bar {
    pub use super::super::viewer::keys_bar::{hint, hints};
}

/// Inline search and go-to bar builders for viewer headers.
pub mod search_bar {
    pub use super::super::viewer::search::bar::{BarLook, GO_TO_KEYS, bar_row};
}
