//! Compare host glue: settings, the session thread, local sides and the portable diff leaves.

pub mod convert;
pub mod diff;
pub mod dirs;
pub mod entry;
pub mod handle;
pub mod hash_cache;
pub mod pane;
pub mod rules;
pub mod semantic;
pub mod settings;
pub mod std_side;

pub use semantic::{
    SemanticDiffProvider, SemanticDiffRegistry, SemanticDiffReport, SemanticRegionDelta,
    SemanticSymbolDelta,
};

#[cfg(test)]
mod tests;
