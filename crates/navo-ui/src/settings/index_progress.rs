//! What Settings shows about the index service: per-volume state, entries, files and folders.

use gpui_kit::SharedString;
use navo_index::pipe::{
    MemoryReport, Part, SIZES_UNKNOWN_PREFIX, Status, VolumeDetail, VolumeState, VolumeStatus,
};

use crate::browser::TotalsState;

const UPDATING: u8 = 100;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum IndexState {
    #[default]
    NotRunning,
    Building,
    Updating,
    Behind,
    RebuildWaiting,
    Stale,
    Ready,
}

impl IndexState {
    /// Maps a wire `StatusV2` volume state to the Settings state enum.
    #[must_use]
    pub const fn from_volume(state: VolumeState) -> Self {
        match state {
            VolumeState::Ready => Self::Ready,
            VolumeState::Building => Self::Building,
            VolumeState::Updating => Self::Updating,
            VolumeState::Behind => Self::Behind,
            VolumeState::RebuildWaiting => Self::RebuildWaiting,
            VolumeState::Stale => Self::Stale,
        }
    }

    #[must_use]
    pub fn text(self) -> SharedString {
        let id = match self {
            Self::NotRunning => "settings-index-state-not-running",
            Self::Building => "settings-index-state-building",
            Self::Updating => "settings-index-state-updating",
            Self::Behind => "settings-index-state-behind",
            Self::RebuildWaiting => "settings-index-state-rebuild-waiting-label",
            Self::Stale => "settings-index-state-stale-label",
            Self::Ready => "settings-index-state-ready",
        };
        navo_l10n::tr(id).into()
    }
}

/// Files and folders under a volume root; the root itself is not counted.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Split {
    pub files: u64,
    pub folders: u64,
}

