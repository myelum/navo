//! Windows registry association reader (`OpenWithProgids`, `OpenWithList`, `App Paths`).
#![allow(
    unsafe_code,
    reason = "Windows file-association enumeration requires Win32 Registry FFI"
)]

use std::collections::HashSet;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_ANY,
    RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegGetValueW,
    RegOpenKeyExW,
};

use super::{AssociationBackend, RawAssociation};

const MAX_ENUM_ENTRIES: u32 = 256;
pub(super) const FILE_EXTS_ROOT: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts";
const APP_PATHS_ROOT: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";
pub(super) const CLASSES_ROOT: &str = r"Software\Classes";

pub(super) struct WindowsAssociationBackend;

impl AssociationBackend for WindowsAssociationBackend {
    fn enumerate(&self, ext: &str) -> Vec<RawAssociation> {
        let mut out = Vec::new();
        let mut seen_progids = HashSet::new();
        let mut seen_exes = HashSet::new();

        collect_progids(ext, &mut seen_progids, &mut out);
        collect_open_with_list(ext, &mut seen_exes, &mut out);
        out
    }

    fn search_path(&self, exe_name: &str) -> Option<PathBuf> {
        if exe_name.contains(['\\', '/']) {
            return None;
        }
        let mut dirs = Vec::new();
        if let Some(root) = std::env::var_os("SystemRoot") {
            let root_path = PathBuf::from(root);
            dirs.push(root_path.join("System32"));
            dirs.push(root_path);
        }
        if let Some(path_var) = std::env::var_os("PATH") {
            let local_dirs = std::env::split_paths(&path_var).filter(|dir| {
                let text = dir.to_string_lossy();
                !text.starts_with(r"\\") && !text.starts_with("//")
            });
            dirs.extend(local_dirs);
        }
        dirs.into_iter()
            .map(|dir| dir.join(exe_name))
            .find(|candidate| self.file_exists(candidate))
    }
}

pub(super) struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was opened via `RegOpenKeyExW` and is closed once on drop.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

impl RegKey {
    pub(super) fn open(root: HKEY, subkey: &str, access: u32) -> Option<Self> {
        let wide_sub = wide(subkey);
        let mut handle: HKEY = ptr::null_mut();
        // SAFETY: `wide_sub` is NUL-terminated; `handle` is valid out-pointer.
        let status = unsafe { RegOpenKeyExW(root, wide_sub.as_ptr(), 0, access, &mut handle) };
        (status == ERROR_SUCCESS && !handle.is_null()).then_some(Self(handle))
    }

    pub(super) fn raw(&self) -> HKEY {
        self.0
    }

