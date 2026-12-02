//! Viewer kind for TASKING linker map files.

use navo_automotive::sniff_map;
use navo_ui::commands::CommandSpec;
use navo_ui::prelude::*;
use navo_ui::viewer_sdk::named;
use navo_ui::window_view::{Attach, Load, Loaded, Slot, Sniff, ViewerBody, ViewerKind};

use super::toggles;
use crate::map::{MapBody, MapFile};

const LINKER_MAP: u8 = 70;

/// Viewer kind that sniffs TASKING `.map` files and opens the rich linker-map viewer.
pub struct MapKind;

fn is_map(sniff: &Sniff<'_>) -> bool {
    named(sniff.name, &["map"]) && !sniff.looks_binary() && sniff_map(sniff.head).is_some()
}

impl ViewerKind for MapKind {
    fn id(&self) -> &'static str {
        "linker-map"
    }

    fn name(&self) -> &'static str {
        "Linker map"
    }

    fn slot(&self) -> Slot {
        Slot::Rich
    }

    fn score(&self, sniff: &Sniff<'_>) -> u8 {
        if is_map(sniff) { LINKER_MAP } else { 0 }
    }

    fn load(&self, load: Load<'_>) -> Result<Loaded, String> {
        if !is_map(load.sniff) {
            return Err("Not a linker map.".to_owned());
        }
        Ok(Box::new(MapFile {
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
            .downcast::<MapFile>()
            .map_err(|_| "The linker map view got data it cannot show.".to_owned())?;
        Ok(Box::new(MapBody::new(&file, &attach.host, cx)))
    }

    fn commands(&self) -> &'static [CommandSpec] {
        toggles::LAYOUT
    }

    fn bind_keys(&self, cx: &mut App) {
        crate::map::bind_keys(cx);
        crate::space::bind_keys(cx);
    }
}
