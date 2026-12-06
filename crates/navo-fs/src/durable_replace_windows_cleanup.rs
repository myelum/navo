//! Windows handle-bound staged sibling cleanup without path-based deletion TOCTOU.
#![allow(
    unsafe_code,
    reason = "Windows handle identity probes and FileDispositionInfo deletion lack safe wrappers"
)]

use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::{fs, io, path::Path, ptr};

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FileDispositionInfo, GetFileInformationByHandle, GetFinalPathNameByHandleW, OPEN_EXISTING,
    SetFileInformationByHandle, VOLUME_NAME_NT,
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    volume: u32,
    index_high: u32,
    index_low: u32,
}

/// Safely marks a caller-staged sibling file for deletion on Windows ONLY when `path` still
/// resolves (without following reparse points) to the exact unique-link regular file pinned by
/// the live `staged` handle, and remains at that exact NT path once delete-pending is active.
///
/// Precondition: `staged` must be the live handle opened with `DELETE` access (as returned by
/// `create_staged_sibling`). If a caller passes an arbitrary `File` lacking `DELETE` access,
/// `SetFileInformationByHandle` fails safely and the file is conservatively retained.
///
/// 2-phase NTFS delete-pending verification and rollback protocol:
/// 1. Pre-disposition: verify `staged` and a metadata-only `FILE_FLAG_OPEN_REPARSE_POINT` probe
///    of `path` share the same `(dwVolumeSerialNumber, nFileIndexHigh, nFileIndexLow)`, are
///    neither directories nor reparse points, and have `nNumberOfLinks == 1`; capture the
///    probe's normalized NT path via `GetFinalPathNameByHandleW(..., VOLUME_NAME_NT)`, verify it
///    matches `path`'s resolved parent NT path plus `path`'s leaf filename (closing even a
///    rename between opening `probe` and querying its NT path), and close `probe`.
/// 2. Phase A: set classic reversible `FileDispositionInfo { DeleteFile: true }` strictly
///    through `staged` (never by pathname). While delete-pending is active, NTFS rejects new
///    opens and renames with `STATUS_DELETE_PENDING` while allowing cancellation via
///    `DeleteFile: false` until `staged` closes.
/// 3. Phase B: while `DeleteFile = true` is active, re-query `staged`'s unique-link identity
///    (`nNumberOfLinks == 1`) and `GetFinalPathNameByHandleW(..., VOLUME_NAME_NT)`. If either
///    query fails, the link count changed, or the NT path no longer matches `expected_nt_path`
///    (proving `staged` was renamed or hard-linked between the probe and disposition),
///    immediately roll back via `FileDispositionInfo { DeleteFile: false }` before returning so
///    the renamed live destination survives intact.
pub(super) fn remove_staged_sibling_if_same(path: &Path, staged: &fs::File) {
    let Some(expected) = unique_regular_file_identity(staged.as_raw_handle()) else {
        return;
    };
    let Some(expected_from_path) = expected_nt_path_for(path) else {
        return;
    };
    let Ok(wide_path) = wide_nul(path) else {
        return;
    };
    let Some(probe) = open_metadata_probe(&wide_path, FILE_FLAG_OPEN_REPARSE_POINT) else {
        return;
    };
    let actual = unique_regular_file_identity(probe.as_raw_handle());
    let probe_nt_path = if actual == Some(expected) {
        final_nt_path_by_handle(probe.as_raw_handle())
    } else {
        None
    };
    drop(probe);
    let Some(expected_nt_path) = probe_nt_path.filter(|nt| *nt == expected_from_path) else {
        return;
    };

    #[cfg(test)]
    run_after_probe_hook();

    if !set_delete_disposition(staged.as_raw_handle(), true) {
        return;
    }

    let post_identity = unique_regular_file_identity(staged.as_raw_handle());
    let post_nt_path = final_nt_path_by_handle(staged.as_raw_handle());
    if post_identity != Some(expected)
        || post_nt_path.as_deref() != Some(expected_nt_path.as_slice())
    {
        let _ = set_delete_disposition(staged.as_raw_handle(), false);
    }
}

fn expected_nt_path_for(path: &Path) -> Option<Vec<u16>> {
    const BACKSLASH: u16 = b'\\' as u16;
    const SLASH: u16 = b'/' as u16;

    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::path::absolute(path).ok()?
    };
    let parent = absolute.parent()?;
    let file_name: Vec<u16> = absolute.file_name()?.encode_wide().collect();
    if file_name.is_empty()
        || file_name
            .iter()
            .any(|&u| u == 0 || u == BACKSLASH || u == SLASH)
    {
        return None;
    }
    let wide_parent = wide_nul(parent).ok()?;
    let parent_probe = open_metadata_probe(&wide_parent, FILE_FLAG_BACKUP_SEMANTICS)?;
    let mut nt_path = final_nt_path_by_handle(parent_probe.as_raw_handle())?;
    drop(parent_probe);
    if !nt_path.ends_with(&[BACKSLASH]) {
        nt_path.push(BACKSLASH);
    }
    nt_path.extend_from_slice(&file_name);
    Some(nt_path)
}

fn set_delete_disposition(handle: RawHandle, delete: bool) -> bool {
    let info = FILE_DISPOSITION_INFO { DeleteFile: delete };
    let Ok(info_len) = u32::try_from(size_of::<FILE_DISPOSITION_INFO>()) else {
        return false;
    };
    // SAFETY: `handle` is a live file handle, `info` is an initialized `FILE_DISPOSITION_INFO`
    // whose byte size equals `info_len`, and `FileDispositionInfo` pairs with
    // `FILE_DISPOSITION_INFO`. If `handle` lacks `DELETE` access, Windows rejects the call
    // safely with a zero return value.
    unsafe {
        SetFileInformationByHandle(
            handle,
            FileDispositionInfo,
            ptr::from_ref(&info).cast(),
            info_len,
        ) != 0
    }
}

