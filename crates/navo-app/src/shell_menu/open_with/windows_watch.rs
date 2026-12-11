//! Live Windows file-association change watcher (`WM_SETTINGCHANGE` + registry notifications).
#![allow(
    unsafe_code,
    reason = "Windows association-change watching requires Win32 Registry and Window FFI"
)]

use std::ptr;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WAIT_FAILED, WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
    RegNotifyChangeKeyValue,
};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetWindowLongPtrW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
    RegisterClassW, SetWindowLongPtrW, TranslateMessage, UnregisterClassW, WM_SETTINGCHANGE,
    WNDCLASSW, WS_OVERLAPPED,
};

use super::windows::{CLASSES_ROOT, FILE_EXTS_ROOT, RegKey, wide};
use super::{AssociationCache, lock};

struct OwnedHandle(HANDLE);

// SAFETY: Win32 event handles can be signaled from any thread.
unsafe impl Send for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is an owned event handle closed once on drop.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

pub(super) struct AssocWatcher {
    stop_event: HANDLE,
    thread: Option<JoinHandle<()>>,
}

// SAFETY: `stop_event` is only signaled via `SetEvent` during shutdown before joining `thread`.
unsafe impl Send for AssocWatcher {}

impl Drop for AssocWatcher {
    fn drop(&mut self) {
        if !self.stop_event.is_null() {
            // SAFETY: signaling the manual-reset stop event wakes `MsgWaitForMultipleObjects`.
            unsafe {
                let _ = SetEvent(self.stop_event);
            }
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if !self.stop_event.is_null() {
            // SAFETY: thread has joined; closing the event handle once.
            unsafe {
                let _ = CloseHandle(self.stop_event);
            }
        }
    }
}

impl AssocWatcher {
    pub(super) fn start(cache: Arc<Mutex<AssociationCache>>) -> Option<Self> {
        // SAFETY: creating an unnamed manual-reset Win32 event.
        let stop_event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if stop_event.is_null() {
            return None;
        }
        let stop_raw = stop_event as usize;
        let Ok(thread) = std::thread::Builder::new()
            .name("navo-assoc-watch".to_owned())
            .spawn(move || watch_loop(stop_raw as HANDLE, cache))
        else {
            // SAFETY: thread never started; closing the event handle to avoid leaking it.
            unsafe {
                let _ = CloseHandle(stop_event);
            }
            return None;
        };
        Some(Self {
            stop_event,
            thread: Some(thread),
        })
    }
}

struct RegWatch {
    key: RegKey,
    event: OwnedHandle,
}

impl RegWatch {
    fn open(subkey: &str) -> Option<Self> {
        let key = RegKey::open(HKEY_CURRENT_USER, subkey, KEY_NOTIFY)?;
        let event = create_auto_event()?;
        arm_reg_watch(Some(&key), event.0);
        Some(Self { key, event })
    }

    fn rearm(&self) {
        arm_reg_watch(Some(&self.key), self.event.0);
    }
}

fn watch_loop(stop_event: HANDLE, cache: Arc<Mutex<AssociationCache>>) {
    let watches: Vec<RegWatch> = [FILE_EXTS_ROOT, CLASSES_ROOT]
        .into_iter()
        .filter_map(RegWatch::open)
        .collect();
    let window = HiddenSettingWindow::create(&cache);
    let mut handles = Vec::with_capacity(1 + watches.len());
    handles.push(stop_event);
    handles.extend(watches.iter().map(|watch| watch.event.0));
    loop {
        // SAFETY: `handles` holds valid waitable Win32 event handles.
        let waited = unsafe {
            MsgWaitForMultipleObjects(
                handles.len() as u32,
                handles.as_ptr(),
                0,
                INFINITE,
                QS_ALLINPUT,
            )
        };
        if waited == WAIT_OBJECT_0 || waited == WAIT_FAILED {
            break;
        }
        if let Some(index) = waited
            .checked_sub(WAIT_OBJECT_0 + 1)
            .and_then(|offset| usize::try_from(offset).ok())
            && let Some(watch) = watches.get(index)
        {
            lock(&cache).invalidate();
            watch.rearm();
        }
        pump_messages();
    }
    drop(window);
}

fn create_auto_event() -> Option<OwnedHandle> {
    // SAFETY: creating an unnamed auto-reset Win32 event.
    let handle = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) };
    (!handle.is_null()).then_some(OwnedHandle(handle))
}

fn arm_reg_watch(key: Option<&RegKey>, event: HANDLE) {
    let Some(key) = key else { return };
    // SAFETY: `key.raw()` is an open HKEY with `KEY_NOTIFY` and `event` is a live event handle.
    unsafe {
        let _ = RegNotifyChangeKeyValue(
            key.raw(),
            1,
            REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
            event,
            1,
        );
    }
}

fn pump_messages() {
    let mut msg = MSG::default();
    // SAFETY: draining queued messages for this thread's hidden window.
    while unsafe { PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
        // SAFETY: `msg` was just populated by `PeekMessageW` on this thread.
        unsafe {
            let _ = TranslateMessage(&msg);
            let _ = DispatchMessageW(&msg);
        }
    }
}

struct HiddenSettingWindow {
    hwnd: HWND,
    class_name: Vec<u16>,
    _cache: Arc<Mutex<AssociationCache>>,
}

impl HiddenSettingWindow {
    fn create(cache: &Arc<Mutex<AssociationCache>>) -> Option<Self> {
        let class_name = wide("NavoAssocWatchWindow");
        // SAFETY: querying current module handle for window registration.
        let instance = unsafe { GetModuleHandleW(ptr::null()) };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(setting_wnd_proc),
            hInstance: instance,
            lpszClassName: class_name.as_ptr(),
            ..Default::default()
        };
        // SAFETY: `wc` points to a valid NUL-terminated class name and wndproc.
        unsafe {
            let _ = RegisterClassW(&wc);
        }
        // SAFETY: creates a hidden top-level window to receive broadcast `WM_SETTINGCHANGE`.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            return None;
        }
        let held = cache.clone();
        let raw_ptr = Arc::as_ptr(&held) as isize;
        // SAFETY: `held` keeps the `Mutex<AssociationCache>` alive at a stable heap address until
        // `Drop` clears `GWLP_USERDATA` and destroys `hwnd`.
        unsafe {
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr);
        }
        Some(Self {
            hwnd,
            class_name,
            _cache: held,
        })
    }
}

impl Drop for HiddenSettingWindow {
    fn drop(&mut self) {
        // SAFETY: clears user data before destroying window and unregistering class.
        unsafe {
            let _ = SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            let instance = GetModuleHandleW(ptr::null());
            let _ = UnregisterClassW(self.class_name.as_ptr(), instance);
        }
    }
}

unsafe extern "system" fn setting_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_SETTINGCHANGE {
        // SAFETY: `GWLP_USERDATA` holds `Arc::as_ptr` to `Mutex<AssociationCache>` while live.
        let ptr =
            unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Mutex<AssociationCache>;
        if !ptr.is_null() {
            // SAFETY: pointer was stored via `Arc::as_ptr` and `HiddenSettingWindow` destroys the
            // window before dropping its `Arc` clone.
            let cache = unsafe { &*ptr };
            lock(cache).invalidate();
        }
    }
    // SAFETY: forwarding unhandled messages to `DefWindowProcW`.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
