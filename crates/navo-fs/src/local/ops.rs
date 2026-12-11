use std::fs::{self, File};
use std::time::Duration;

use navo_core::{FsError, FsErrorKind, Location, LockHolder};
use navo_git::cli::{GitPause, stop_under};

#[cfg(windows)]
use super::win_copy::{self, CopyProgress};
use super::{LocalFs, error, io_error, lock_holders, os_path};
use crate::{CancelToken, ProviderOps};

/// How long a file operation waits for Git reads in its folder to stop.
const GIT_STOP_WAIT: Duration = Duration::from_secs(3);

/// Stops Git reads in `location` and keeps new ones out until the returned guard drops.
fn git_paused(location: &Location) -> Result<GitPause, FsError> {
    stop_under(&os_path(location)?, GIT_STOP_WAIT).map_err(|_| git_busy(location))
}

/// The Locked error for a pause held by a write session; Git is named even when no handle is.
fn git_busy(location: &Location) -> FsError {
    FsError {
        kind: FsErrorKind::Locked,
        location: Some(location.clone()),
        os_code: None,
        holders: with_git_holder(lock_holders(location)),
    }
}

/// Appends the expected `git.exe` holder unless the system already named it.
fn with_git_holder(mut holders: Vec<LockHolder>) -> Vec<LockHolder> {
    if !holders
        .iter()
        .any(|holder| holder.name.eq_ignore_ascii_case("git.exe"))
    {
        holders.push(LockHolder {
            name: "git.exe".into(),
            pid: 0,
        });
    }
    holders
}

#[cfg(any(windows, test))]
fn shell_drops_trailing_dot_or_space(path: &std::path::Path) -> bool {
    path.components().any(|component| {
        matches!(
            component.as_os_str().as_encoded_bytes().last(),
            Some(b'.' | b' ')
        )
    })
}

/// Maps a Windows shell / COM / Win32 recycle error code (`HRESULT` or Win32 error) to `FsErrorKind`.
#[cfg(any(windows, test))]
fn windows_recycle_error_kind(code: i32) -> FsErrorKind {
    let raw = code.cast_unsigned();
    if raw & 0xFFFF_0000 == 0x8007_0000 {
        return match raw & 0xFFFF {
            995 => FsErrorKind::Cancelled,
            win32 => FsErrorKind::from_windows_code(win32),
        };
    }
    match raw {
        0x8027_0027 | 0x8027_0028 | 0x8003_0020 => FsErrorKind::SharingViolation,
        0x8003_0021 => FsErrorKind::Locked,
        0x8027_0002 | 0x8027_0021 | 0x8027_0022 | 0x8027_003F => FsErrorKind::AccessDenied,
        0x8027_0023 | 0x8027_0024 => FsErrorKind::NotFound,
        0x8027_0025 | 0x8027_0026 => FsErrorKind::NetworkLost,
        0x8027_000E | 0x8027_0032 | 0x8027_0033 => FsErrorKind::DiskFull,
        0x8027_001D | 0x8027_001E | 0x8027_0038 => FsErrorKind::PathTooLong,
        0x8027_001B | 0x8027_001C | 0x8027_001F => FsErrorKind::NameInvalid,
        0x8027_0000 | 0x8027_0001 | 995 => FsErrorKind::Cancelled,
        other => FsErrorKind::from_windows_code(other),
    }
}

/// Maps `trash::Error::Os` error codes using Windows HRESULT rules on Windows and errno on Unix.
fn recycle_os_kind(code: i32) -> FsErrorKind {
    #[cfg(windows)]
    {
        windows_recycle_error_kind(code)
    }
    #[cfg(not(windows))]
    {
        #[cfg(test)]
        if code < 0 {
            return windows_recycle_error_kind(code);
        }
        FsErrorKind::from_errno(code)
    }
}

/// Attaches Restart Manager lock holders for sharing/lock failures, or upgrades an opaque shell
/// `Unknown` error to `SharingViolation` when an active holder is found.
fn attach_recycle_holders(
    kind: FsErrorKind,
    os_code: Option<i32>,
    location: &Location,
    lookup_holders: impl FnOnce() -> Vec<LockHolder>,
) -> FsError {
    let (kind, holders) = match kind {
        FsErrorKind::SharingViolation | FsErrorKind::Locked => (kind, lookup_holders()),
        FsErrorKind::Unknown => {
            let found = lookup_holders();
            let upgraded = if found.is_empty() {
                kind
            } else {
                FsErrorKind::SharingViolation
            };
            (upgraded, found)
        }
        _ => (kind, Vec::new()),
    };
    FsError {
        kind,
        location: Some(location.clone()),
        os_code,
        holders,
    }
}

