mod bars;
mod facts;
mod keys;
#[cfg(test)]
mod large;
mod layout;
mod model;
mod regroup;
mod rich;
mod sibling;
mod strip;
mod switch;
mod treemap;

pub use strip::{Item, Label, MemoryStrip, Step, StripData, StripEvent};
pub use treemap::{Treemap, TreemapEvent, TreemapGroup, TreemapPart};

pub use bars::{FileBytes, FileBytesBar, FilePart, Legend, RegionHead, UsageBar, UsageLine};
pub use facts::{Picked, Share, SpanText, pick_facts, share_cell, share_head, share_of};
pub use keys::{Part, bind_keys, host_context, next_part, part_keys, space_keys};
pub use layout::{RichLook, rich_layout};
#[cfg(test)]
pub(in crate::window_view::viewer) use model::tests::DEMO_MDF;
pub use model::{GroupingOptions, RichModel, build_map_model, build_model};
pub use regroup::regrouped;
pub use rich::{Pick, RichHost, RichSpace};
pub use sibling::{SiblingNames, SiblingProblem, Siblings, Stem, start_siblings, stem_of};
