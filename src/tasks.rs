//! The windows that get a button on the bar.

use std::mem::size_of;

use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmGetWindowAttribute;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassLongPtrW, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowTextW,
    IsWindowVisible, LoadIconW, SendMessageTimeoutW, GWL_EXSTYLE, GW_OWNER, HICON,
    IDI_APPLICATION, SMTO_ABORTIFHUNG, WM_GETICON, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};

use crate::util::from_wide;

const DWMWA_CLOAKED: u32 = 14;
const GCLP_HICON: i32 = -14;
const GCLP_HICONSM: i32 = -34;
const ICON_SMALL: usize = 0;
const ICON_BIG: usize = 1;
const ICON_SMALL2: usize = 2;

/// Shell surfaces that look like application windows but are not.
const NOT_TASKS: [&str; 5] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
];

pub struct Task {
    pub hwnd: HWND,
    pub title: String,
    pub icon: HICON,
}

struct Scan {
    own: HWND,
    found: Vec<(HWND, String)>,
}

/// Every window that belongs on the bar, with its title, in z-order.
pub fn enumerate(own: HWND) -> Vec<(HWND, String)> {
    let mut scan = Scan { own, found: Vec::new() };
    unsafe { EnumWindows(Some(visit), &mut scan as *mut Scan as LPARAM) };
    scan.found
}

unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let scan = &mut *(lparam as *mut Scan);
    if hwnd != scan.own {
        if let Some(title) = task_title(hwnd) {
            scan.found.push((hwnd, title));
        }
    }
    1
}

/// The title of a window if it is one the user would expect on the taskbar.
unsafe fn task_title(hwnd: HWND) -> Option<String> {
    if IsWindowVisible(hwnd) == 0 {
        return None;
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    let app_window = ex & WS_EX_APPWINDOW != 0;
    if ex & WS_EX_TOOLWINDOW != 0 {
        return None;
    }
    if !app_window && (ex & WS_EX_NOACTIVATE != 0 || !GetWindow(hwnd, GW_OWNER).is_null()) {
        return None;
    }
    // Store apps keep invisible "cloaked" windows around; they are not tasks.
    let mut cloaked = 0u32;
    DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, size_of::<u32>() as u32);
    if cloaked != 0 {
        return None;
    }
    let mut class = [0u16; 128];
    let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
    if NOT_TASKS.contains(&from_wide(&class, len).as_str()) {
        return None;
    }
    let mut text = [0u16; 256];
    let len = GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32).max(0) as usize;
    if len == 0 {
        return None;
    }
    Some(from_wide(&text, len))
}

/// The small icon of a window. The icon belongs to that window: never destroy it.
/// This asks the window itself, so it must not run while our own state is borrowed.
pub fn icon_for(hwnd: HWND) -> HICON {
    unsafe {
        for kind in [ICON_SMALL2, ICON_SMALL, ICON_BIG] {
            let mut icon = 0usize;
            SendMessageTimeoutW(hwnd, WM_GETICON, kind, 0, SMTO_ABORTIFHUNG, 100, &mut icon);
            if icon != 0 {
                return icon as HICON;
            }
        }
        for index in [GCLP_HICONSM, GCLP_HICON] {
            let icon = GetClassLongPtrW(hwnd, index);
            if icon != 0 {
                return icon as HICON;
            }
        }
        LoadIconW(std::ptr::null_mut(), IDI_APPLICATION)
    }
}