impl Split {
    fn plus(self, other: Self) -> Self {
        Self {
            files: self.files.saturating_add(other.files),
            folders: self.folders.saturating_add(other.folders),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VolumeProgress {
    pub root: SharedString,
    pub state: IndexState,
    /// Every name the index holds on this volume: files, folders and the root.
    pub entries: u64,
    pub percent: Option<u8>,
    /// Estimated total files on the volume, when reported by `StatusV1` or `StatusV2`.
    pub total_files: Option<u64>,
    /// Pending journal lag in bytes from `StatusV2`.
    pub lag_bytes: u64,
    /// Seconds until a deferred full rebuild starts, when `RebuildWaiting`.
    pub rebuild_in_s: Option<u32>,
    /// Number of full builds started on this volume since the service started.
    pub full_builds: u64,
    /// Seconds elapsed since the last full build completed on this volume.
    pub last_full_build_age_s: Option<u64>,
    /// Human-readable error summary when the volume is `Stale`.
    pub error: Option<SharedString>,
    /// The file/folder split, once the service answers folder totals for the root.
    pub split: Option<Split>,
}

impl VolumeProgress {
    #[must_use]
    pub fn new(root: &str, entries: u64, progress: Option<u8>) -> Self {
        let (state, percent) = match progress {
            None => (IndexState::Ready, Some(100)),
            Some(UPDATING..) => (IndexState::Updating, None),
            Some(0) => (IndexState::Building, None),
            Some(percent) => (IndexState::Building, Some(percent)),
        };
        Self {
            root: root.trim_end_matches(['\\', '/']).to_owned().into(),
            state,
            entries,
            percent,
            total_files: None,
            lag_bytes: 0,
            rebuild_in_s: None,
            full_builds: 0,
            last_full_build_age_s: None,
            error: None,
            split: None,
        }
    }

    /// Builds a volume row from wire status and optional `StatusV2` detail.
    #[must_use]
    pub fn from_status(volume: &VolumeStatus, detail: Option<&VolumeDetail>) -> Self {
        let resolved = detail
            .cloned()
            .unwrap_or_else(|| VolumeDetail::from_status(volume));
        let state = IndexState::from_volume(resolved.state);
        let percent = match state {
            IndexState::Ready => Some(100),
            IndexState::Building => match volume.progress {
                Some(percent @ 1..UPDATING) => Some(percent),
                _ => None,
            },
            IndexState::NotRunning
            | IndexState::Updating
            | IndexState::Behind
            | IndexState::RebuildWaiting
            | IndexState::Stale => None,
        };
        Self {
            root: volume.root.trim_end_matches(['\\', '/']).to_owned().into(),
            state,
            entries: volume.entries,
            percent,
            total_files: resolved.total_files.or(volume.total_files),
            lag_bytes: resolved.lag_bytes,
            rebuild_in_s: resolved.rebuild_in_s,
            full_builds: resolved.full_builds,
            last_full_build_age_s: resolved.last_full_build_age_s,
            error: blocking_error_kind(&volume.errors).map(Into::into),
            split: None,
        }
    }

    /// Formatted status text for this volume's chip and aria label.
    #[must_use]
    pub fn chip_text(&self) -> SharedString {
        match self.state {
            IndexState::NotRunning | IndexState::Updating | IndexState::Ready => self.state.text(),
            IndexState::Building => building_text(self.percent, self.total_files).into(),
            IndexState::Behind => {
                if self.lag_bytes > 0 {
                    navo_l10n::t!(
                        "settings-index-state-behind-lag",
                        lag = crate::format::size(self.lag_bytes)
                    )
                    .into()
                } else {
                    self.state.text()
                }
            }
            IndexState::RebuildWaiting => {
                let minutes = self.rebuild_in_s.unwrap_or(0).div_ceil(60).max(1);
                navo_l10n::t!("settings-index-state-rebuild-waiting", minutes = minutes).into()
            }
            IndexState::Stale => {
                let error = self
                    .error
                    .as_deref()
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| navo_l10n::tr("settings-index-state-stale-unknown"));
                navo_l10n::t!("settings-index-state-stale", error = error).into()
            }
        }
    }

    /// Muted line summarizing last full build age and count since service start, if any.
    #[must_use]
    pub fn build_summary_text(&self) -> Option<SharedString> {
        build_summary(self.full_builds, self.last_full_build_age_s)
    }
}

/// What Settings shows about the index service: one row per volume plus the service memory.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct IndexProgress {
    pub volumes: Vec<VolumeProgress>,
    pub memory: Option<u64>,
    pub is_reachable: bool,
}

impl IndexProgress {
    /// Builds the view from the service replies; `None` status means the service did not answer.
    #[must_use]
    pub fn of(status: Option<&Status>, memory: Option<&MemoryReport>) -> Self {
        Self::of_detail(status, None, memory)
    }

    /// Builds the view from wire status, optional `StatusV2` per-volume detail, and memory report.
    #[must_use]
    pub fn of_detail(
        status: Option<&Status>,
        detail: Option<&[VolumeDetail]>,
        memory: Option<&MemoryReport>,
    ) -> Self {
        let Some(status) = status else {
            return Self::default();
        };
        let volumes = status
            .volumes
            .iter()
            .enumerate()
            .map(|(index, volume)| {
                let item = detail.and_then(|list| list.get(index));
                VolumeProgress::from_status(volume, item)
            })
            .collect();
        Self {
            volumes,
            memory: memory.and_then(service_bytes),
            is_reachable: true,
        }
    }

    #[must_use]
    pub fn state(&self) -> IndexState {
        if !self.is_reachable {
            return IndexState::NotRunning;
        }
        [
            IndexState::Stale,
            IndexState::Building,
            IndexState::RebuildWaiting,
            IndexState::Behind,
            IndexState::Updating,
        ]
        .into_iter()
        .find(|wanted| self.volumes.iter().any(|volume| volume.state == *wanted))
        .unwrap_or(IndexState::Ready)
    }

