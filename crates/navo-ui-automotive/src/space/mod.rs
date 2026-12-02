//! Shared memory-space visualization widgets and shell (usage bars, address strip, treemap,
//! model, layout, facts, sibling discovery, and keyboard navigation) for automotive viewers.

mod bars;
#[cfg(test)]
mod drill_tests;
mod facts;
mod keys;
mod layout;
mod model;
mod regroup;
mod rich;
mod sibling;
mod strip;
mod switch;
mod treemap;

pub use bars::{FileBytes, FileBytesBar, FilePart, Legend, RegionHead, UsageBar, UsageLine};
pub use strip::{
    Item as StripItem, Label as StripLabel, MemoryStrip, Step as StripStep, StripData, StripEvent,
};
pub use treemap::{Treemap, TreemapBreadcrumb, TreemapEvent, TreemapGroup, TreemapPart};

pub(crate) use facts::{Picked, pick_facts, share_cell, share_head, share_of};
pub(crate) use keys::{Part, bind_keys, host_context, next_part, part_keys, space_keys};
pub(crate) use layout::{RichLook, rich_layout};
#[cfg(test)]
pub(crate) use model::tests::DEMO_MDF;
pub(crate) use model::{GroupingOptions, RichModel, build_map_model, build_model};
pub(crate) use regroup::regrouped;
pub(crate) use rich::{Pick, RichHost, RichSpace};
pub(crate) use sibling::{Siblings, start_siblings, stem_of};
pub(crate) use strip::{Item, Label};