fn unique_regular_file_identity(handle: RawHandle) -> Option<FileIdentity> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `handle` remains open across the call and `info` is a writable output struct.
    if unsafe { GetFileInformationByHandle(handle, &raw mut info) } == 0 {
        return None;
    }
    if info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return None;
    }
    if info.nFileIndexHigh == 0 && info.nFileIndexLow == 0 {
        return None;
    }
    if info.nNumberOfLinks != 1 {
        return None;
    }
    Some(FileIdentity {
        volume: info.dwVolumeSerialNumber,
        index_high: info.nFileIndexHigh,
        index_low: info.nFileIndexLow,
    })
}

fn final_nt_path_by_handle(handle: RawHandle) -> Option<Vec<u16>> {
    let mut buf = vec![0u16; 260];
    for _ in 0..4 {
        let cap = u32::try_from(buf.len()).ok()?;
        // SAFETY: `handle` remains open across the call and `buf` is writable for `cap` UTF-16
        // code units. `VOLUME_NAME_NT` implies `FILE_NAME_NORMALIZED` (`0`).
        let len =
            unsafe { GetFinalPathNameByHandleW(handle, buf.as_mut_ptr(), cap, VOLUME_NAME_NT) };
        if len == 0 {
            return None;
        }
        if len < cap {
            let len = usize::try_from(len).ok()?;
            buf.truncate(len);
            return Some(buf);
        }
        let needed = usize::try_from(len).ok()?.max(buf.len().checked_add(1)?);
        buf.resize(needed, 0);
    }
    None
}

#[cfg(test)]
std::thread_local! {
    static AFTER_PROBE_HOOK: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn run_after_probe_hook() {
    let mut hook = AFTER_PROBE_HOOK.with(|slot| slot.borrow_mut().take());
    if let Some(callback) = hook.as_mut() {
        callback();
    }
}

#[cfg(test)]
pub(super) struct AfterProbeHookGuard;

#[cfg(test)]
impl Drop for AfterProbeHookGuard {
    fn drop(&mut self) {
        AFTER_PROBE_HOOK.with(|slot| {
            let _ = slot.borrow_mut().take();
        });
    }
}

#[cfg(test)]
pub(super) fn install_after_probe_hook(hook: impl FnMut() + 'static) -> AfterProbeHookGuard {
    AFTER_PROBE_HOOK.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(hook));
    });
    AfterProbeHookGuard
}

fn open_metadata_probe(wide_path: &[u16], flags: u32) -> Option<OwnedHandle> {
    // SAFETY: `wide_path` is NUL-terminated UTF-16; security attributes and template handle
    // are null. `dwDesiredAccess = 0` performs a metadata-only open with caller-supplied flags
    // (`FILE_FLAG_OPEN_REPARSE_POINT` for the staged file leaf, `FILE_FLAG_BACKUP_SEMANTICS` for
    // its parent directory).
    let raw = unsafe {
        CreateFileW(
            wide_path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            flags,
            ptr::null_mut(),
        )
    };
    if raw == INVALID_HANDLE_VALUE || raw.is_null() {
        return None;
    }
    // SAFETY: `CreateFileW` returned a fresh valid handle whose ownership transfers once.
    Some(unsafe { OwnedHandle::from_raw_handle(raw) })
}

fn wide_nul(path: &Path) -> io::Result<Vec<u16>> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::path::absolute(path)?
    };
    let units: Vec<u16> = absolute.as_os_str().encode_wide().collect();
    if units.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut out = to_verbatim_utf16(&units);
    out.push(0);
    Ok(out)
}

fn to_verbatim_utf16(units: &[u16]) -> Vec<u16> {
    const BACKSLASH: u16 = b'\\' as u16;
    const SLASH: u16 = b'/' as u16;
    const QUESTION: u16 = b'?' as u16;
    const DOT: u16 = b'.' as u16;
    const COLON: u16 = b':' as u16;
    let is_sep = |u: u16| u == BACKSLASH || u == SLASH;

    match units {
        [a, b, mark, c, ..]
            if is_sep(*a) && is_sep(*b) && (*mark == QUESTION || *mark == DOT) && is_sep(*c) =>
        {
            units.to_vec()
        }
        [a, b, rest @ ..] if is_sep(*a) && is_sep(*b) => {
            let mut out: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
            append_normalized(&mut out, rest, 2);
            out
        }
        [drive, COLON, sep, rest @ ..]
            if u8::try_from(*drive).is_ok_and(|b| b.is_ascii_alphabetic()) && is_sep(*sep) =>
        {
            let mut out: Vec<u16> = r"\\?\".encode_utf16().collect();
            out.extend([*drive, COLON, BACKSLASH]);
            append_normalized(&mut out, rest, 0);
            out
        }
        _ => units.to_vec(),
    }
}

fn append_normalized(out: &mut Vec<u16>, rest: &[u16], fixed: usize) {
    const BACKSLASH: u16 = b'\\' as u16;
    const SLASH: u16 = b'/' as u16;
    const DOT: u16 = b'.' as u16;
    let mut segments: Vec<&[u16]> = Vec::new();
    for segment in rest.split(|&u| u == BACKSLASH || u == SLASH) {
        match segment {
            [DOT, DOT] if segments.len() > fixed => {
                segments.pop();
            }
            [] | [DOT] | [DOT, DOT] => {}
            _ => segments.push(segment),
        }
    }
    for (index, segment) in segments.iter().enumerate() {
        if index > 0 {
            out.push(BACKSLASH);
        }
        out.extend_from_slice(segment);
    }
}
