//! Hiding and restoring the taskbar that Windows itself draws.
//!
//! The native taskbar is put in auto-hide mode, so it stops reserving screen
//! space, and its window is hidden. What it was set to before is kept in a
//! small file, so that `SnazzyShell --restore` can put it back even after a
//! crash or a killed process.

use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Shell::{SHAppBarMessage, APPBARDATA};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowThreadProcessId, IsWindowVisible, ShowWindow, SW_HIDE,
    SW_SHOWNOACTIVATE,
};

use crate::util::wide;

const ABM_GETSTATE: u32 = 4;
const ABM_SETSTATE: u32 = 10;
const ABS_AUTOHIDE: isize = 1;

/// The taskbar window of Windows itself. SnazzyShell owns a window of the
/// same class (see `tray.rs`), so ours has to be skipped.
pub fn tray() -> HWND {
    let class = wide("Shell_TrayWnd");
    let mut hwnd: HWND = null_mut();
    unsafe {
        loop {
            hwnd = FindWindowExW(null_mut(), hwnd, class.as_ptr(), null());
            if hwnd.is_null() {
                return hwnd;
            }
            let mut process = 0u32;
            GetWindowThreadProcessId(hwnd, &mut process);
            if process != GetCurrentProcessId() {
                return hwnd;
            }
        }
    }
}

fn state_file() -> PathBuf {
    std::env::temp_dir().join("snazzyshell-native-taskbar.state")
}

fn appbar_data(hwnd: HWND) -> APPBARDATA {
    let mut data: APPBARDATA = unsafe { zeroed() };
    data.cbSize = size_of::<APPBARDATA>() as u32;
    data.hWnd = hwnd;
    data
}

/// Send a docking request to the native taskbar.
pub fn appbar_message(message: u32, data: &mut APPBARDATA) -> usize {
    crate::tray::behind_native(|| unsafe { SHAppBarMessage(message, data) })
}

fn autohide(tray: HWND) -> bool {
    let mut data = appbar_data(tray);
    let state = appbar_message(ABM_GETSTATE, &mut data) as isize;
    state & ABS_AUTOHIDE != 0
}

fn set_autohide(tray: HWND, on: bool) {
    let mut data = appbar_data(tray);
    data.lParam = if on { ABS_AUTOHIDE } else { 0 };
    appbar_message(ABM_SETSTATE, &mut data);
}

/// Hide the native taskbar and free the screen space it reserved.
pub fn hide() {
    let tray = tray();
    if tray.is_null() {
        return;
    }
    // A state file that is already there comes from a run that did not end
    // cleanly: it holds the user's real setting, so it is kept.
    let file = state_file();
    if !file.exists() {
        let _ = std::fs::write(&file, if autohide(tray) { "1" } else { "0" });
    }
    set_autohide(tray, true);
    unsafe { ShowWindow(tray, SW_HIDE) };
}

/// Explorer shows its taskbar again now and then; hide it once more.
pub fn keep_hidden() {
    let tray = tray();
    if !tray.is_null() && unsafe { IsWindowVisible(tray) } != 0 {
        unsafe { ShowWindow(tray, SW_HIDE) };
    }
}

/// Show the native taskbar again, with the auto-hide setting it had.
pub fn restore() {
    let tray = tray();
    if tray.is_null() {
        return;
    }
    let file = state_file();
    if let Ok(saved) = std::fs::read_to_string(&file) {
        set_autohide(tray, saved.trim() == "1");
        let _ = std::fs::remove_file(&file);
    }
    unsafe { ShowWindow(tray, SW_SHOWNOACTIVATE) };
}
