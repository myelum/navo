use navo_core::shell_menu::{ShellMenu, Submenu};

use super::identity::{SessionId, WorkerId};
use super::{
    InvokeOptions, MenuError, MenuSession, MenuSource, Pending, ScreenPoint, WindowHandle,
    WorkerHealth,
};

pub(super) struct Service {
    worker: WorkerId,
}

impl Service {
    #[expect(clippy::unnecessary_wraps, reason = "matches the Windows service")]
    pub(super) fn start() -> Result<Self, MenuError> {
        Ok(Self {
            worker: WorkerId::next(),
        })
    }

    pub(super) fn open(&self, _source: MenuSource) -> Pending<MenuSession> {
        Pending::ready(Ok(MenuSession {
            menu: ShellMenu::default(),
            handle: SessionHandle {
                worker: self.worker,
                id: SessionId::next(),
                retired: false,
            },
        }))
    }

    pub(super) fn health(&self) -> WorkerHealth {
        WorkerHealth {
            replaced: 0,
            can_read_ahead: true,
        }
    }

    pub(super) fn current_worker_id(&self) -> u64 {
        self.worker.get()
    }

    pub(super) fn classic_for(
        &self,
        _source: MenuSource,
        _hwnd: WindowHandle,
        _point: ScreenPoint,
    ) -> Pending<Option<u32>> {
        Pending::ready(Err(MenuError::Unsupported))
    }
}

pub(super) struct SessionHandle {
    worker: WorkerId,
    id: SessionId,
    retired: bool,
}

impl SessionHandle {
    pub(super) fn worker_id(&self) -> u64 {
        self.worker.get()
    }

    pub(super) fn session_id(&self) -> u64 {
        self.id.get()
    }

    pub(super) fn is_retired(&self) -> bool {
        self.retired
    }
    pub(super) fn fill(&self, _path: Vec<usize>) -> Pending<Submenu> {
        Pending::ready(Err(MenuError::Unsupported))
    }

    pub(super) fn prefill(&self, _path: Vec<usize>) -> Pending<Submenu> {
        Pending::ready(Err(MenuError::Unsupported))
    }

    pub(super) fn invoke(
        &self,
        _command: u32,
        _verb: Option<String>,
        _options: InvokeOptions,
    ) -> Pending<()> {
        Pending::ready(Err(MenuError::Unsupported))
    }

    pub(super) fn classic(&self, _hwnd: WindowHandle, _point: ScreenPoint) -> Pending<Option<u32>> {
        Pending::ready(Err(MenuError::Unsupported))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use navo_core::shell_menu::{ItemId, NavoAction};

    use crate::shell_menu::{
        InvokeOptions, MenuError, MenuPaths, MenuSession, ScreenPoint, ShellMenuService,
        WindowHandle,
    };

    fn session() -> MenuSession {
        let service = ShellMenuService::start().expect("the stub service always starts");
        service
            .open(vec!["/data/a.txt".into(), "/data/b.txt".into()])
            .wait()
            .expect("the stub opens any one-folder selection")
    }

    #[test]
    fn open_gives_a_menu_without_shell_items() {
        assert!(session().menu().items.is_empty());
    }

    #[test]
    fn a_folder_background_gives_a_menu_without_shell_items() {
        let service = ShellMenuService::start().expect("the stub service always starts");
        let session = service
            .open_background("/data".into())
            .wait()
            .expect("the stub opens any folder");
        assert!(session.menu().items.is_empty());
    }

    #[test]
    fn open_rejects_items_from_two_folders() {
        let service = ShellMenuService::start().expect("the stub service always starts");
        let result = service
            .open(vec!["/data/a.txt".into(), "/other/b.txt".into()])
            .wait();
        assert_eq!(result.err(), Some(MenuError::DifferentFolders));
    }

    #[test]
    fn invoke_is_unsupported() {
        let id = ItemId::Shell {
            command: 1,
            verb: Some("open".to_owned()),
        };
        let result = session().invoke(&id, InvokeOptions::default()).wait();
        assert_eq!(result, Err(MenuError::Unsupported));
    }

    #[test]
    fn invoking_a_navo_action_is_refused() {
        let id = ItemId::Navo(NavoAction::CopyPath);
        let result = session().invoke(&id, InvokeOptions::default()).wait();
        assert_eq!(result, Err(MenuError::NotShellCommand));
    }

    #[test]
    fn classic_is_unsupported() {
        let pending = session().classic(WindowHandle(0), ScreenPoint::default());
        let result = pending.wait_timeout(Duration::from_secs(1));
        assert_eq!(result, Some(Err(MenuError::Unsupported)));
    }

    #[test]
    fn classic_for_is_unsupported() {
        let service = ShellMenuService::start().expect("the stub service always starts");
        let paths = MenuPaths::Items(vec!["/data/a.txt".into()]);
        let pending = service.classic_for(paths, false, (WindowHandle(0), ScreenPoint::default()));
        assert_eq!(pending.wait(), Err(MenuError::Unsupported));
    }

    #[test]
    fn classic_for_rejects_items_from_two_folders() {
        let service = ShellMenuService::start().expect("the stub service always starts");
        let paths = MenuPaths::Items(vec!["/data/a.txt".into(), "/other/b.txt".into()]);
        let pending = service.classic_for(paths, false, (WindowHandle(0), ScreenPoint::default()));
        assert_eq!(pending.wait(), Err(MenuError::DifferentFolders));
    }

    #[test]
    fn an_extended_menu_opens_like_a_plain_one() {
        let service = ShellMenuService::start().expect("the stub service always starts");
        let paths = MenuPaths::Items(vec!["/data/a.txt".into()]);
        let session = service.open_paths(paths, true).wait();
        assert!(session.is_ok_and(|session| session.menu().items.is_empty()));
    }

    #[test]
    fn fill_is_unsupported() {
        assert_eq!(session().fill(&[0]).wait(), Err(MenuError::Unsupported));
    }

    #[test]
    fn prefill_is_unsupported() {
        assert_eq!(session().prefill(&[0]).wait(), Err(MenuError::Unsupported));
    }

    #[test]
    fn opened_sessions_have_monotonic_ids_bound_to_the_service_worker() {
        let service = ShellMenuService::start().expect("the stub service always starts");
        let first = service
            .open(vec!["/data/a.txt".into()])
            .wait()
            .expect("first session");
        let second = service
            .open(vec!["/data/b.txt".into()])
            .wait()
            .expect("second session");
        assert_eq!(first.worker_id(), service.current_worker_id());
        assert_eq!(second.worker_id(), service.current_worker_id());
        assert!(second.session_id() > first.session_id());
        assert!(!first.is_retired());
    }
}
