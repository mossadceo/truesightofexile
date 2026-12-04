use std::ptr;
use windows_sys::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        GetSystemMetrics, HICON, IMAGE_ICON, LR_SHARED, LoadImageW, SM_CXICON, SM_CXSMICON,
        SM_CYICON, SM_CYSMICON,
    },
};

// Keep the window class compatible with older versions that share the single-instance mutex.
pub const RADAR_WINDOW_CLASS: &str = "Truuesight Radar";

pub static HEADER_LOGO: &[u8] = include_bytes!("../data/truesightofexile.png");

pub fn app_icon(small: bool) -> HICON {
    let (width, height) = if small {
        (SM_CXSMICON, SM_CYSMICON)
    } else {
        (SM_CXICON, SM_CYICON)
    };
    unsafe {
        LoadImageW(
            GetModuleHandleW(ptr::null()),
            101 as *const u16,
            IMAGE_ICON,
            GetSystemMetrics(width),
            GetSystemMetrics(height),
            LR_SHARED,
        )
    }
}