/// Maps a `trash::delete` failure to a typed `FsError`, attributing lock holders on sharing/lock errors.
fn map_recycle_error(
    failure: &trash::Error,
    location: &Location,
    lookup_holders: impl FnOnce() -> Vec<LockHolder>,
) -> FsError {
    match failure {
        #[cfg(all(unix, not(target_os = "macos")))]
        trash::Error::FileSystem { source, .. } => io_error(source, location),
        trash::Error::Os { code, .. } => attach_recycle_holders(
            recycle_os_kind(*code),
            Some(*code),
            location,
            lookup_holders,
        ),
        trash::Error::TargetedRoot | trash::Error::ConvertOsString { .. } => {
            error(FsErrorKind::NameInvalid, location)
        }
        trash::Error::CouldNotAccess { .. } => error(FsErrorKind::AccessDenied, location),
        trash::Error::CanonicalizePath { .. } => error(FsErrorKind::NotFound, location),
        _ => attach_recycle_holders(FsErrorKind::Unknown, None, location, lookup_holders),
    }
}

impl ProviderOps for LocalFs {
    fn pause_git(&self, location: &Location) -> Result<Option<crate::GitPauseGuard>, FsError> {
        git_paused(location).map(|pause| Some(crate::GitPauseGuard::new(pause)))
    }

    fn copy_file_owned(
        &self,
        request: crate::OwnedCopy<'_>,
        control: crate::CopyControl<'_>,
    ) -> Result<u64, FsError> {
        super::owned::copy(request, control)
    }

    /// Takes the proof from the handle the copy reads: `CopyFile2`'s source handle on Windows.
    fn copy_moved_file(
        &self,
        request: crate::MoveCopy<'_>,
        control: crate::CopyControl<'_>,
    ) -> Result<(u64, Option<crate::CopiedSource>), FsError> {
        #[cfg(windows)]
        {
            win_copy::copy_moved(request, control, &self.auto_tuning)
        }
        #[cfg(not(windows))]
        {
            super::owned::copy_moved(request, control).map(|(written, read)| (written, Some(read)))
        }
    }

    // On Windows, keep the `ProviderOps` default (`CopyFile2`) so verified copies/moves preserve
    // NTFS alternate data streams (`Zone.Identifier`), file attributes, unbuffered I/O, and SMB
    // server-side copy offload.
    #[cfg(not(windows))]
    fn copy_file_verified(
        &self,
        request: crate::MoveCopy<'_>,
        control: crate::CopyControl<'_>,
    ) -> Result<crate::VerifiedCopy, FsError> {
        super::copy_pump::copy_stream_hashed(request, control).map(|(written, _, digest)| {
            crate::VerifiedCopy {
                written,
                source: None,
                digest,
            }
        })
    }

    #[cfg(not(windows))]
    fn copy_moved_file_verified(
        &self,
        request: crate::MoveCopy<'_>,
        control: crate::CopyControl<'_>,
    ) -> Result<crate::VerifiedCopy, FsError> {
        super::copy_pump::copy_stream_hashed(request, control).map(|(written, read, digest)| {
            crate::VerifiedCopy {
                written,
                source: Some(read),
                digest,
            }
        })
    }

    fn write_new(
        &self,
        request: crate::StreamWrite<'_>,
        control: crate::CopyControl<'_>,
    ) -> Result<u64, FsError> {
        super::stream::write_new(request, control)
    }

    #[cfg(windows)]
    fn remove_owned_file(
        &self,
        location: &Location,
        identity: crate::FileIdentity,
    ) -> Result<(), FsError> {
        super::owned_windows::remove(&os_path(location)?, identity)
            .map_err(|error| io_error(&error, location))
    }

