//! Viewer kind for memory definition (`.mdf`) files (`MdfKind`).

use navo_automotive::sniff_mdf;
use navo_l10n::t;
use navo_ui::commands::CommandSpec;
use navo_ui::prelude::*;
use navo_ui::viewer_sdk::named;
use navo_ui::window_view::{Attach, Load, Loaded, Slot, Sniff, ViewerBody, ViewerKind};

use super::toggles;
use crate::mdf::{MdfBody, MdfFile};

const MEMORY_DEFINITION: u8 = 70;

/// Viewer kind for text memory definition (`.mdf`) files.
pub struct MdfKind;

fn is_mdf(sniff: &Sniff<'_>) -> bool {
    named(sniff.name, &["mdf"]) && !sniff.looks_binary() && sniff_mdf(sniff.head)
}

impl ViewerKind for MdfKind {
    fn id(&self) -> &'static str {
        "memory-definition"
    }

    fn name(&self) -> &'static str {
        "MDF"
    }

    fn slot(&self) -> Slot {
        Slot::Rich
    }

    fn score(&self, sniff: &Sniff<'_>) -> u8 {
        if is_mdf(sniff) { MEMORY_DEFINITION } else { 0 }
    }

    fn load(&self, load: Load<'_>) -> Result<Loaded, String> {
        if !is_mdf(load.sniff) {
            return Err(t!("viewer-mdf-not-mdf"));
        }
        Ok(Box::new(MdfFile {
            len: load.sniff.len,
        }))
    }

    fn attach(
        &self,
        attach: Attach,
        _: &mut Window,
        cx: &mut App,
    ) -> Result<Box<dyn ViewerBody>, String> {
        let file = attach
            .loaded
            .downcast::<MdfFile>()
            .map_err(|_| t!("viewer-mdf-bad-data"))?;
        Ok(Box::new(MdfBody::new(&file, &attach.host, cx)))
    }

    fn commands(&self) -> &'static [CommandSpec] {
        toggles::INSPECTOR_ONLY
    }
}
