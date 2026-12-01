//! Derives a 1..=99 build percentage from the two rising MFT enumeration passes.

/// Tracks the last observed MFT record cursor and pass number (1 = folders, 2 = files).
#[derive(Debug)]
pub(super) struct BuildProgress {
    last: u64,
    pass: u8,
}

impl Default for BuildProgress {
    fn default() -> Self {
        Self::new()
    }
}

impl BuildProgress {
    /// Starts tracking a fresh two-pass build at pass 1, cursor 0.
    pub(super) const fn new() -> Self {
        Self { last: 0, pass: 1 }
    }

    /// Maps the current 48-bit MFT cursor and total MFT slots to a percentage in `1..=99`.
    pub(super) fn percent(&mut self, cursor: u64, total: u64) -> u8 {
        if total == 0 {
            return 1;
        }
        if cursor < self.last {
            self.pass = 2;
        }
        self.last = cursor;
        let base = u64::from(self.pass.saturating_sub(1)) * 49;
        let step = (u128::from(cursor.min(total)) * 49 / u128::from(total)) as u64;
        (1 + base + step).clamp(1, 99) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_rising_passes_advance_percent_from_1_to_99() {
        let mut progress = BuildProgress::new();
        let total = 1_000;
        let got: Vec<u8> = [0, total / 2, total, 0, total / 2, total]
            .into_iter()
            .map(|cursor| progress.percent(cursor, total))
            .collect();
        assert_eq!(got, [1, 25, 50, 50, 74, 99]);
    }

    #[test]
    fn zero_total_reports_one_percent() {
        let mut progress = BuildProgress::new();
        assert_eq!(progress.percent(0, 0), 1);
        assert_eq!(progress.percent(500, 0), 1);
    }

    #[test]
    fn cursor_above_total_stays_within_its_pass() {
        let mut progress = BuildProgress::new();
        assert_eq!(progress.percent(1_500, 1_000), 50);
        assert_eq!(progress.percent(0, 1_000), 50);
        assert_eq!(progress.percent(1_500, 1_000), 99);
    }
}
