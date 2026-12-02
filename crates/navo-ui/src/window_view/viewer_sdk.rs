//! Narrow public SDK seam for first-party viewer module crates (such as `navo-ui-automotive`).
//!
//! Keeps `window_view::viewer` private while exposing the exact shared actions, background job
//! helpers, layout parts, rich header, key-bar hints, search-bar row, and temporary `space` bridge
//! (removed once `space` extraction finishes in `P3i`).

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

/// Temporary bridge exposing `viewer::space` during incremental extraction (`P3f`–`P3h`).
/// Removed in `P3i` once `space` moves to `navo-ui-automotive`.
pub mod space {
    pub use super::super::viewer::space::{
        FileBytes, FileBytesBar, FilePart, GroupingOptions, Item, Label, Legend, MemoryStrip, Part,
        Pick, Picked, RegionHead, RichHost, RichLook, RichModel, RichSpace, Share, SiblingNames,
        SiblingProblem, Siblings, SpanText, Stem, Step, StripData, StripEvent, Treemap,
        TreemapEvent, TreemapGroup, TreemapPart, UsageBar, UsageLine, bind_keys, build_map_model,
        build_model, host_context, next_part, part_keys, pick_facts, regrouped, rich_layout,
        share_cell, share_head, share_of, space_keys, start_siblings, stem_of,
    };
}
