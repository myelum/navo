//! The Settings index block: service state, counts, indexed drives, memory and per-drive rows.

use gpui_kit::Role;
use gpui_kit::base::TestSupportExt;

use super::index_progress::{IndexProgress, IndexState, Split, VolumeProgress};
use super::search_page::{heading, row};
use super::{Handler, SheetEvent};
use crate::prelude::*;
use crate::primitives::Button;
use crate::tokens::Theme;

pub(super) const PROGRESS_WORDS: &str = "index progress building updating ready behind stale rebuild volume drives ntfs files folders percent memory service";

const DOT: f32 = 8.;
const BAR: f32 = 6.;

fn dot_color(t: &Theme, state: IndexState) -> Hsla {
    match state {
        IndexState::Ready => t.colors.ok,
        IndexState::Building | IndexState::Updating => t.colors.accent,
        IndexState::Behind | IndexState::RebuildWaiting => t.colors.warn,
        IndexState::Stale => t.colors.mark,
        IndexState::NotRunning => t.colors.muted,
    }
}

fn state_chip(t: &Theme, state: IndexState, text: SharedString) -> Div {
    div()
        .flex()
        .items_center()
        .gap(t.spacing.sm)
        .min_w_0()
        .text_size(t.typography.small)
        .child(
            div()
                .flex_none()
                .size(px(DOT))
                .rounded(t.radii.full)
                .bg(dot_color(t, state)),
        )
        .child(div().min_w_0().child(text))
}

fn muted(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .child(text.into())
}

/// "X files · Y folders" once the split is known, else the raw entry count as items.
fn count_text(entries: u64, split: Option<Split>) -> String {
    match split {
        Some(split) => navo_l10n::t!(
            "settings-index-files",
            files = split.files,
            files_shown = crate::format::bytes(split.files),
            folders = split.folders,
            folders_shown = crate::format::bytes(split.folders)
        ),
        None => navo_l10n::t!(
            "settings-index-entries",
            count = entries,
            shown = crate::format::bytes(entries)
        ),
    }
}

fn rebuild_button(progress: &IndexProgress, send: Option<&Handler>) -> Button {
    let send = send.cloned();
    Button::new(
        "settings-index-rebuild",
        navo_l10n::tr("settings-index-rebuild-now"),
    )
    .disabled(!progress.can_rebuild())
    .when_some(send, |button, send| {
        button.on_click(move |_, window, cx| send(&SheetEvent::RebuildIndex, window, cx))
    })
}

fn state_row(t: &Theme, progress: &IndexProgress, send: Option<&Handler>) -> AnyElement {
    let state = progress.state();
    let chip_text = progress.chip_text();
    let chip = state_chip(t, state, chip_text.clone())
        .id("settings-index-state")
        .role(Role::Status)
        .aria_label(chip_text)
        .test_support();
    let mut controls = vec![chip.into_any_element()];
    if let Some(current) = progress.current() {
        let text = navo_l10n::t!("settings-index-current", root = current.root.to_string());
        controls.push(muted(t, text).into_any_element());
    }
    if progress.is_reachable {
        let counts = count_text(progress.entries(), progress.split());
        controls.push(muted(t, counts).into_any_element());
        controls.push(rebuild_button(progress, send).into_any_element());
    }
    row(
        t,
        "settings-index-progress",
        ("settings-index-state", "settings-index-state-help"),
        controls,
    )
    .when_some(progress.build_summary_text(), |row, summary| {
        row.child(
            muted(t, summary.clone())
                .id("settings-index-last-build")
                .role(Role::Note)
                .aria_label(summary)
                .test_support(),
        )
    })
    .into_any_element()
}

/// The indexed drive roots as small labels, with the NTFS-only help line.
fn drives_row(t: &Theme, progress: &IndexProgress) -> AnyElement {
    let drive = |text: SharedString| {
        div()
            .flex_none()
            .px(t.spacing.sm)
            .rounded(t.radii.sm)
            .border_1()
            .border_color(t.surfaces.card_edge)
            .text_size(t.typography.small)
            .child(text)
            .into_any_element()
    };
    let mut controls: Vec<AnyElement> = progress
        .volumes
        .iter()
        .map(|volume| drive(volume.root.clone()))
        .collect();
    if controls.is_empty() {
        controls.push(muted(t, navo_l10n::tr("settings-index-drives-none")).into_any_element());
    }
    row(
        t,
        "settings-index-drives",
        ("settings-index-drives", "settings-index-drives-help"),
        controls,
    )
    .into_any_element()
}

