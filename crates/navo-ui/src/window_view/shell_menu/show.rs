use gpui_kit::{Bounds, Point};

use super::NavoWindow;
use super::run::Step;
use crate::context_menu::{ContextMenu, ContextMenuInput};
use crate::prelude::*;

impl NavoWindow {
    pub(super) fn show_when_ready(
        &mut self,
        (id, step): (u64, &mut Step),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self.menu_run.as_mut().filter(|run| run.id == id) else {
            return;
        };
        let Some(show) = run.show.take() else {
            return;
        };
        let menu = run.first_menu();
        let auto_open = run.auto_open_windows.then(|| run.windows_path()).flatten();
        step.submenus.clear();
        let input = ContextMenuInput {
            menu,
            context: show.context,
            anchor: show.anchor,
            bounds: Bounds::new(Point::default(), window.viewport_size()),
            restore: Some(show.restore),
        };
        let has_classic = show.has_classic;
        let view = cx.new(|cx| {
            let mut menu = ContextMenu::new(input, window, cx);
            if !has_classic {
                menu.hide_classic(cx);
            }
            if let Some(path) = &auto_open {
                menu.open_submenu(path, window, cx);
            }
            menu
        });
        let events = cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
            this.shell_menu_event(id, event, window, cx);
        });
        run.view = Some((view, events));
        super::tester::root_ready(id);
        #[cfg(feature = "tester")]
        window.on_next_frame(move |_, _| super::tester::first_present(id));
        run.start_prefills();
        cx.notify();
    }
}