    #[cfg(windows)]
    fn remove_copied_source(
        &self,
        location: &Location,
        expected: crate::CopiedSource,
    ) -> Result<(), FsError> {
        let path = os_path(location)?;
        match super::owned_windows::remove_unchanged(&path, expected) {
            Ok(true) => Ok(()),
            Ok(false) => Err(FsError {
                location: Some(location.clone()),
                ..FsError::new(FsErrorKind::ChangedOnDisk)
            }),
            Err(error) => Err(io_error(&error, location)),
        }
    }

    /// Reads creation time and attribute bits too, through one handle opened by path, so a source
    /// proof without a file ID (FAT, exFAT) can match. Unlike the default, this never returns an
    /// error: any failure to open or read the path is `None`, which matches no proof, so a
    /// rollback keeps its copy and reports it as kept.
    #[cfg(windows)]
    fn copied_source_at(
        &self,
        location: &Location,
    ) -> Result<Option<crate::CopiedSource>, FsError> {
        Ok(os_path(location)
            .ok()
            .and_then(|path| super::owned_windows::source_at(&path)))
    }

    #[cfg(windows)]
    fn hide_retained(
        &self,
        location: &Location,
        identity: crate::FileIdentity,
    ) -> Result<(), FsError> {
        super::hidden::set(&os_path(location)?, identity)
            .map_err(|error| io_error(&error, location))
    }
    fn available_space(&self, location: &Location) -> Result<Option<u64>, FsError> {
        super::space::available(&os_path(location)?).map_err(|error| io_error(&error, location))
    }

    fn supports_atomic_rename(&self) -> bool {
        cfg!(any(windows, target_os = "linux"))
    }

    fn rename_atomic(&self, source: &Location, target: &Location) -> Result<(), FsError> {
        let _git = git_paused(source)?;
        super::platform::rename_atomic(&os_path(source)?, &os_path(target)?)
            .map_err(|error| io_error(&error, source))
    }

    fn mount_identity(&self, location: &Location) -> Result<Option<u64>, FsError> {
        super::identity::mount(&os_path(location)?).map_err(|error| io_error(&error, location))
    }

    fn file_identity(&self, location: &Location) -> Result<Option<crate::FileIdentity>, FsError> {
        super::identity::read(&os_path(location)?).map_err(|error| io_error(&error, location))
    }

    fn create_folder(&self, location: &Location) -> Result<(), FsError> {
        let path = os_path(location)?;
        fs::create_dir(&path).map_err(|e| io_error(&e, location))
    }

    #[cfg(unix)]
    fn create_private_folder(&self, location: &Location) -> Result<(), FsError> {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(os_path(location)?)
            .map_err(|e| io_error(&e, location))
    }

