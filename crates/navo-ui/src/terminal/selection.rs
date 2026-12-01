//! Pointer-to-cell mapping, terminal interaction preferences, and non-flashing bell sound hook.

use gpui_kit::{Pixels, Point};
use navo_store::TerminalBell;
use navo_term::grid::{SelectionMode, Side};

/// Measured pixel geometry of the painted terminal grid for hit-testing pointer events.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GridLayout {
    pub origin: Point<Pixels>,
    pub cell_width: Pixels,
    pub cell_height: Pixels,
    pub cols: u16,
    pub rows: u16,
}

/// Interactive behaviour preferences for the built-in terminal drawer (NV13g, NV13h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalPrefs {
    /// Whether releasing a non-empty drag selection automatically copies to the clipboard.
    pub copy_on_select: bool,
    /// Whether `Ctrl+C` copies an active selection instead of sending `0x03` to the shell.
    pub ctrl_c_copies: bool,
    /// Bell notification mode (`Off`, `Tab`, or `Sound`; never flashes).
    pub bell: TerminalBell,
    /// Whether OSC 133 gutter marks, block overlays, and command ticks are shown.
    pub prompt_marks: bool,
}

impl Default for TerminalPrefs {
    fn default() -> Self {
        Self {
            copy_on_select: false,
            ctrl_c_copies: true,
            bell: TerminalBell::Tab,
            prompt_marks: true,
        }
    }
}

/// Maps a window-relative pointer `position` onto a visible `(row, col, side)` cell anchor.
#[must_use]
pub(crate) fn pixel_to_cell(position: Point<Pixels>, layout: GridLayout) -> (usize, usize, Side) {
    let cw = f32::from(layout.cell_width);
    let ch = f32::from(layout.cell_height);
    if cw <= 0.0 || ch <= 0.0 || layout.cols == 0 || layout.rows == 0 {
        return (0, 0, Side::Left);
    }
    let max_row = usize::from(layout.rows.saturating_sub(1));
    let max_col = usize::from(layout.cols.saturating_sub(1));
    let dx = f32::from(position.x - layout.origin.x);
    let dy = f32::from(position.y - layout.origin.y);

    let row = if dy <= 0.0 {
        0
    } else {
        ((dy / ch).floor() as usize).min(max_row)
    };
    let (col, side) = if dx <= 0.0 {
        (0, Side::Left)
    } else {
        let raw_col = (dx / cw).floor() as usize;
        if raw_col > max_col {
            (max_col, Side::Right)
        } else {
            let frac = (dx / cw) - (raw_col as f32);
            let side = if frac < 0.5 { Side::Left } else { Side::Right };
            (raw_col, side)
        }
    };
    (row, col, side)
}

/// Maps pointer click count (`1`, `2`, `3+`) to [`SelectionMode`].
#[must_use]
pub(crate) fn click_selection_mode(click_count: usize) -> SelectionMode {
    match click_count {
        2 => SelectionMode::Word,
        n if n >= 3 => SelectionMode::Line,
        _ => SelectionMode::Simple,
    }
}

/// Triggers a quiet non-blocking system bell sound (no-op in tests; never flashes the screen).
///
/// On Windows, checks `SystemParametersInfoW(SPI_GETSOUNDSENTRY)` first and fails closed
/// (returns `false` without calling `MessageBeep`) whenever SoundSentry is enabled or the query
/// fails, guaranteeing zero chance of a SoundSentry visual screen flash.
pub fn play_bell_sound() -> bool {
    #[cfg(all(windows, not(test)))]
    {
        const SPI_GETSOUNDSENTRY: u32 = 0x0040;
        const SSF_SOUNDSENTRYON: u32 = 0x0000_0001;

        #[repr(C)]
        struct SoundSentryW {
            cb_size: u32,
            dw_flags: u32,
            i_fs_text_effect: u32,
            i_fs_text_effect_msec: u32,
            i_fs_text_effect_color_bits: u32,
            i_fs_graf_effect: u32,
            i_fs_graf_effect_msec: u32,
            i_fs_graf_effect_color: u32,
            i_windows_effect: u32,
            i_windows_effect_msec: u32,
            lpsz_windows_effect_dll: *mut u16,
            i_windows_effect_ordinal: u32,
        }

        #[link(name = "user32")]
        unsafe extern "system" {
            fn SystemParametersInfoW(
                ui_action: u32,
                ui_param: u32,
                pv_param: *mut core::ffi::c_void,
                f_win_ini: u32,
            ) -> i32;
            fn MessageBeep(u_type: u32) -> i32;
        }

        let mut sentry = SoundSentryW {
            cb_size: std::mem::size_of::<SoundSentryW>() as u32,
            dw_flags: 0,
            i_fs_text_effect: 0,
            i_fs_text_effect_msec: 0,
            i_fs_text_effect_color_bits: 0,
            i_fs_graf_effect: 0,
            i_fs_graf_effect_msec: 0,
            i_fs_graf_effect_color: 0,
            i_windows_effect: 0,
            i_windows_effect_msec: 0,
            lpsz_windows_effect_dll: std::ptr::null_mut(),
            i_windows_effect_ordinal: 0,
        };
        // SAFETY: `sentry` is initialized with `cb_size = size_of::<SoundSentryW>()` and lives for
        // the duration of the synchronous `SystemParametersInfoW` query.
        let queried = unsafe {
            SystemParametersInfoW(
                SPI_GETSOUNDSENTRY,
                sentry.cb_size,
                (&raw mut sentry).cast(),
                0,
            )
        };
        if queried == 0 || (sentry.dw_flags & SSF_SOUNDSENTRYON) != 0 {
            return false;
        }
        // SAFETY: SoundSentry is confirmed off; `MessageBeep(0)` plays the default system sound
        // asynchronously without taking pointers or flashing the screen.
        unsafe {
            let _ = MessageBeep(0);
        }
        true
    }
    #[cfg(any(not(windows), test))]
    {
        tracing::debug!("terminal bell sound triggered");
        true
    }
}
