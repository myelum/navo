//! Platform-specific cross-UID `0700` staging-directory, ACL, and parent-safety verification.
use std::{fs, io};

use rustix::fs::{FileType, Mode, Stat, fstat};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use rustix::io::Errno;
use rustix::process::{Uid, geteuid};

#[cfg(target_os = "linux")]
pub(crate) const EXT4_SUPER_MAGIC: u64 = 0x0000_EF53;
#[cfg(target_os = "linux")]
pub(crate) const TMPFS_MAGIC: u64 = 0x0102_1994;
#[cfg(target_os = "linux")]
pub(crate) const RAMFS_MAGIC: u64 = 0x8584_58F6;
#[cfg(target_os = "linux")]
pub(crate) const BTRFS_SUPER_MAGIC: u64 = 0x9123_683E;
#[cfg(target_os = "linux")]
pub(crate) const XFS_SUPER_MAGIC: u64 = 0x5846_5342;
#[cfg(target_os = "linux")]
pub(crate) const F2FS_SUPER_MAGIC: u64 = 0xF2F5_2010;
#[cfg(target_os = "linux")]
pub(crate) const OVERLAYFS_SUPER_MAGIC: u64 = 0x794C_7630;

/// Linux local kernel filesystems that enforce only POSIX mode bits plus optional kernel POSIX
/// ACLs (`system.posix_acl_*`) and never implement an independent non-POSIX ACL engine.
#[cfg(target_os = "linux")]
fn is_local_posix_only_fs(fs_type: u64) -> bool {
    matches!(
        fs_type,
        EXT4_SUPER_MAGIC
            | TMPFS_MAGIC
            | RAMFS_MAGIC
            | BTRFS_SUPER_MAGIC
            | XFS_SUPER_MAGIC
            | F2FS_SUPER_MAGIC
            | OVERLAYFS_SUPER_MAGIC
    )
}

/// Classifies one Linux `fgetxattr` query result for ACL exclusivity.
///
/// Only whitelisted local POSIX-only kernel filesystems (`is_local_posix_only_fs`) may pass on
/// `ENODATA` (absent attribute) or `EOPNOTSUPP`/`ENOSYS` (unsupported xattr query). Network,
/// FUSE, ZFS, and unknown filesystems always fail closed with `PermissionDenied` — even on
/// `ENODATA` — because they may enforce an alternate ACL representation not exposed under the
/// queried xattr names.
#[cfg(target_os = "linux")]
pub(crate) fn classify_linux_acl_xattr(
    attr: &str,
    query: Result<usize, Errno>,
    fs_type: u64,
) -> io::Result<()> {
    match query {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("staging directory has extended ACL attribute {attr}"),
        )),
        Err(Errno::NODATA | Errno::OPNOTSUPP | Errno::NOSYS) if is_local_posix_only_fs(fs_type) => {
            Ok(())
        }
        Err(Errno::NODATA | Errno::OPNOTSUPP | Errno::NOSYS) => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "filesystem {fs_type:#x} has unverified ACL semantics for {attr}; \
                 cannot verify exclusivity"
            ),
        )),
        Err(err) => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("could not verify staging directory ACL exclusivity ({attr}): {err}"),
        )),
    }
}

#[cfg(target_os = "linux")]
fn verify_linux_acl_xattrs(fd: &fs::File, attrs: &[&str]) -> io::Result<()> {
    let statfs = rustix::fs::fstatfs(fd).map_err(|err| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("could not inspect filesystem type for ACL verification: {err}"),
        )
    })?;
    #[cfg(target_pointer_width = "64")]
    let fs_type = statfs.f_type as u64;
    #[cfg(target_pointer_width = "32")]
    let fs_type = u64::from(statfs.f_type as u32);
    for attr in attrs {
        classify_linux_acl_xattr(attr, rustix::fs::fgetxattr_query(fd, *attr), fs_type)?;
    }
    Ok(())
}

/// Verifies `stage_fd` has no extended ACLs that could grant another principal access despite
/// `0700` mode bits. Fails closed with `PermissionDenied` if any ACL is present or unverifiable.
#[cfg(target_os = "linux")]
fn verify_no_extended_acl(stage_fd: &fs::File) -> io::Result<()> {
    const STAGE_ACL_XATTRS: [&str; 4] = [
        "system.posix_acl_access",
        "system.posix_acl_default",
        "system.nfs4_acl",
        "system.richacl",
    ];
    verify_linux_acl_xattrs(stage_fd, &STAGE_ACL_XATTRS)
}

/// Verifies `parent_fd` carries no extended access ACLs (excluding `system.posix_acl_default`,
/// which only applies to newly created children and does not grant write access on `parent_fd`).
#[cfg(target_os = "linux")]
fn verify_no_extended_access_acl(parent_fd: &fs::File) -> io::Result<()> {
    const ACCESS_ACL_XATTRS: [&str; 3] = [
        "system.posix_acl_access",
        "system.nfs4_acl",
        "system.richacl",
    ];
    verify_linux_acl_xattrs(parent_fd, &ACCESS_ACL_XATTRS)
}

