use std::{
    cell::Cell,
    ffi::{c_int, c_uint, c_void},
    ptr::null_mut,
};

use gpui_util::ResultExt;
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SPI_GETWHEELSCROLLCHARS,
    SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SystemParametersInfoW,
};

const HCF_HIGHCONTRASTON: u32 = 0x0000_0001;

#[allow(dead_code, reason = "FFI layout matches Win32 HIGHCONTRASTW")]
#[repr(C)]
struct HighContrastW {
    cb_size: u32,
    dw_flags: u32,
    lpsz_default_scheme: *mut u16,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VisualPolicySnapshot {
    pub(crate) high_contrast: Option<bool>,
    pub(crate) client_area_animation: Option<bool>,
    pub(crate) transparency_effects: Option<bool>,
}

/// Windows settings pulled from SystemParametersInfo
/// https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-systemparametersinfow
#[derive(Default, Debug, Clone)]
pub(crate) struct WindowsSystemSettings {
    pub(crate) mouse_wheel_settings: MouseWheelSettings,
    pub(crate) visual_policy: Cell<VisualPolicySnapshot>,
}

#[derive(Default, Debug, Clone)]
pub(crate) struct MouseWheelSettings {
    /// SEE: SPI_GETWHEELSCROLLCHARS
    pub(crate) wheel_scroll_chars: Cell<u32>,
    /// SEE: SPI_GETWHEELSCROLLLINES
    pub(crate) wheel_scroll_lines: Cell<u32>,
}

impl WindowsSystemSettings {
    pub(crate) fn new() -> Self {
        let mut settings = Self::default();
        settings.init();
        settings
    }

    fn init(&mut self) {
        self.mouse_wheel_settings.update();
        let _ = self.refresh_visual_policy();
    }

    pub(crate) fn update(&self, wparam: usize) {
        match SYSTEM_PARAMETERS_INFO_ACTION(wparam as u32) {
            SPI_GETWHEELSCROLLLINES | SPI_GETWHEELSCROLLCHARS => self.update_mouse_wheel_settings(),
            _ => {}
        }
    }

    pub(crate) fn refresh_visual_policy(&self) -> bool {
        let next = VisualPolicySnapshot {
            high_contrast: read_high_contrast(),
            client_area_animation: read_client_area_animation(),
            transparency_effects: read_transparency_effects(),
        };
        if self.visual_policy.get() != next {
            self.visual_policy.set(next);
            true
        } else {
            false
        }
    }

    fn update_mouse_wheel_settings(&self) {
        self.mouse_wheel_settings.update();
    }
}

fn read_high_contrast() -> Option<bool> {
    let cb_size = u32::try_from(std::mem::size_of::<HighContrastW>()).ok()?;
    let mut contrast = HighContrastW {
        cb_size,
        dw_flags: 0,
        lpsz_default_scheme: null_mut(),
    };
    // SAFETY: `contrast` is a writable `HighContrastW` whose `cb_size` matches its byte size.
    let result = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            cb_size,
            Some((&mut contrast) as *mut HighContrastW as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS::default(),
        )
    };
    result.log_err()?;
    Some((contrast.dw_flags & HCF_HIGHCONTRASTON) != 0)
}

fn read_client_area_animation() -> Option<bool> {
    let mut enabled: c_int = 0;
    // SAFETY: `enabled` is a writable Win32 BOOL (`c_int`) for `SPI_GETCLIENTAREAANIMATION`.
    let result = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled) as *mut c_int as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS::default(),
        )
    };
    result.log_err()?;
    Some(enabled != 0)
}

fn read_transparency_effects() -> Option<bool> {
    windows_registry::CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|key| key.get_u32("EnableTransparency"))
        .ok()
        .map(|value| value != 0)
}

impl MouseWheelSettings {
    fn update(&self) {
        self.update_wheel_scroll_chars();
        self.update_wheel_scroll_lines();
    }

    fn update_wheel_scroll_chars(&self) {
        let mut value = c_uint::default();
        let result = unsafe {
            SystemParametersInfoW(
                SPI_GETWHEELSCROLLCHARS,
                0,
                Some((&mut value) as *mut c_uint as *mut c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS::default(),
            )
        };

        if result.log_err() != None && self.wheel_scroll_chars.get() != value {
            self.wheel_scroll_chars.set(value);
        }
    }

    fn update_wheel_scroll_lines(&self) {
        let mut value = c_uint::default();
        let result = unsafe {
            SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                Some((&mut value) as *mut c_uint as *mut c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS::default(),
            )
        };

        if result.log_err() != None && self.wheel_scroll_lines.get() != value {
            self.wheel_scroll_lines.set(value);
        }
    }
}