    #[cfg(unix)]
    fn restrict_to_owner(&self, location: &Location) -> Result<(), FsError> {
        use std::os::unix::fs::PermissionsExt;
        let path = os_path(location)?;
        let found = fs::symlink_metadata(&path).map_err(|e| io_error(&e, location))?;
        if !found.is_dir() {
            return Err(FsError {
                location: Some(location.clone()),
                ..FsError::new(FsErrorKind::NameInvalid)
            });
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))
            .map_err(|e| io_error(&e, location))
    }

    #[cfg(unix)]
    fn unix_access(&self, location: &Location) -> Result<Option<crate::UnixAccess>, FsError> {
        use std::os::unix::fs::MetadataExt;
        let found = fs::symlink_metadata(os_path(location)?).map_err(|e| io_error(&e, location))?;
        Ok(Some(crate::UnixAccess {
            owner: found.uid(),
            mode: found.mode(),
        }))
    }

    #[cfg(windows)]
    fn owned_by_current_user(&self, location: &Location) -> Result<Option<bool>, FsError> {
        super::win_owner::of_path(&os_path(location)?).map_err(|e| io_error(&e, location))
    }

    #[cfg(windows)]
    fn volume_root(&self, location: &Location) -> Result<Option<Location>, FsError> {
        let mount = super::win_volume::mount_point(&os_path(location)?)
            .map_err(|e| io_error(&e, location))?;
        Ok(
            std::iter::successors(Some(location.clone()), Location::parent).find(|level| {
                os_path(level).is_ok_and(|path| super::win_volume::is_mount_point(&path, &mount))
            }),
        )
    }

    fn create_file(&self, location: &Location) -> Result<(), FsError> {
        File::options()
            .write(true)
            .create_new(true)
            .open(os_path(location)?)
            .map(drop)
            .map_err(|e| io_error(&e, location))
    }

    #[cfg(windows)]
    fn copy_file(
        &self,
        source: &Location,
        target: &Location,
        progress: &mut dyn FnMut(u64),
        cancel: &CancelToken,
    ) -> Result<u64, FsError> {
        win_copy::copy(
            source,
            target,
            &self.auto_tuning,
            CopyProgress::new(progress, cancel),
        )
    }

    #[cfg(not(windows))]
    fn copy_file(
        &self,
        source: &Location,
        target: &Location,
        progress: &mut dyn FnMut(u64),
        cancel: &CancelToken,
    ) -> Result<u64, FsError> {
        let mut input = File::open(os_path(source)?).map_err(|e| io_error(&e, source))?;
        let metadata = input.metadata().map_err(|e| io_error(&e, source))?;
        let target_path = os_path(target)?;
        let mut output = File::options()
            .write(true)
            .create_new(true)
            .open(&target_path)
            .map_err(|e| io_error(&e, target))?;
        let total = super::copy_pump::pump(
            &mut input,
            &mut output,
            &mut crate::CopyControl { progress, cancel },
        )
        .map_err(|failure| failure.located(source, target))?;
        output.sync_all().map_err(|e| io_error(&e, target))?;
        if let Ok(modified) = metadata.modified() {
            let _ = output.set_modified(modified);
        }
        drop(output);
        if metadata.permissions().readonly() {
            let mut permissions = metadata.permissions();
            permissions.set_readonly(true);
            let _ = fs::set_permissions(&target_path, permissions);
        }
        Ok(total)
    }

    fn replace(&self, source: &Location, target: &Location) -> Result<(), FsError> {
        let target_path = os_path(target)?;
        if fs::symlink_metadata(&target_path).is_ok_and(|m| m.is_dir()) {
            return Err(error(FsErrorKind::NameInvalid, target));
        }
        super::platform::replace(&os_path(source)?, &target_path).map_err(|e| io_error(&e, target))
    }

    fn rename(&self, source: &Location, target: &Location) -> Result<(), FsError> {
        let _git = git_paused(source)?;
        super::platform::rename_new(&os_path(source)?, &os_path(target)?)
            .map_err(|e| io_error(&e, source))
    }

    #[cfg(any(unix, windows))]
    fn rename_verified(
        &self,
        from: &Location,
        to: &Location,
        expect: &crate::MoveProof,
    ) -> Result<crate::VerifiedRename, FsError> {
        let _git = git_paused(from)?;
        super::verified::rename(from, to, expect)
    }

    fn remove_file(&self, location: &Location) -> Result<(), FsError> {
        let path = os_path(location)?;
        let result = fs::remove_file(&path);
        #[cfg(windows)]
        if let Err(failure) = &result
            && failure.raw_os_error()
                == Some(windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED.cast_signed())
        {
            let metadata = fs::symlink_metadata(&path).map_err(|e| io_error(&e, location))?;
            let mut permissions = metadata.permissions();
            if metadata.is_file() && permissions.readonly() {
                #[expect(
                    clippy::permissions_set_readonly_false,
                    reason = "on Windows this clears only the read-only attribute"
                )]
                permissions.set_readonly(false);
                fs::set_permissions(&path, permissions).map_err(|e| io_error(&e, location))?;
                return fs::remove_file(&path).map_err(|e| io_error(&e, location));
            }
        }
        result.map_err(|e| io_error(&e, location))
    }

    fn remove_link(&self, location: &Location) -> Result<(), FsError> {
        let path = os_path(location)?;
        let metadata = fs::symlink_metadata(&path).map_err(|e| io_error(&e, location))?;
        if !metadata.file_type().is_symlink() {
            return Err(error(FsErrorKind::NameInvalid, location));
        }
        fs::remove_file(&path)
            .or_else(|_| fs::remove_dir(&path))
            .map_err(|e| io_error(&e, location))
    }

    fn remove_empty_folder(&self, location: &Location) -> Result<(), FsError> {
        let _git = git_paused(location)?;
        fs::remove_dir(os_path(location)?).map_err(|e| io_error(&e, location))
    }

    fn recycle(&self, location: &Location) -> Result<(), FsError> {
        let _git = git_paused(location)?;
        let path = os_path(location)?;
        #[cfg(windows)]
        if shell_drops_trailing_dot_or_space(&path) {
            return Err(error(FsErrorKind::NameInvalid, location));
        }
        trash::delete(path)
            .map_err(|failure| map_recycle_error(&failure, location, || lock_holders(location)))
    }

    fn make_link(&self, target_of: &Location, at: &Location) -> Result<(), FsError> {
        super::link::link_at(target_of, at)
    }

    fn link_target(&self, at: &Location) -> Result<Option<Location>, FsError> {
        super::link::link_target(at)
    }

    fn link_points_at(&self, at: &Location, target_of: &Location) -> Result<bool, FsError> {
        super::link::points_at(at, target_of)
    }

    fn canonical(&self, location: &Location) -> Result<Option<Location>, FsError> {
        let real = fs::canonicalize(os_path(location)?).map_err(|e| io_error(&e, location))?;
        Ok(Location::local(super::platform::entry_name(real.as_os_str())).ok())
    }

    fn volume_serial(&self, location: &Location) -> Result<Option<u64>, FsError> {
        super::platform::volume_serial(&os_path(location)?)
            .map(Some)
            .map_err(|e| io_error(&e, location))
    }

    fn flush(&self, location: &Location) -> Result<(), FsError> {
        super::flush::flush(&os_path(location)?).map_err(|e| io_error(&e, location))
    }

    fn content_hash(&self, location: &Location, cancel: &CancelToken) -> Result<[u8; 32], FsError> {
        super::hash::blake3_of(&os_path(location)?, cancel)
            .map_err(|e| io_error(&e, location))?
            .ok_or_else(|| error(FsErrorKind::Cancelled, location))
    }

    fn content_hash_uncached(
        &self,
        location: &Location,
        cancel: &CancelToken,
    ) -> Result<crate::UncachedHash, FsError> {
        super::hash::blake3_uncached(&os_path(location)?, cancel)
            .map_err(|e| io_error(&e, location))?
            .ok_or_else(|| error(FsErrorKind::Cancelled, location))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use navo_core::{FsErrorKind, Location, LockHolder, ProviderPath};

    use super::shell_drops_trailing_dot_or_space;
    use super::{git_busy, map_recycle_error, windows_recycle_error_kind, with_git_holder};

    #[test]
    fn a_paused_git_read_is_locked_and_names_git() {
        let location = Location::local(ProviderPath::from_text("/repo")).unwrap();
        let error = git_busy(&location);
        assert_eq!(error.kind, FsErrorKind::Locked);
        assert!(error.holders.iter().any(|holder| holder.name == "git.exe"));
    }

    #[test]
    fn the_git_holder_is_added_once_and_keeps_a_real_name() {
        let added = with_git_holder(Vec::new());
        assert_eq!(
            added,
            vec![LockHolder {
                name: "git.exe".into(),
                pid: 0
            }]
        );
        let named = vec![LockHolder {
            name: "git.exe".into(),
            pid: 42,
        }];
        assert_eq!(with_git_holder(named.clone()), named);
    }

    #[test]
    fn a_name_ending_in_a_dot_cannot_be_spelled_by_the_shell() {
        assert!(shell_drops_trailing_dot_or_space(Path::new(
            "/tmp/trailingdot."
        )));
    }

    #[test]
    fn a_name_ending_in_a_space_cannot_be_spelled_by_the_shell() {
        assert!(shell_drops_trailing_dot_or_space(Path::new(
            "/tmp/trailing space "
        )));
    }

    #[test]
    fn an_ordinary_name_can_be_spelled_by_the_shell() {
        assert!(!shell_drops_trailing_dot_or_space(Path::new(
            "/tmp/ordinary.txt"
        )));
    }

    #[cfg(windows)]
    #[test]
    fn a_trailing_dot_ancestor_folder_cannot_be_spelled_by_the_shell() {
        assert!(shell_drops_trailing_dot_or_space(Path::new(
            r"\\?\C:\dotted.\ordinary.txt"
        )));
    }

    #[test]
    fn recycle_sharing_violation_hresults_attribute_lock_holders() {
        let location = Location::local(ProviderPath::from_text("/tmp/locked.txt")).unwrap();
        let holder = || {
            vec![LockHolder {
                name: "Windows PowerShell".into(),
                pid: 4242,
            }]
        };
        for code in [
            0x8027_0027_u32 as i32, // COPYENGINE_E_SHARING_VIOLATION_SRC
            0x8027_0028_u32 as i32, // COPYENGINE_E_SHARING_VIOLATION_DEST
            0x8007_0020_u32 as i32, // HRESULT_FROM_WIN32(ERROR_SHARING_VIOLATION)
            0x8003_0020_u32 as i32, // STG_E_SHAREVIOLATION
        ] {
            let err = trash::Error::Os {
                code,
                description: "in use".into(),
            };
            let mapped = map_recycle_error(&err, &location, holder);
            assert_eq!(mapped.kind, FsErrorKind::SharingViolation, "{code:#010x}");
            assert_eq!(mapped.os_code, Some(code));
            assert_eq!(mapped.holders, holder());
            assert!(
                mapped.message().contains("Windows PowerShell"),
                "{}",
                mapped.message()
            );
        }
        for code in [
            0x8007_0021_u32 as i32, // HRESULT_FROM_WIN32(ERROR_LOCK_VIOLATION)
            0x8003_0021_u32 as i32, // STG_E_LOCKVIOLATION
        ] {
            let err = trash::Error::Os {
                code,
                description: "locked".into(),
            };
            let mapped = map_recycle_error(&err, &location, holder);
            assert_eq!(mapped.kind, FsErrorKind::Locked, "{code:#010x}");
            assert_eq!(mapped.os_code, Some(code));
            assert_eq!(mapped.holders, holder());
        }
    }

    #[test]
    fn recycle_maps_copyengine_hresults_and_probes_holders_on_opaque_shell_errors() {
        let location = Location::local(ProviderPath::from_text("/tmp/item.txt")).unwrap();
        let cases = [
            (0x8027_0021_u32 as i32, FsErrorKind::AccessDenied),
            (0x8027_0002_u32 as i32, FsErrorKind::AccessDenied),
            (0x8007_0005_u32 as i32, FsErrorKind::AccessDenied),
            (0x8027_0023_u32 as i32, FsErrorKind::NotFound),
            (0x8007_0002_u32 as i32, FsErrorKind::NotFound),
            (0x8027_0032_u32 as i32, FsErrorKind::DiskFull),
            (0x8027_0038_u32 as i32, FsErrorKind::PathTooLong),
            (0x8027_001B_u32 as i32, FsErrorKind::NameInvalid),
            (0x8027_0000_u32 as i32, FsErrorKind::Cancelled),
            (0x8007_03E3_u32 as i32, FsErrorKind::Cancelled),
            (32, FsErrorKind::SharingViolation),
            (33, FsErrorKind::Locked),
        ];
        for (code, expected) in cases {
            assert_eq!(windows_recycle_error_kind(code), expected, "{code:#010x}");
        }

        let opaque = trash::Error::Os {
            code: 0x8027_0035_u32 as i32, // COPYENGINE_E_RECYCLE_UNKNOWN_ERROR
            description: "unknown".into(),
        };
        let upgraded = map_recycle_error(&opaque, &location, || {
            vec![LockHolder {
                name: "Windows PowerShell".into(),
                pid: 99,
            }]
        });
        assert_eq!(upgraded.kind, FsErrorKind::SharingViolation);
        assert_eq!(upgraded.holders.len(), 1);

        let unowned = map_recycle_error(&opaque, &location, Vec::new);
        assert_eq!(unowned.kind, FsErrorKind::Unknown);
        assert_eq!(unowned.os_code, Some(0x8027_0035_u32 as i32));
        assert!(unowned.holders.is_empty());

        let root_err = map_recycle_error(&trash::Error::TargetedRoot, &location, || {
            panic!("non-locking error should not probe Restart Manager")
        });
        assert_eq!(root_err.kind, FsErrorKind::NameInvalid);
    }

    #[cfg(windows)]
    #[test]
    fn a_trailing_dot_unc_path_cannot_be_spelled_by_the_shell() {
        assert!(shell_drops_trailing_dot_or_space(Path::new(
            r"\\?\UNC\server\share\trailingdot."
        )));
        assert!(!shell_drops_trailing_dot_or_space(Path::new(
            r"\\?\UNC\server\share\ordinary.txt"
        )));
    }
}
