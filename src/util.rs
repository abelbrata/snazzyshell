//! Small helpers shared by the other modules.

use std::ptr::null;

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;

/// A Rust string as a NUL-terminated UTF-16 string for Win32 calls.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Text from a UTF-16 buffer of which `len` units are in use.
pub fn from_wide(buf: &[u16], len: usize) -> String {
    String::from_utf16_lossy(&buf[..len.min(buf.len())])
}

/// False when another SnazzyShell already runs in this session.
/// The mutex is held until the process ends.
pub fn claim_single_instance() -> bool {
    unsafe {
        let handle = CreateMutexW(null(), 0, wide("SnazzyShell.SingleInstance").as_ptr());
        !handle.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

#[repr(C)]
struct OsVersion {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    service_pack: [u16; 128],
}

#[link(name = "ntdll")]
extern "system" {
    fn RtlGetVersion(info: *mut OsVersion) -> i32;
}

/// True on Windows 11, where the network, volume and battery icons open one
/// shared panel instead of having flyouts of their own.
pub fn is_windows_11() -> bool {
    static ANSWER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ANSWER.get_or_init(|| unsafe {
        let mut info: OsVersion = std::mem::zeroed();
        info.size = std::mem::size_of::<OsVersion>() as u32;
        RtlGetVersion(&mut info) == 0 && info.build >= 22000
    })
}

/// Press and release a key combination, such as Win+A.
pub fn press_keys(keys: &[u16]) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_KEYBOARD, KEYEVENTF_KEYUP,
    };
    let mut inputs: Vec<INPUT> = Vec::new();
    for (key, up) in keys.iter().map(|k| (*k, false)).chain(keys.iter().rev().map(|k| (*k, true))) {
        let mut input: INPUT = unsafe { std::mem::zeroed() };
        input.r#type = INPUT_KEYBOARD;
        input.Anonymous.ki.wVk = key;
        input.Anonymous.ki.dwFlags = if up { KEYEVENTF_KEYUP } else { 0 };
        inputs.push(input);
    }
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
}