/// Classifies `errno` after a NULL return from Darwin `acl_get_fd_np(fd, ACL_TYPE_EXTENDED)`.
///
/// Only `ENOENT` (supported absence) proves no extended ACL exists; `ENOTSUP`, `EOPNOTSUPP`,
/// and all other errors fail closed with `PermissionDenied`.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn classify_macos_acl_null_errno(err: io::Error, enoent: i32) -> io::Result<()> {
    if err.raw_os_error() == Some(enoent) {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("could not verify staging directory ACL exclusivity: {err}"),
    ))
}

/// Verifies `stage_fd` has no Darwin extended ACL via `acl_get_fd_np(fd, ACL_TYPE_EXTENDED)`.
#[cfg(target_os = "macos")]
#[allow(
    unsafe_code,
    reason = "macOS extended ACL inspection requires Darwin acl_get_fd_np"
)]
fn verify_no_extended_acl(stage_fd: &fs::File) -> io::Result<()> {
    use std::ffi::{c_int, c_void};
    use std::os::fd::AsRawFd;

    // Darwin `<sys/acl.h>` constant for extended (NFSv4-style) ACLs.
    const ACL_TYPE_EXTENDED: c_int = 0x0000_0100;

    unsafe extern "C" {
        fn acl_get_fd_np(fd: c_int, acl_type: c_int) -> *mut c_void;
        fn acl_free(obj_p: *mut c_void) -> c_int;
    }

    // SAFETY: `stage_fd` is a valid open directory fd; `acl_get_fd_np` returns either NULL (with
    // errno set) or a Darwin-allocated `acl_t` that we release immediately via `acl_free`.
    let acl = unsafe { acl_get_fd_np(stage_fd.as_raw_fd(), ACL_TYPE_EXTENDED) };
    if !acl.is_null() {
        // SAFETY: `acl` is a non-null `acl_t` returned by `acl_get_fd_np`.
        let _ = unsafe { acl_free(acl) };
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "staging directory has an extended ACL",
        ));
    }
    classify_macos_acl_null_errno(io::Error::last_os_error(), Errno::NOENT.raw_os_error())
}

#[cfg(target_os = "macos")]
fn verify_no_extended_access_acl(parent_fd: &fs::File) -> io::Result<()> {
    verify_no_extended_acl(parent_fd)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn verify_no_extended_acl(_stage_fd: &fs::File) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "cannot verify staging directory ACL exclusivity on this Unix platform",
    ))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn verify_no_extended_access_acl(parent_fd: &fs::File) -> io::Result<()> {
    verify_no_extended_acl(parent_fd)
}

/// Verifies `stat` and `stage_fd` describe a same-filesystem directory owned by `euid` with
/// `0700` access and no extended ACLs that could grant other UIDs access (cross-UID isolation;
/// same-UID processes share discretionary privilege under POSIX).
pub(super) fn verify_exclusive_stage_dir_stat(
    stat: &Stat,
    stage_fd: &fs::File,
    parent_dev: i128,
) -> io::Result<()> {
    let mode = Mode::from_raw_mode(stat.st_mode);
    let exclusive = FileType::from_raw_mode(stat.st_mode) == FileType::Directory
        && i128::from(stat.st_dev) == parent_dev
        && Uid::from_raw(stat.st_uid) == geteuid()
        && mode.contains(Mode::RWXU)
        && !mode.intersects(Mode::RWXG | Mode::RWXO);
    if !exclusive {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "failed to establish cross-UID isolated 0700 staging directory",
        ));
    }
    verify_no_extended_acl(stage_fd)
}

/// Returns `true` only when `parent_dir` prevents other UIDs from renaming or replacing
/// `euid`-owned entries inside it: either `parent_dir` is owned by `euid` with no group/other
/// write bits, or it has the sticky bit (`S_ISVTX`) and is owned by `euid` or root, and in both
/// cases carries no extended access ACLs.
///
/// POSIX security boundary: this provides cross-UID isolation only. Same-UID processes share
/// discretionary privilege over the user's `0700` directories and targets under POSIX and no
/// `unlinkat_by_inode` syscall exists; callers combine this with live-handle `(dev, ino)` pinning
/// and unique `O_EXCL`/`mkdirat` staging names rather than claiming mutual exclusion against
/// concurrent same-UID writers.
pub(crate) fn parent_prevents_foreign_swap(parent_dir: &fs::File) -> bool {
    let Ok(stat) = fstat(parent_dir) else {
        return false;
    };
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
        return false;
    }
    let mode = Mode::from_raw_mode(stat.st_mode);
    let uid = Uid::from_raw(stat.st_uid);
    let euid = geteuid();
    let owner_only_write = uid == euid && !mode.intersects(Mode::WGRP | Mode::WOTH);
    let sticky_protected = mode.contains(Mode::SVTX) && (uid == euid || uid.is_root());
    if !owner_only_write && !sticky_protected {
        return false;
    }
    verify_no_extended_access_acl(parent_dir).is_ok()
}

#[cfg(test)]
pub(crate) fn verify_exclusive_stage_dir(stage_fd: &fs::File, parent_dev: i128) -> io::Result<()> {
    let stat = fstat(stage_fd)?;
    verify_exclusive_stage_dir_stat(&stat, stage_fd, parent_dev)
}
