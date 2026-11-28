use tauri::WebviewWindow;

#[cfg(target_os = "windows")]
pub fn apply_dark_chrome(window: &WebviewWindow) {
    use std::ffi::c_void;
    use windows::Win32::Foundation::{BOOL, COLORREF, HWND};
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};

    if let Ok(raw_hwnd) = window.hwnd() {
        let hwnd = HWND(raw_hwnd.0 as *mut c_void);

        unsafe {
            // DWMWA_USE_IMMERSIVE_DARK_MODE = 20
            let dark_mode = BOOL(1);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(20),
                &dark_mode as *const BOOL as *const c_void,
                std::mem::size_of::<BOOL>() as u32,
            );

            // DWMWA_CAPTION_COLOR = 35 -> #000000 (COLORREF 0x00BBGGRR)
            let caption_color = COLORREF(0x00000000);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(35),
                &caption_color as *const COLORREF as *const c_void,
                std::mem::size_of::<COLORREF>() as u32,
            );

            // DWMWA_BORDER_COLOR = 34 -> #1a1a1a (COLORREF 0x001a1a1a)
            let border_color = COLORREF(0x001a1a1a);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(34),
                &border_color as *const COLORREF as *const c_void,
                std::mem::size_of::<COLORREF>() as u32,
            );
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn apply_dark_chrome(_window: &WebviewWindow) {}

pub fn reveal_window(window: &WebviewWindow) {
    let _ = window.show();
    let _ = window.set_focus();
}
