//! Shared memory-space visualization shell (model, layout, facts, regrouping, keyboard navigation)
//! for automotive ELF and linker-map viewers.

mod facts;
mod keys;
mod layout;
mod model;
mod regroup;
mod rich;

pub use facts::{Picked, pick_facts, share_cell, share_head, share_of};
pub use keys::{Part, bind_keys, host_context, next_part, part_keys, space_keys};
pub use layout::{RichLook, rich_layout};
#[cfg(test)]
pub(crate) use model::tests::DEMO_MDF;
pub use model::{GroupingOptions, RichModel, build_map_model, build_model};
#[cfg(test)]
pub(crate) use navo_ui::viewer_sdk::space::SiblingNames;
pub use navo_ui::viewer_sdk::space::{
    Choice, FileBytes, FileBytesBar, Item, Label, Legend, MemoryStrip, RegionHead, SiblingProblem,
    Siblings, Step, StripData, StripEvent, Treemap, TreemapEvent, TreemapGroup, TreemapPart,
    UsageBar, UsageLine, kind_name, start_siblings, stem_of, switch,
};
pub use regroup::regrouped;
pub use rich::{Pick, RichHost, RichSpace};
