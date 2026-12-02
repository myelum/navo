use navo_store::{JobId, JobState};

use super::offer_locked;
use crate::jobs::{SharedJournal, lock};

pub(crate) fn claim_undo(
    journal: &SharedJournal,
    job: JobId,
    state: JobState,
) -> Result<(), String> {
    let mut journal = lock(journal);
    let latest = offer_locked(&journal)?;
    let expected = u64::try_from(job.0).ok();
    if latest.map(|offer| offer.job) != expected {
        return Err(navo_l10n::tr("undo-nothing"));
    }
    journal
        .finish(job, state)
        .map_err(|error| error.to_string())
}