    /// Status text for the top-level index state chip and its aria label.
    #[must_use]
    pub fn chip_text(&self) -> SharedString {
        self.current()
            .map_or_else(|| self.state().text(), VolumeProgress::chip_text)
    }

    /// Aggregate last-full-build muted line shown beneath the top-level state chip.
    #[must_use]
    pub fn build_summary_text(&self) -> Option<SharedString> {
        let total_builds = self
            .volumes
            .iter()
            .fold(0u64, |sum, volume| sum.saturating_add(volume.full_builds));
        let latest_age = self
            .volumes
            .iter()
            .filter_map(|volume| volume.last_full_build_age_s)
            .min();
        build_summary(total_builds, latest_age)
    }

    /// Whether the user can request a manual rebuild right now.
    #[must_use]
    pub fn can_rebuild(&self) -> bool {
        self.is_reachable && !self.volumes.is_empty() && self.state() != IndexState::Building
    }

    /// The first volume that is not ready, the one the service works on now.
    #[must_use]
    pub fn current(&self) -> Option<&VolumeProgress> {
        let state = self.state();
        self.volumes
            .iter()
            .find(|volume| volume.state == state && state != IndexState::Ready)
    }

    /// Every name in the index, files, folders and roots together.
    #[must_use]
    pub fn entries(&self) -> u64 {
        self.volumes
            .iter()
            .fold(0, |total, volume| total.saturating_add(volume.entries))
    }

    /// The indexed volume roots, in service order, as the totals query paths.
    #[must_use]
    pub fn roots(&self) -> Vec<String> {
        self.volumes
            .iter()
            .map(|volume| format!("{}\\", volume.root))
            .collect()
    }

    /// Takes the root totals, one per volume in order. Only complete totals give a split; busy,
    /// missing or still-building (incomplete) answers leave the volume on its item count.
    #[must_use]
    pub fn with_totals(mut self, totals: &[TotalsState]) -> Self {
        if totals.len() != self.volumes.len() {
            return self;
        }
        for (volume, total) in self.volumes.iter_mut().zip(totals) {
            volume.split = match total {
                TotalsState::Ready(found) if found.complete => Some(Split {
                    files: u64::from(found.files),
                    folders: u64::from(found.folders),
                }),
                TotalsState::Ready(_) | TotalsState::Busy | TotalsState::Unavailable => None,
            };
        }
        self
    }

