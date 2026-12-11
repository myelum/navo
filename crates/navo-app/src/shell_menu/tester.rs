//! Tester-only shell menu decorator for proving zero ordinary COM enumeration and slow-provider
//! responsiveness under controlled delay (`NAVO_TESTER_SHELL_MENU_DELAY_MS`).

use std::rc::Rc;
use std::time::{Duration, Instant};

use navo_core::Location;
use navo_ui::window_view::{
    MenuTarget, OpenWithProvider, Reply, ScreenSpot, ShellHealth, ShellMenuProvider,
    ShellMenuSession, record_shell_call, record_shell_open_call,
};

pub(super) fn wrap(inner: Rc<dyn ShellMenuProvider>) -> Rc<dyn ShellMenuProvider> {
    let delay_ms = std::env::var("NAVO_TESTER_SHELL_MENU_DELAY_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let trace_on = std::env::var_os("NAVO_TESTER_CM_TRACE").is_some_and(|v| !v.is_empty());
    if delay_ms == 0 && !trace_on {
        return inner;
    }
    Rc::new(TesterProvider { inner, delay_ms })
}

struct TesterProvider {
    inner: Rc<dyn ShellMenuProvider>,
    delay_ms: u64,
}

impl ShellMenuProvider for TesterProvider {
    fn open(&self, target: &MenuTarget, extended: bool) -> Reply<Box<dyn ShellMenuSession>> {
        record_shell_open_call(extended, self.delay_ms);
        let reply = self.inner.open(target, extended);
        if self.delay_ms == 0 {
            return reply;
        }
        let deadline = Instant::now() + Duration::from_millis(self.delay_ms);
        Box::new(move || {
            if Instant::now() < deadline {
                return None;
            }
            reply()
        })
    }

    fn classic_for(&self, target: &MenuTarget, extended: bool, at: ScreenSpot) -> Reply<()> {
        record_shell_call("classic_for", extended);
        self.inner.classic_for(target, extended, at)
    }

    fn health(&self) -> ShellHealth {
        self.inner.health()
    }

    fn open_with(&self) -> Option<&dyn OpenWithProvider> {
        self.inner.open_with()
    }

    fn open_properties(&self, target: &Location, hwnd: Option<isize>) -> Reply<()> {
        record_shell_call("open_properties", false);
        self.inner.open_properties(target, hwnd)
    }
}
