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
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfo,
    GetFileInformationByHandle, OPEN_EXISTING, SetFileInformationByHandle,
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    volume: u32,
    index_high: u32,
    index_low: u32,
}

/// Safely marks a caller-staged sibling file for deletion on Windows ONLY when `path` still
/// resolves (without following reparse points) to the exact regular file pinned by the live
/// `staged` handle.
///
/// Deletion is requested strictly through `staged`'s own handle via `FileDispositionInfo`
/// (never by pathname), so even a concurrent substitution between the identity probe and
/// disposition can never delete a replacement occupant at `path`. If `staged` was already
/// renamed to its destination (so `path` no longer exists or refers to a different file),
/// this returns conservatively without setting delete disposition.
pub(super) fn remove_staged_sibling_if_same(path: &Path, staged: &fs::File) {
    let Some(expected) = regular_file_identity(staged.as_raw_handle()) else {
        return;
    };
    let Ok(wide_path) = wide_nul(path) else {
        return;
    };
    let Some(probe) = open_metadata_probe(&wide_path) else {
        return;
    };
    let actual = regular_file_identity(probe.as_raw_handle());
    drop(probe);
    if actual != Some(expected) {
        return;
    }
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    let Ok(info_len) = u32::try_from(size_of::<FILE_DISPOSITION_INFO>()) else {
        return;
    };
    // SAFETY: `staged` is a live handle opened with `DELETE` access, `info` is an initialized
    // `FILE_DISPOSITION_INFO` whose byte size equals `info_len`, and `FileDispositionInfo`
    // pairs with `FILE_DISPOSITION_INFO`.
    let _ = unsafe {
        SetFileInformationByHandle(
            staged.as_raw_handle(),
            FileDispositionInfo,
            ptr::from_ref(&info).cast(),
            info_len,
        )
    };
}

fn regular_file_identity(handle: RawHandle) -> Option<FileIdentity> {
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
    Some(FileIdentity {
        volume: info.dwVolumeSerialNumber,
        index_high: info.nFileIndexHigh,
        index_low: info.nFileIndexLow,
    })
}

fn open_metadata_probe(wide_path: &[u16]) -> Option<OwnedHandle> {
    // SAFETY: `wide_path` is NUL-terminated UTF-16; security attributes and template handle
    // are null. `dwDesiredAccess = 0` performs a metadata-only open and
    // `FILE_FLAG_OPEN_REPARSE_POINT` prevents following symlinks or junctions.
    let raw = unsafe {
        CreateFileW(
            wide_path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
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
