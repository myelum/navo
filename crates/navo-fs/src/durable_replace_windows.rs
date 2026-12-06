//! Windows handle-bound write-through atomic replacement and raw-volume persistence barrier.
#![allow(
    unsafe_code,
    reason = "Windows volume and handle-bound rename APIs lack safe wrappers"
)]

use std::ffi::OsString;
use std::mem::offset_of;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::{fs, io, path::Path};

use windows_sys::Win32::Foundation::{
    ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED,
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_FLAG_WRITE_THROUGH, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_DATA, FileRenameInfo, FileRenameInfoEx,
    GetVolumeInformationByHandleW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    SYNCHRONIZE, SetFileInformationByHandle,
};

const RENAME_REPLACE_IF_EXISTS: u32 = 0x0000_0001;
const RENAME_POSIX_SEMANTICS: u32 = 0x0000_0002;
const STAGED_ACCESS: u32 = FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | DELETE | SYNCHRONIZE;
const STAGED_SHARE: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
const STAGED_FLAGS: u32 = FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_WRITE_THROUGH;

/// Owned write-through handle to the staged sibling file kept open across flush and rename.
pub(super) struct StagedFile {
    handle: fs::File,
}

impl StagedFile {
    pub(super) fn flush(&self) -> io::Result<()> {
        self.handle.sync_all()
    }
}

pub(super) fn create_staged_sibling(path: &Path) -> io::Result<fs::File> {
    let units = verbatim_units(path)?;
    // `.write(true)` is required by Rust std's `OpenOptions` validation alongside `.create_new(true)`
    // even when `.access_mode(...)` overrides the final Win32 `dwDesiredAccess` mask.
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode(STAGED_ACCESS)
        .share_mode(STAGED_SHARE)
        .custom_flags(STAGED_FLAGS)
        .open(OsString::from_wide(&units))
}

pub(super) fn adopt_staged(handle: fs::File) -> io::Result<StagedFile> {
    let attrs = handle.metadata()?.file_attributes();
    if attrs & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "staged source must be a regular non-reparse file",
        ));
    }
    Ok(StagedFile { handle })
}

/// Opens the actual containing local volume for flushing; lookup/access failures stop replacement.
pub(super) fn open_barrier(parent: &Path) -> io::Result<fs::File> {
    let name = wide_nul(&fs::canonicalize(parent.join("."))?)?;
    let mut mount = vec![0; name.len() + 1];
    let capacity = u32::try_from(mount.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut guid = [0; 50];
    // SAFETY: input is absolute and NUL-terminated; output buffers match the supplied capacities.
    unsafe {
        checked(GetVolumePathNameW(
            name.as_ptr(),
            mount.as_mut_ptr(),
            capacity,
        ))?;
        checked(GetVolumeNameForVolumeMountPointW(
            mount.as_ptr(),
            guid.as_mut_ptr(),
            50,
        ))?;
    }
    let mut guid: Vec<u16> = guid.into_iter().take_while(|&unit| unit != 0).collect();
    guid.pop(); // A volume handle must omit the root directory's trailing backslash.
    fs::File::options()
        .write(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(OsString::from_wide(&guid))
}

/// Opens the staged source file via verbatim (`\\?\`) path with `FILE_FLAG_OPEN_REPARSE_POINT
/// | FILE_FLAG_WRITE_THROUGH` so rename requests write metadata through the cache to disk.
pub(super) fn open_staged(source: &Path) -> io::Result<StagedFile> {
    let source_units = verbatim_units(source)?;
    let handle = fs::OpenOptions::new()
        .access_mode(STAGED_ACCESS)
        .share_mode(STAGED_SHARE)
        .custom_flags(STAGED_FLAGS)
        .open(OsString::from_wide(&source_units))?;
    adopt_staged(handle)
}

/// Replaces `target` via the already-flushed write-through `staged` handle. Uses NTFS
/// `FileRenameInfoEx`; without a raw-volume barrier, requires NTFS (verified via
/// `GetVolumeInformationByHandleW`) and `FileRenameInfoEx`, failing closed with `Unsupported`
/// otherwise. With a raw-volume barrier, falls back to handle-bound `FileRenameInfo` when
/// `FileRenameInfoEx` is unsupported.
pub(super) fn replace_staged(
    staged: &StagedFile,
    target: &Path,
    has_volume_barrier: bool,
) -> io::Result<()> {
    if !has_volume_barrier && !is_ntfs_handle(&staged.handle)? {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "non-admin durable replace requires NTFS when volume barrier is unavailable",
        ));
    }
    let target_units = verbatim_units(target)?;
    match rename_handle(&staged.handle, &target_units, true) {
        Ok(()) => Ok(()),
        Err(error) if is_posix_rename_unsupported(&error) => {
            if has_volume_barrier {
                rename_handle(&staged.handle, &target_units, false)
            } else {
                Err(io::Error::new(io::ErrorKind::Unsupported, error))
            }
        }
        Err(error) => Err(error),
    }
}