fn memory_row(t: &Theme, progress: &IndexProgress) -> AnyElement {
    let text = match progress.memory {
        Some(bytes) => crate::format::size(bytes),
        None => navo_l10n::tr("settings-index-memory-unknown"),
    };
    let value = div()
        .id("settings-index-memory-value")
        .role(Role::Status)
        .aria_label(text.clone())
        .test_support()
        .text_size(t.typography.small)
        .child(text);
    row(
        t,
        "settings-index-memory",
        ("settings-index-memory", "settings-index-memory-help"),
        vec![value.into_any_element()],
    )
    .into_any_element()
}

fn bar(t: &Theme, index: usize, percent: u8) -> impl IntoElement + use<> {
    div()
        .id(("settings-index-bar", index))
        .role(Role::ProgressIndicator)
        .aria_label(format!("{percent} %"))
        .test_support()
        .flex_1()
        .min_w(px(48.))
        .h(px(BAR))
        .rounded(px(BAR / 2.))
        .overflow_hidden()
        .bg(t.surfaces.progress_track)
        .child(
            div()
                .h_full()
                .w(relative(f32::from(percent.min(100)) / 100.))
                .bg(t.surfaces.progress_fill),
        )
}

fn volume_row(t: &Theme, index: usize, volume: &VolumeProgress) -> AnyElement {
    let files = count_text(volume.entries, volume.split);
    let chip_text = volume.chip_text();
    let chip = state_chip(t, volume.state, chip_text.clone())
        .id(("settings-index-volume-state", index))
        .role(Role::Status)
        .aria_label(chip_text)
        .test_support();
    let title = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(t.spacing.lg)
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::MEDIUM)
                .child(volume.root.clone()),
        )
        .child(chip);
    let meter = div()
        .flex()
        .items_center()
        .gap(t.spacing.lg)
        .when_some(volume.percent, |line, percent| {
            line.child(bar(t, index, percent))
                .child(muted(t, format!("{percent} %")))
        })
        .child(muted(t, files));
    div()
        .id(("settings-index-volume", index))
        .role(Role::ListItem)
        .aria_label(volume.root.clone())
        .test_support()
        .flex()
        .flex_col()
        .flex_none()
        .gap(t.spacing.sm)
        .px(t.spacing.xl)
        .py(t.spacing.md)
        .child(title)
        .child(meter)
        .when_some(volume.build_summary_text(), |card, summary| {
            card.child(muted(t, summary))
        })
        .into_any_element()
}

