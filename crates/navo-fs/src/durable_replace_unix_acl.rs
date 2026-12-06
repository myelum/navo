//! Platform-specific exclusive `0700` staging-directory and extended-ACL verification on Unix.
use std::{fs, io};

#[cfg(test)]
use rustix::fs::fstat;
use rustix::fs::{FileType, Mode, Stat};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use rustix::io::Errno;
use rustix::process::{Uid, geteuid};

/// Verifies `stage_fd` has no extended ACLs that could grant another principal access despite
/// `0700` mode bits. Fails closed with `PermissionDenied` if any ACL is present or unverifiable.
#[cfg(target_os = "linux")]
fn verify_no_extended_acl(stage_fd: &fs::File) -> io::Result<()> {
    const ACL_XATTRS: [&str; 4] = [
        "system.posix_acl_access",
        "system.posix_acl_default",
        "system.nfs4_acl",
        "system.richacl",
    ];
    for attr in ACL_XATTRS {
        match rustix::fs::fgetxattr_query(stage_fd, attr) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("staging directory has extended ACL attribute {attr}"),
                ));
            }
            Err(Errno::NODATA | Errno::OPNOTSUPP | Errno::NOSYS) => {}
            Err(err) => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("could not verify staging directory ACL exclusivity: {err}"),
                ));
            }
        }
    }
    Ok(())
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
    let err = io::Error::last_os_error();
    let code = err.raw_os_error();
    if code == Some(Errno::NOENT.raw_os_error())
        || code == Some(Errno::NOTSUP.raw_os_error())
        || code == Some(Errno::OPNOTSUPP.raw_os_error())
    {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("could not verify staging directory ACL exclusivity: {err}"),
    ))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn verify_no_extended_acl(_stage_fd: &fs::File) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "cannot verify staging directory ACL exclusivity on this Unix platform",
    ))
}

/// Verifies `stat` and `stage_fd` describe a same-filesystem directory owned by `euid` with
/// `0700` access and no extended ACLs that could weaken exclusive control.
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
            "failed to establish exclusively controlled 0700 staging directory",
        ));
    }
    verify_no_extended_acl(stage_fd)
}

#[cfg(test)]
pub(crate) fn verify_exclusive_stage_dir(stage_fd: &fs::File, parent_dev: i128) -> io::Result<()> {
    let stat = fstat(stage_fd)?;
    verify_exclusive_stage_dir_stat(&stat, stage_fd, parent_dev)
}
