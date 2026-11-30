//! The temporary files of the copy jobs running now. Listings leave them out, so a copy in
//! progress shows no odd names in its folder; what a job leaves behind shows once it ends.

use std::sync::{Mutex, MutexGuard, PoisonError};

use navo_core::TEMP_SUFFIX;

/// The name prefix of each running job's temporaries.
static RUNNING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Counts a job's temporaries as running until dropped.
pub(crate) struct Running(String);

impl Running {
    /// `namespace` is the one the job names its temporaries with.
    pub(crate) fn new(namespace: &str) -> Self {
        let prefix = format!("{TEMP_SUFFIX}-{namespace}-");
        running().push(prefix.clone());
        Self(prefix)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut prefixes = running();
        if let Some(at) = prefixes.iter().position(|prefix| *prefix == self.0) {
            prefixes.swap_remove(at);
        }
    }
}

fn running() -> MutexGuard<'static, Vec<String>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether `name` is a temporary file of a job running now.
pub(crate) fn is_running_temporary(name: &str) -> bool {
    // Almost no name gets past the first check, so listings rarely take the lock.
    name.starts_with(TEMP_SUFFIX)
        && running()
            .iter()
            .any(|prefix| name.starts_with(prefix.as_str()))
}
