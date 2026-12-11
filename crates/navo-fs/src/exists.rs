use navo_core::FsError;

#[cfg(windows)]
pub(crate) const ALREADY_EXISTS_CODES: &[i32] = &[183, 80];
#[cfg(not(windows))]
pub(crate) const ALREADY_EXISTS_CODES: &[i32] = &[17];

/// True when `error` came from an OS "already exists" collision (`EEXIST` / `ERROR_ALREADY_EXISTS`).
#[must_use]
pub fn already_exists(error: &FsError) -> bool {
    error
        .os_code
        .is_some_and(|code| ALREADY_EXISTS_CODES.contains(&code))
}
