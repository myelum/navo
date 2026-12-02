//! Toggle-command ownership and keybinding parity tests for `P3b`–`P3e` kinds.

use navo_ui::window_view::ViewerKind;

use crate::kinds::description::{A2lKind, DbcKind};

fn listed(kind: &dyn ViewerKind) -> Vec<&'static str> {
    kind.commands().iter().map(|spec| spec.name).collect()
}

#[test]
fn table_and_outline_kinds_own_the_inspector_toggle_only() {
    for kind in [&DbcKind as &dyn ViewerKind, &A2lKind] {
        assert_eq!(listed(kind), ["view.opens_inspector"]);
    }
}
