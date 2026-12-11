//! OS accessibility readers: Windows High Contrast palette, animations, and transparency policy.

#[cfg(windows)]
use navo_ui::tokens::SystemPalette;
use navo_ui::tokens::SystemPaletteRead;

#[cfg(any(windows, test))]
const REGISTRY_ERROR_SUCCESS: u32 = 0;

#[cfg(any(windows, test))]
const HIGH_CONTRAST_ON_FLAG: u32 = 0x0000_0001;

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HighContrastQuery {
    Active,
    Inactive,
    QueryFailed,
}

/// Interprets a `SystemParametersInfoW(SPI_GETHIGHCONTRAST, ...)` return value and flag word
/// fail-closed: API failure (`read == 0`) stays distinct from High Contrast being off.
#[cfg(any(windows, test))]
fn parse_high_contrast_query(read: i32, flags: u32) -> HighContrastQuery {
    if read == 0 {
        HighContrastQuery::QueryFailed
    } else if flags & HIGH_CONTRAST_ON_FLAG == 0 {
        HighContrastQuery::Inactive
    } else {
        HighContrastQuery::Active
    }
}

/// Interprets a `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, ...)` result fail-closed:
/// API failure (`read == 0`) yields `None`; `enabled == 0` yields `Some(false)`.
#[cfg(any(windows, test))]
fn parse_animations_query(read: i32, enabled: i32) -> Option<bool> {
    (read != 0).then_some(enabled != 0)
}

/// Interprets a `RegGetValueW` DWORD query result fail-closed: only `ERROR_SUCCESS` yields
/// `Some(value != 0)`; any registry error yields `None` so chrome stays flat.
#[cfg(any(windows, test))]
fn parse_transparency_dword(status: u32, value: u32) -> Option<bool> {
    (status == REGISTRY_ERROR_SUCCESS).then_some(value != 0)
}

#[cfg(windows)]
pub fn system_palette() -> SystemPaletteRead {
    use windows_sys::Win32::Graphics::Gdi::{
        COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
        COLOR_HOTLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor, SYS_COLOR_INDEX,
    };
    use windows_sys::Win32::UI::Accessibility::HIGHCONTRASTW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW};

    let Ok(cb_size) = u32::try_from(std::mem::size_of::<HIGHCONTRASTW>()) else {
        return SystemPaletteRead::QueryFailed;
    };
    let mut contrast = HIGHCONTRASTW {
        cbSize: cb_size,
        ..Default::default()
    };
    // SAFETY: `contrast` is a writable HIGHCONTRASTW whose cbSize matches its size.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            std::ptr::from_mut(&mut contrast).cast(),
            0,
        )
    };
    match parse_high_contrast_query(read, contrast.dwFlags) {
        HighContrastQuery::QueryFailed => return SystemPaletteRead::QueryFailed,
        HighContrastQuery::Inactive => return SystemPaletteRead::Inactive,
        HighContrastQuery::Active => {}
    }
    let color = |index: SYS_COLOR_INDEX| {
        // SAFETY: GetSysColor only reads a predefined system colour index.
        navo_ui::tokens::from_colorref(unsafe { GetSysColor(index) })
    };
    SystemPaletteRead::Active(SystemPalette {
        window: color(COLOR_WINDOW),
        window_text: color(COLOR_WINDOWTEXT),
        highlight: color(COLOR_HIGHLIGHT),
        highlight_text: color(COLOR_HIGHLIGHTTEXT),
        button_face: color(COLOR_BTNFACE),
        button_text: color(COLOR_BTNTEXT),
        gray_text: color(COLOR_GRAYTEXT),
        hot_light: color(COLOR_HOTLIGHT),
    })
}

/// Reads Windows "Animation effects" (`SPI_GETCLIENTAREAANIMATION`).
/// Returns `Some(true)` when enabled, `Some(false)` when disabled, and `None` on query failure
/// so callers fail closed to flat chrome.
#[cfg(windows)]
pub fn animations_enabled() -> Option<bool> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };

    let mut enabled: i32 = 0;
    // SAFETY: `enabled` is a writable Win32 BOOL (`i32`) for `SPI_GETCLIENTAREAANIMATION`.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            std::ptr::from_mut(&mut enabled).cast(),
            0,
        )
    };
    parse_animations_query(read, enabled)
}

/// Reads Windows "Transparency effects" (`HKCU\...\Themes\Personalize\EnableTransparency`).
/// Returns `Some(true)` when enabled, `Some(false)` when disabled, and `None` on query failure
/// so callers fail closed to flat chrome.
#[cfg(windows)]
pub fn transparency_effects_enabled() -> Option<bool> {
    use std::ptr::null_mut;

    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};

    let key: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let name: Vec<u16> = "EnableTransparency"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut value = 0_u32;
    let mut size = u32::try_from(std::mem::size_of::<u32>()).ok()?;
    // SAFETY: `key` and `name` are NUL-terminated UTF-16 strings and `value` holds one DWORD.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            std::ptr::from_mut(&mut value).cast(),
            std::ptr::from_mut(&mut size),
        )
    };
    parse_transparency_dword(status, value)
}

#[cfg(not(windows))]
pub fn system_palette() -> SystemPaletteRead {
    SystemPaletteRead::Inactive
}

/// Non-Windows platforms do not have the Windows `SPI_GETCLIENTAREAANIMATION` query.
#[cfg(not(windows))]
pub fn animations_enabled() -> Option<bool> {
    Some(true)
}

/// Non-Windows platforms do not have the Windows transparency-effects registry policy.
#[cfg(not(windows))]
pub fn transparency_effects_enabled() -> Option<bool> {
    Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_contrast_query_distinguishes_active_inactive_and_api_failure() {
        assert_eq!(
            parse_high_contrast_query(0, 0),
            HighContrastQuery::QueryFailed
        );
        assert_eq!(
            parse_high_contrast_query(0, HIGH_CONTRAST_ON_FLAG),
            HighContrastQuery::QueryFailed
        );
        assert_eq!(parse_high_contrast_query(1, 0), HighContrastQuery::Inactive);
        assert_eq!(
            parse_high_contrast_query(1, HIGH_CONTRAST_ON_FLAG),
            HighContrastQuery::Active
        );
    }

    #[test]
    fn animations_query_maps_success_and_fails_closed_on_error() {
        assert_eq!(parse_animations_query(1, 1), Some(true));
        assert_eq!(parse_animations_query(1, 0), Some(false));
        assert_eq!(parse_animations_query(0, 1), None);
        assert_eq!(parse_animations_query(0, 0), None);
    }

    #[test]
    fn transparency_dword_maps_success_and_fails_closed_on_error() {
        assert_eq!(parse_transparency_dword(0, 1), Some(true));
        assert_eq!(parse_transparency_dword(0, 0), Some(false));
        assert_eq!(parse_transparency_dword(2, 1), None);
        assert_eq!(parse_transparency_dword(5, 1), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn non_windows_policies_default_to_allowed() {
        assert_eq!(system_palette(), SystemPaletteRead::Inactive);
        assert_eq!(animations_enabled(), Some(true));
        assert_eq!(transparency_effects_enabled(), Some(true));
    }
}
