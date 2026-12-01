//! Non-flashing terminal bell helper guarded against Windows SoundSentry visual flashes.

/// Triggers a quiet non-blocking system bell sound (no-op in tests and on non-Windows).
///
/// On Windows, queries `SystemParametersInfoW(SPI_GETSOUNDSENTRY)` first and fails closed
/// (returns `false` without calling `MessageBeep`) whenever SoundSentry is enabled or the query
/// fails, guaranteeing zero chance of a SoundSentry visual screen flash.
#[must_use]
pub fn play_safe_bell() -> bool {
    #[cfg(all(windows, not(test)))]
    {
        play_windows_safe_bell()
    }
    #[cfg(any(not(windows), test))]
    {
        tracing::debug!("terminal bell sound skipped on non-Windows/test target");
        false
    }
}

#[cfg(all(windows, not(test)))]
fn play_windows_safe_bell() -> bool {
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