    fn read_string(&self, value_name: Option<&str>) -> Option<String> {
        let wide_name = value_name.map(wide);
        let name_ptr = wide_name.as_ref().map_or(ptr::null(), |v| v.as_ptr());
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
        let mut bytes: u32 = 0;
        // SAFETY: querying required byte length with null output buffer.
        let status = unsafe {
            RegGetValueW(
                self.0,
                ptr::null(),
                name_ptr,
                flags,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut bytes,
            )
        };
        if status != ERROR_SUCCESS || bytes == 0 || bytes > 64 * 1024 {
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
        // SAFETY: `buf` is large enough for `bytes` UTF-16 data written by `RegGetValueW`.
        let status = unsafe {
            RegGetValueW(
                self.0,
                ptr::null(),
                name_ptr,
                flags,
                ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        Some(from_wide(&buf))
    }

    fn has_value(&self, value_name: &str) -> bool {
        let wide_name = wide(value_name);
        // SAFETY: querying value existence with null output buffer and size pointer.
        let status = unsafe {
            RegGetValueW(
                self.0,
                ptr::null(),
                wide_name.as_ptr(),
                RRF_RT_ANY,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        status == ERROR_SUCCESS || status == ERROR_MORE_DATA
    }

    fn enum_value_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut name_buf = vec![0u16; 512];
        for index in 0..MAX_ENUM_ENTRIES {
            let mut len = name_buf.len() as u32;
            // SAFETY: `name_buf` has capacity `len` UTF-16 code units.
            let status = unsafe {
                RegEnumValueW(
                    self.0,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut len,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if status == ERROR_NO_MORE_ITEMS {
                break;
            }
            if status == ERROR_SUCCESS && len > 0 {
                names.push(
                    OsString::from_wide(&name_buf[..len as usize])
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
        names
    }

    fn enum_subkey_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut name_buf = vec![0u16; 512];
        for index in 0..MAX_ENUM_ENTRIES {
            let mut len = name_buf.len() as u32;
            // SAFETY: `name_buf` has capacity `len` UTF-16 code units.
            let status = unsafe {
                RegEnumKeyExW(
                    self.0,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut len,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if status == ERROR_NO_MORE_ITEMS {
                break;
            }
            if status == ERROR_SUCCESS && len > 0 {
                names.push(
                    OsString::from_wide(&name_buf[..len as usize])
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
        names
    }
}

fn collect_progids(ext: &str, seen: &mut HashSet<String>, out: &mut Vec<RawAssociation>) {
    let mut push = |progid: String| {
        let trimmed = progid.trim();
        if !trimmed.is_empty()
            && seen.insert(trimmed.to_ascii_lowercase())
            && let Some(raw) = resolve_progid(trimmed)
        {
            out.push(raw);
        }
    };
    if let Some(key) = RegKey::open(
        HKEY_CURRENT_USER,
        &format!(r"{FILE_EXTS_ROOT}\{ext}\UserChoice"),
        KEY_READ,
    ) && let Some(progid) = key.read_string(Some("ProgId"))
    {
        push(progid);
    }
    if let Some(key) = RegKey::open(
        HKEY_CURRENT_USER,
        &format!(r"{FILE_EXTS_ROOT}\{ext}\OpenWithProgids"),
        KEY_READ,
    ) {
        for progid in key.enum_value_names() {
            push(progid);
        }
    }
    if let Some(key) = RegKey::open(HKEY_CLASSES_ROOT, ext, KEY_READ)
        && let Some(progid) = key.read_string(None)
    {
        push(progid);
    }
    if let Some(key) = RegKey::open(
        HKEY_CLASSES_ROOT,
        &format!(r"{ext}\OpenWithProgids"),
        KEY_READ,
    ) {
        for progid in key.enum_value_names() {
            push(progid);
        }
    }
}

fn collect_open_with_list(ext: &str, seen: &mut HashSet<String>, out: &mut Vec<RawAssociation>) {
    let mut push = |exe: String| {
        let trimmed = exe.trim();
        if !trimmed.is_empty()
            && seen.insert(trimmed.to_ascii_lowercase())
            && let Some(raw) = resolve_application(trimmed)
        {
            out.push(raw);
        }
    };
    if let Some(key) = RegKey::open(
        HKEY_CURRENT_USER,
        &format!(r"{FILE_EXTS_ROOT}\{ext}\OpenWithList"),
        KEY_READ,
    ) {
        let mru = key.read_string(Some("MRUList")).unwrap_or_default();
        for ch in mru.chars() {
            let mut name = [0u8; 4];
            if let Some(exe) = key.read_string(Some(ch.encode_utf8(&mut name))) {
                push(exe);
            }
        }
        for val_name in key.enum_value_names() {
            if !val_name.eq_ignore_ascii_case("MRUList")
                && let Some(exe) = key.read_string(Some(&val_name))
            {
                push(exe);
            }
        }
    }
    if let Some(key) = RegKey::open(HKEY_CLASSES_ROOT, &format!(r"{ext}\OpenWithList"), KEY_READ) {
        for subkey in key.enum_subkey_names() {
            push(subkey);
        }
        for val_name in key.enum_value_names() {
            if let Some(exe) = key.read_string(Some(&val_name)) {
                push(exe);
            } else {
                push(val_name);
            }
        }
    }
}

fn resolve_progid(progid: &str) -> Option<RawAssociation> {
    let cmd_key = RegKey::open(
        HKEY_CLASSES_ROOT,
        &format!(r"{progid}\shell\open\command"),
        KEY_READ,
    )?;
    let command = cmd_key.read_string(None);
    let has_delegate_execute = cmd_key.has_value("DelegateExecute");
    let name = RegKey::open(
        HKEY_CLASSES_ROOT,
        &format!(r"{progid}\shell\open"),
        KEY_READ,
    )
    .and_then(|k| k.read_string(Some("FriendlyAppName")))
    .or_else(|| {
        RegKey::open(
            HKEY_CLASSES_ROOT,
            &format!(r"{progid}\Application"),
            KEY_READ,
        )
        .and_then(|k| k.read_string(Some("ApplicationName")))
    });
    Some(RawAssociation {
        name,
        command,
        app_path: None,
        has_delegate_execute,
    })
}

fn resolve_application(exe_name: &str) -> Option<RawAssociation> {
    let app_key = RegKey::open(
        HKEY_CLASSES_ROOT,
        &format!(r"Applications\{exe_name}"),
        KEY_READ,
    );
    if app_key.as_ref().is_some_and(|k| k.has_value("NoOpenWith")) {
        return None;
    }
    let name = app_key
        .as_ref()
        .and_then(|k| k.read_string(Some("FriendlyAppName")));
    let cmd_key = RegKey::open(
        HKEY_CLASSES_ROOT,
        &format!(r"Applications\{exe_name}\shell\open\command"),
        KEY_READ,
    );
    let command = cmd_key.as_ref().and_then(|k| k.read_string(None));
    let has_delegate_execute = cmd_key
        .as_ref()
        .is_some_and(|k| k.has_value("DelegateExecute"));
    let app_path = read_app_path(HKEY_CURRENT_USER, exe_name)
        .or_else(|| read_app_path(HKEY_LOCAL_MACHINE, exe_name));
    if command.is_none() && app_path.is_none() && !has_delegate_execute {
        return Some(RawAssociation {
            name,
            command: Some(exe_name.to_owned()),
            app_path: None,
            has_delegate_execute: false,
        });
    }
    Some(RawAssociation {
        name,
        command,
        app_path,
        has_delegate_execute,
    })
}

fn read_app_path(root: HKEY, exe_name: &str) -> Option<String> {
    RegKey::open(root, &format!(r"{APP_PATHS_ROOT}\{exe_name}"), KEY_READ)
        .and_then(|key| key.read_string(None))
}

pub(super) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&unit| unit == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..end])
        .to_string_lossy()
        .into_owned()
}