    /// The file/folder split over all volumes, known only when every volume has one.
    #[must_use]
    pub fn split(&self) -> Option<Split> {
        self.volumes
            .iter()
            .try_fold(Split::default(), |sum, volume| {
                Some(sum.plus(volume.split?))
            })
    }
}

fn service_bytes(report: &MemoryReport) -> Option<u64> {
    report
        .parts
        .iter()
        .find(|part| part.part == Part::Process.code())
        .map(|part| part.bytes)
}

fn building_text(percent: Option<u8>, total_files: Option<u64>) -> String {
    let total = total_files.filter(|&count| count > 0).map(approx_files);
    match (percent, total) {
        (Some(percent), Some(total)) => {
            navo_l10n::t!(
                "settings-index-building-estimate",
                percent = percent,
                total = total
            )
        }
        (Some(percent), None) => {
            navo_l10n::t!("settings-index-building-percent", percent = percent)
        }
        (None, Some(total)) => navo_l10n::t!("settings-index-building-files", total = total),
        (None, None) => navo_l10n::tr("settings-index-state-building"),
    }
}

/// Formats a large approximate file count as `2.6 M`, `12.4 K`, or grouped digits.
fn approx_files(count: u64) -> String {
    if count >= 1_000_000_000 {
        format!("{:.1} B", count as f64 / 1_000_000_000.)
    } else if count >= 1_000_000 {
        format!("{:.1} M", count as f64 / 1_000_000.)
    } else if count >= 10_000 {
        format!("{:.1} K", count as f64 / 1_000.)
    } else {
        crate::format::bytes(count)
    }
}

fn blocking_error_kind(errors: &[String]) -> Option<String> {
    let raw = errors
        .iter()
        .find(|error| !error.starts_with(SIZES_UNKNOWN_PREFIX))?;
    let trimmed = raw
        .strip_prefix("updating volume index: ")
        .or_else(|| raw.strip_prefix("saving volume index: "))
        .unwrap_or(raw)
        .trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn format_age(seconds: u64) -> String {
    if seconds == 0 {
        navo_l10n::tr("settings-index-age-just-now")
    } else if seconds < 60 {
        navo_l10n::t!("settings-index-age-seconds", count = seconds)
    } else if seconds < 3600 {
        navo_l10n::t!("settings-index-age-minutes", count = seconds / 60)
    } else if seconds < 86_400 {
        navo_l10n::t!("settings-index-age-hours", count = seconds / 3600)
    } else {
        navo_l10n::t!("settings-index-age-days", count = seconds / 86_400)
    }
}

fn build_summary(full_builds: u64, last_full_build_age_s: Option<u64>) -> Option<SharedString> {
    match last_full_build_age_s {
        Some(age_s) => Some(
            navo_l10n::t!(
                "settings-index-last-build",
                age = format_age(age_s),
                builds = full_builds
            )
            .into(),
        ),
        None if full_builds > 0 => {
            Some(navo_l10n::t!("settings-index-builds-since-start", builds = full_builds).into())
        }
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use navo_index::pipe::{MemoryPart, VolumeStatus};

    use super::*;

    fn status(volumes: &[(&str, u64, Option<u8>)]) -> Status {
        Status {
            volumes: volumes
                .iter()
                .map(|(root, entries, progress)| VolumeStatus {
                    root: (*root).to_owned(),
                    entries: *entries,
                    progress: *progress,
                    errors: Vec::new(),
                    total_files: None,
                })
                .collect(),
        }
    }

    fn memory(bytes: u64) -> MemoryReport {
        MemoryReport {
            parts: vec![
                MemoryPart {
                    part: Part::Names.code(),
                    bytes: 1,
                    items: 0,
                },
                MemoryPart {
                    part: Part::Process.code(),
                    bytes,
                    items: 0,
                },
            ],
            busy: false,
            process_id: None,
            volumes: None,
            builds: None,
        }
    }

    #[test]
    fn a_silent_service_is_not_running_with_no_rows() {
        let view = IndexProgress::of(None, None);
        assert_eq!(view.state(), IndexState::NotRunning);
        assert!(view.volumes.is_empty() && view.current().is_none());
        assert_eq!(view.entries(), 0);
    }

    #[test]
    fn progress_values_map_to_states_and_percent() {
        let view = IndexProgress::of(
            Some(&status(&[
                ("C:", 10, Some(0)),
                ("D:\\", 20, Some(100)),
                ("E:", 30, None),
                ("F:", 40, Some(42)),
            ])),
            None,
        );
        let found: Vec<_> = view
            .volumes
            .iter()
            .map(|volume| (volume.state, volume.percent))
            .collect();
        assert_eq!(
            found,
            [
                (IndexState::Building, None),
                (IndexState::Updating, None),
                (IndexState::Ready, Some(100)),
                (IndexState::Building, Some(42)),
            ]
        );
        assert_eq!(view.volumes[1].root.as_ref(), "D:");
    }

    #[test]
    fn a_building_volume_carries_its_percent() {
        assert_eq!(VolumeProgress::new("C:", 0, Some(34)).percent, Some(34));
        assert_eq!(VolumeProgress::new("C:", 0, Some(0)).percent, None);
    }

    #[test]
    fn building_wins_over_updating_and_names_the_current_volume() {
        let view = IndexProgress::of(
            Some(&status(&[
                ("C:", 5, Some(100)),
                ("D:", 6, None),
                ("E:", 7, Some(0)),
            ])),
            None,
        );
        assert_eq!(view.state(), IndexState::Building);
        assert_eq!(view.current().map(|v| v.root.as_ref()), Some("E:"));
        assert_eq!(view.entries(), 18);
    }

    #[test]
    fn all_volumes_ready_is_ready_with_no_current_volume() {
        let view = IndexProgress::of(Some(&status(&[("C:", 1, None), ("D:", 2, None)])), None);
        assert_eq!(view.state(), IndexState::Ready);
        assert!(view.current().is_none());
    }

    #[test]
    fn an_answer_with_no_volumes_is_ready_and_zero_files_are_fine() {
        let view = IndexProgress::of(Some(&status(&[])), None);
        assert_eq!(view.state(), IndexState::Ready);
        let empty = IndexProgress::of(Some(&status(&[("C:", 0, Some(0))])), None);
        assert_eq!(empty.volumes[0].entries, 0);
        assert_eq!(empty.volumes[0].percent, None);
    }

    #[test]
    fn file_totals_saturate() {
        let view = IndexProgress::of(
            Some(&status(&[("C:", u64::MAX, None), ("D:", 5, None)])),
            None,
        );
        assert_eq!(view.entries(), u64::MAX);
    }

    fn root(files: u32, folders: u32) -> TotalsState {
        TotalsState::Ready(navo_index::pipe::FolderTotals {
            files,
            folders,
            complete: true,
            ..Default::default()
        })
    }

    #[test]
    fn incomplete_root_totals_of_a_building_drive_leave_no_split() {
        let status = status(&[("C:", 1234, Some(0)), ("D:", 9, None)]);
        let building = TotalsState::Ready(navo_index::pipe::FolderTotals::default());
        let view = IndexProgress::of(Some(&status), None).with_totals(&[building, root(5, 3)]);
        assert_eq!(view.volumes[0].split, None);
        assert_eq!(
            view.volumes[1].split,
            Some(Split {
                files: 5,
                folders: 3
            })
        );
        assert_eq!(view.split(), None);
    }

    #[test]
    fn root_totals_split_files_from_folders_per_volume_and_in_sum() {
        let view = IndexProgress::of(Some(&status(&[("C:", 31, None), ("D:\\", 9, None)])), None)
            .with_totals(&[root(20, 10), root(5, 3)]);
        assert_eq!(view.roots(), ["C:\\", "D:\\"]);
        let split = |files, folders| Some(Split { files, folders });
        assert_eq!(view.volumes[0].split, split(20, 10));
        assert_eq!(view.volumes[1].split, split(5, 3));
        assert_eq!(view.split(), split(25, 13));
    }

    #[test]
    fn a_busy_or_missing_root_total_leaves_no_split() {
        let status = status(&[("C:", 31, Some(0)), ("D:", 9, None)]);
        let view =
            IndexProgress::of(Some(&status), None).with_totals(&[TotalsState::Busy, root(5, 3)]);
        assert_eq!(view.volumes[0].split, None);
        assert!(view.volumes[1].split.is_some());
        assert_eq!(view.split(), None);
        let short = IndexProgress::of(Some(&status), None).with_totals(&[root(1, 1)]);
        assert_eq!(short.split(), None);
        assert_eq!(short.volumes[0].split, None);
    }

    #[test]
    fn service_memory_is_the_process_part_and_missing_for_an_old_service() {
        let status = status(&[("C:", 1, None)]);
        let view = IndexProgress::of(Some(&status), Some(&memory(4096)));
        assert_eq!(view.memory, Some(4096));
        let without = MemoryReport::default();
        assert_eq!(
            IndexProgress::of(Some(&status), Some(&without)).memory,
            None
        );
        assert_eq!(IndexProgress::of(Some(&status), None).memory, None);
    }

    #[test]
    fn status_v2_detail_formats_ready_building_and_updating() {
        let ready = VolumeProgress::from_status(
            &VolumeStatus {
                root: "C:".into(),
                entries: 500,
                ..VolumeStatus::default()
            },
            Some(&VolumeDetail {
                state: VolumeState::Ready,
                full_builds: 1,
                last_full_build_age_s: Some(3 * 3600),
                ..VolumeDetail::default()
            }),
        );
        assert_eq!(ready.state, IndexState::Ready);
        assert_eq!(ready.chip_text().as_ref(), "Ready");
        assert_eq!(
            ready.build_summary_text().as_deref(),
            Some("Last full build 3 h ago · 1 build since start")
        );

        let building = VolumeProgress::from_status(
            &VolumeStatus {
                root: "C:".into(),
                progress: Some(34),
                total_files: Some(2_600_000),
                ..VolumeStatus::default()
            },
            Some(&VolumeDetail {
                state: VolumeState::Building,
                total_files: Some(2_600_000),
                ..VolumeDetail::default()
            }),
        );
        assert_eq!(building.state, IndexState::Building);
        assert_eq!(building.percent, Some(34));
        assert_eq!(building.chip_text().as_ref(), "34 % · about 2.6 M files");

        let updating = VolumeProgress::from_status(
            &VolumeStatus {
                root: "C:".into(),
                progress: Some(100),
                ..VolumeStatus::default()
            },
            Some(&VolumeDetail {
                state: VolumeState::Updating,
                ..VolumeDetail::default()
            }),
        );
        assert_eq!(updating.state, IndexState::Updating);
        assert_eq!(updating.chip_text().as_ref(), "Updating");
    }

    #[test]
    fn status_v2_detail_formats_behind_waiting_and_stale() {
        let behind = VolumeProgress::from_status(
            &VolumeStatus {
                root: "C:".into(),
                ..VolumeStatus::default()
            },
            Some(&VolumeDetail {
                state: VolumeState::Behind,
                lag_bytes: 2 * 1024 * 1024,
                ..VolumeDetail::default()
            }),
        );
        assert_eq!(behind.state, IndexState::Behind);
        assert_eq!(behind.chip_text().as_ref(), "Catching up · 2.0 MB behind");

        let waiting = VolumeProgress::from_status(
            &VolumeStatus {
                root: "C:".into(),
                ..VolumeStatus::default()
            },
            Some(&VolumeDetail {
                state: VolumeState::RebuildWaiting,
                rebuild_in_s: Some(360),
                ..VolumeDetail::default()
            }),
        );
        assert_eq!(waiting.state, IndexState::RebuildWaiting);
        assert_eq!(
            waiting.chip_text().as_ref(),
            "Rebuild in 6 min. The drive changed in a way the index cannot follow."
        );

        let stale = VolumeProgress::from_status(
            &VolumeStatus {
                root: "C:".into(),
                errors: vec!["updating volume index: access denied".into()],
                ..VolumeStatus::default()
            },
            Some(&VolumeDetail {
                state: VolumeState::Stale,
                ..VolumeDetail::default()
            }),
        );
        assert_eq!(stale.state, IndexState::Stale);
        assert_eq!(
            stale.chip_text().as_ref(),
            "Not updating: access denied. Search still works on the last index."
        );
    }

    #[test]
    fn state_priority_prefers_stale_then_building_then_waiting_then_behind_then_updating() {
        let make = |state| VolumeDetail {
            state,
            ..VolumeDetail::default()
        };
        let status = status(&[("C:", 1, None), ("D:", 2, None)]);
        let view = IndexProgress::of_detail(
            Some(&status),
            Some(&[make(VolumeState::Behind), make(VolumeState::RebuildWaiting)]),
            None,
        );
        assert_eq!(view.state(), IndexState::RebuildWaiting);
        assert_eq!(view.current().map(|v| v.root.as_ref()), Some("D:"));

        let stale = IndexProgress::of_detail(
            Some(&status),
            Some(&[make(VolumeState::Building), make(VolumeState::Stale)]),
            None,
        );
        assert_eq!(stale.state(), IndexState::Stale);
        assert_eq!(stale.current().map(|v| v.root.as_ref()), Some("D:"));
    }
}