fn is_ntfs_handle(handle: &fs::File) -> io::Result<bool> {
    const NTFS: [u16; 4] = [b'N' as u16, b'T' as u16, b'F' as u16, b'S' as u16];
    let mut fs_name = [0u16; 32];
    // SAFETY: `handle` is live and `fs_name` buffer length matches the passed capacity (32).
    checked(unsafe {
        GetVolumeInformationByHandleW(
            handle.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            fs_name.as_mut_ptr(),
            32,
        )
    })?;
    let len = fs_name
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(fs_name.len());
    Ok(fs_name[..len] == NTFS)
}

fn is_posix_rename_unsupported(error: &io::Error) -> bool {
    let Some(code) = error.raw_os_error().and_then(|raw| u32::try_from(raw).ok()) else {
        return false;
    };
    matches!(
        code,
        ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED | ERROR_INVALID_PARAMETER
    )
}

fn rename_handle(handle: &fs::File, target_units: &[u16], posix: bool) -> io::Result<()> {
    let name_bytes = target_units
        .len()
        .checked_mul(size_of::<u16>())
        .and_then(|bytes| u32::try_from(bytes).ok())
        .ok_or(io::ErrorKind::InvalidInput)?;
    let header_size = offset_of!(FILE_RENAME_INFO, FileName);
    let total_bytes = header_size
        .checked_add(target_units.len().saturating_add(1) * size_of::<u16>())
        .ok_or(io::ErrorKind::InvalidInput)?;
    let total_len = u32::try_from(total_bytes).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut storage = vec![0u64; total_bytes.div_ceil(size_of::<u64>())];
    let base = storage.as_mut_ptr().cast::<u8>();

    // SAFETY: `storage` is 8-byte aligned (matching `FILE_RENAME_INFO`), zeroed, and sized to
    // hold the header plus `target_units` and a trailing NUL code unit.
    unsafe {
        let info = base.cast::<FILE_RENAME_INFO>();
        let class = if posix {
            (*info).Anonymous.Flags = RENAME_REPLACE_IF_EXISTS | RENAME_POSIX_SEMANTICS;
            FileRenameInfoEx
        } else {
            (*info).Anonymous.ReplaceIfExists = true;
            FileRenameInfo
        };
        (*info).RootDirectory = std::ptr::null_mut();
        (*info).FileNameLength = name_bytes;
        let dest = base.add(header_size).cast::<u16>();
        std::ptr::copy_nonoverlapping(target_units.as_ptr(), dest, target_units.len());
        checked(SetFileInformationByHandle(
            handle.as_raw_handle(),
            class,
            base.cast(),
            total_len,
        ))
    }
}

fn verbatim_units(path: &Path) -> io::Result<Vec<u16>> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::path::absolute(path)?
    };
    let units: Vec<u16> = absolute.as_os_str().encode_wide().collect();
    if units.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(to_verbatim_utf16(&units))
}

fn wide_nul(path: &Path) -> io::Result<Vec<u16>> {
    let mut units = verbatim_units(path)?;
    units.push(0);
    Ok(units)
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

fn checked(ok: i32) -> io::Result<()> {
    (ok != 0).then_some(()).ok_or_else(io::Error::last_os_error)
}