pub(super) fn progress_block(
    t: &Theme,
    progress: &IndexProgress,
    send: Option<&Handler>,
) -> Vec<AnyElement> {
    let mut block = vec![
        heading(t, "settings-index-heading"),
        state_row(t, progress, send),
    ];
    if progress.is_reachable {
        block.push(drives_row(t, progress));
    }
    block.push(memory_row(t, progress));
    block.extend(
        progress
            .volumes
            .iter()
            .enumerate()
            .map(|(index, volume)| volume_row(t, index, volume)),
    );
    block
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{Context, Render, Role, TestAppContext, Window};
    use navo_index::pipe::{Status, VolumeDetail, VolumeState, VolumeStatus};

    use super::*;
    use crate::test_window::open;

    struct Host {
        progress: IndexProgress,
        send: Option<Handler>,
    }

    impl Render for Host {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let t = crate::tokens::current(cx);
            div()
                .flex()
                .flex_col()
                .children(progress_block(t, &self.progress, self.send.as_ref()))
        }
    }

    fn render_and_check(
        cx: &mut TestAppContext,
        progress: IndexProgress,
    ) -> (String, Option<String>) {
        let (window, _) = open(cx, |_, _| Host {
            progress,
            send: None,
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let chip = window
                .try_find("settings-index-state")
                .expect("state chip must be rendered");
            assert_eq!(chip.role(), Some(Role::Status));
            let label = chip
                .label()
                .expect("state chip must carry aria label")
                .to_owned();
            let vol_chip = window
                .try_find(("settings-index-volume-state", 0usize))
                .expect("volume chip must be rendered");
            assert_eq!(vol_chip.role(), Some(Role::Status));
            assert_eq!(vol_chip.label(), Some(label.as_str()));
            let last_build = window
                .try_find("settings-index-last-build")
                .and_then(|node| node.label().map(str::to_owned));
            (label, last_build)
        })
        .expect("render host")
    }

    #[gpui_kit::test]
    fn settings_index_page_renders_all_six_states_and_last_full_build(cx: &mut TestAppContext) {
        let cases = [
            (
                VolumeStatus {
                    root: "C:".into(),
                    entries: 100,
                    ..VolumeStatus::default()
                },
                VolumeDetail {
                    state: VolumeState::Ready,
                    full_builds: 1,
                    last_full_build_age_s: Some(3 * 3600),
                    ..VolumeDetail::default()
                },
                "Ready",
                Some("Last full build 3 h ago · 1 build since start"),
            ),
            (
                VolumeStatus {
                    root: "C:".into(),
                    progress: Some(34),
                    total_files: Some(2_600_000),
                    ..VolumeStatus::default()
                },
                VolumeDetail {
                    state: VolumeState::Building,
                    total_files: Some(2_600_000),
                    ..VolumeDetail::default()
                },
                "34 % · about 2.6 M files",
                None,
            ),
            (
                VolumeStatus {
                    root: "C:".into(),
                    progress: Some(100),
                    ..VolumeStatus::default()
                },
                VolumeDetail {
                    state: VolumeState::Updating,
                    ..VolumeDetail::default()
                },
                "Updating",
                None,
            ),
            (
                VolumeStatus {
                    root: "C:".into(),
                    ..VolumeStatus::default()
                },
                VolumeDetail {
                    state: VolumeState::Behind,
                    lag_bytes: 0,
                    ..VolumeDetail::default()
                },
                "Catching up",
                None,
            ),
            (
                VolumeStatus {
                    root: "C:".into(),
                    ..VolumeStatus::default()
                },
                VolumeDetail {
                    state: VolumeState::RebuildWaiting,
                    rebuild_in_s: Some(360),
                    ..VolumeDetail::default()
                },
                "Rebuild in 6 min. The drive changed in a way the index cannot follow.",
                None,
            ),
            (
                VolumeStatus {
                    root: "C:".into(),
                    errors: vec!["updating volume index: access denied".into()],
                    ..VolumeStatus::default()
                },
                VolumeDetail {
                    state: VolumeState::Stale,
                    ..VolumeDetail::default()
                },
                "Not updating: access denied. Search still works on the last index.",
                None,
            ),
        ];

        for (vol_status, detail, expected_chip, expected_last) in cases {
            let status = Status {
                volumes: vec![vol_status],
            };
            let progress = IndexProgress::of_detail(Some(&status), Some(&[detail]), None);
            let (label, last_build) = render_and_check(cx, progress);
            assert_eq!(label, expected_chip);
            assert_eq!(last_build.as_deref(), expected_last);
        }
    }

    #[gpui_kit::test]
    fn rebuild_now_button_renders_and_respects_building_state(cx: &mut TestAppContext) {
        let ready = IndexProgress::of(
            Some(&Status {
                volumes: vec![VolumeStatus {
                    root: "C:".into(),
                    entries: 10,
                    ..VolumeStatus::default()
                }],
            }),
            None,
        );
        let events: Rc<RefCell<Vec<SheetEvent>>> = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        let send: Handler = Rc::new(move |event, _, _| seen.borrow_mut().push(event.clone()));
        let (window, _) = open(cx, |_, _| Host {
            progress: ready,
            send: Some(send),
        });
        let button_center = cx
            .update_window(window, |_, window, cx| {
                window.render_frame(cx);
                let button = window
                    .try_find("settings-index-rebuild")
                    .expect("Rebuild now button must render when reachable");
                assert_eq!(button.role(), Some(Role::Button));
                assert_eq!(button.label(), Some("Rebuild now"));
                assert_ne!(button.disabled(), Some(true));
                button.bounds().center()
            })
            .expect("render ready host");
        crate::test_pointer::dispatch(
            cx,
            window,
            crate::test_pointer::down(
                gpui_kit::MouseButton::Left,
                button_center,
                gpui_kit::Modifiers::none(),
            ),
        );
        crate::test_pointer::dispatch(
            cx,
            window,
            crate::test_pointer::up(
                gpui_kit::MouseButton::Left,
                button_center,
                gpui_kit::Modifiers::none(),
            ),
        );
        assert_eq!(*events.borrow(), vec![SheetEvent::RebuildIndex]);

        let building = IndexProgress::of(
            Some(&Status {
                volumes: vec![VolumeStatus {
                    root: "C:".into(),
                    progress: Some(25),
                    ..VolumeStatus::default()
                }],
            }),
            None,
        );
        let (window, _) = open(cx, |_, _| Host {
            progress: building,
            send: None,
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let button = window
                .try_find("settings-index-rebuild")
                .expect("Rebuild now button must render while building");
            assert_eq!(button.disabled(), Some(true));
        })
        .expect("render building host");
    }
}
