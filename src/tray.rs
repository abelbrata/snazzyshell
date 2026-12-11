//! The notification area: the small icons of running programs and of Windows
//! itself (network, volume, safely remove hardware and so on).
//!
//! Programs hand their icon to whichever window of class `Shell_TrayWnd` they
//! find first. SnazzyShell therefore owns a hidden window of that class, kept
//! above the native one. Each icon message is recorded here and passed on to
//! the native taskbar as well, so that one stays complete for when SnazzyShell
//! closes. Everything else that reaches the window is passed on untouched.

use std::cell::{Cell, RefCell};
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, DeleteObject, GetDC, GetDIBits, GetObjectW, InvalidateRect, ReleaseDC, BITMAP,
    BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CopyIcon, CreateIconIndirect, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyWindow, GetCursorPos, GetIconInfo, GetWindowThreadProcessId, ICONINFO,
    SW_SHOWNORMAL, IsWindow, RegisterClassExW,
    RegisterWindowMessageW, SendMessageTimeoutW, SendNotifyMessageW, SetWindowPos, HICON,
    HWND_BOTTOM, HWND_BROADCAST, HWND_TOPMOST, SMTO_ABORTIFHUNG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    WM_ACTIVATEAPP, WM_COMMAND, WM_CONTEXTMENU, WM_COPYDATA, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_USER, WNDCLASSEXW, WS_CLIPCHILDREN,
    WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::native_bar;
use crate::util::{is_windows_11, press_keys, wide};

const TRAY_CLASS: &str = "Shell_TrayWnd";

// What a WM_COPYDATA sent to the taskbar carries.
const COPYDATA_ICON: usize = 1;
const COPYDATA_ICON_RECT: usize = 3;
const ICON_DATA_SIGNATURE: u32 = 0x3475_3423;

const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 0x01;
const NIF_ICON: u32 = 0x02;
const NIF_STATE: u32 = 0x08;
const NIF_GUID: u32 = 0x20;
const NIS_HIDDEN: u32 = 0x01;
const NIN_SELECT: u32 = WM_USER;

// Byte offsets in the icon message. Its layout is the same whether the
// sending program is 32-bit or 64-bit: handles are always four bytes.
const AT_SIGNATURE: usize = 0;
const AT_MESSAGE: usize = 4;
const AT_OWNER: usize = 12;
const AT_ID: usize = 16;
const AT_FLAGS: usize = 20;
const AT_CALLBACK: usize = 24;
const AT_ICON: usize = 28;
const AT_TIP: usize = 32;
const AT_STATE: usize = 288;
const AT_STATE_MASK: usize = 292;
const AT_VERSION: usize = 808;
const AT_GUID: usize = 944;

// Byte offsets in a request for the screen position of an icon.
const RECT_AT_KIND: usize = 4;
const RECT_AT_OWNER: usize = 16;
const RECT_AT_ID: usize = 20;
const RECT_AT_GUID: usize = 24;

/// The icons of Windows itself for volume, network and battery. Only the
/// first byte differs. On Windows 11 all three open the quick settings panel.
const SYSTEM_GUID_TAIL: [u8; 15] =
    [0xAE, 0x20, 0x78, 0xE3, 0x23, 0x29, 0x42, 0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C];
const SYSTEM_GUID_FIRST: [u8; 3] = [0x73, 0x74, 0x75];
const NETWORK_GUID_FIRST: u8 = 0x74;

const VK_LWIN: u16 = 0x5B;
const VK_A: u16 = 0x41;

#[repr(C)]
struct CopyData {
    kind: usize,
    len: u32,
    data: *const u8,
}

struct Icon {
    owner: HWND,
    id: u32,
    guid: Option<[u8; 16]>,
    callback: u32,
    image: HICON,
    version: u32,
    hidden: bool,
    /// Where the bar last drew it, in screen coordinates.
    place: RECT,
}

/// What the bar draws for one icon.
pub enum Picture {
    Icon(HICON),
    /// SnazzyShell's own network symbol, see `network_missing`.
    Network,
}

#[derive(Clone, Copy)]
pub enum Mouse {
    LeftDown,
    LeftUp,
    LeftDouble,
    RightDown,
    RightUp,
}

thread_local! {
    static ICONS: RefCell<Vec<Icon>> = const { RefCell::new(Vec::new()) };
    static BAR: Cell<HWND> = const { Cell::new(null_mut()) };
    static WINDOW: Cell<HWND> = const { Cell::new(null_mut()) };
    /// True until the icons have been asked for, see `tick`.
    static ANNOUNCE_DUE: Cell<bool> = const { Cell::new(false) };
    /// True from our own announcement until the bar has seen it come back.
    static OWN_ANNOUNCEMENT: Cell<bool> = const { Cell::new(false) };
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    match bytes.get(at..at + 4) {
        Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        None => 0,
    }
}

/// A window or icon handle as it travels in the message: four bytes, signed.
fn handle_at(bytes: &[u8], at: usize) -> *mut core::ffi::c_void {
    u32_at(bytes, at) as i32 as isize as *mut _
}

fn guid_at(bytes: &[u8], at: usize) -> Option<[u8; 16]> {
    bytes.get(at..at + 16)?.try_into().ok()
}

fn find(icons: &[Icon], owner: HWND, id: u32, guid: Option<[u8; 16]>) -> Option<usize> {
    icons.iter().position(|icon| match guid {
        Some(guid) => icon.guid == Some(guid),
        None => icon.guid.is_none() && icon.owner == owner && icon.id == id,
    })
}

fn is_system(guid: Option<[u8; 16]>, first: &[u8]) -> bool {
    guid.is_some_and(|g| first.contains(&g[0]) && g[1..] == SYSTEM_GUID_TAIL)
}

/// Windows only hands over its network icon when the connection changes,
/// which can take hours. Until then the bar shows a symbol of its own.
fn network_missing(icons: &[Icon]) -> bool {
    !icons.iter().any(|icon| is_system(icon.guid, &[NETWORK_GUID_FIRST]))
}

/// Many icons are plain white, made for a dark taskbar, and all but vanish on
/// a light grey one. Such an icon is replaced by a black copy of itself.
/// Takes ownership of `icon` and returns the icon to use.
unsafe fn darken_if_pale(icon: HICON) -> HICON {
    let mut info: ICONINFO = zeroed();
    if icon.is_null() || GetIconInfo(icon, &mut info) == 0 {
        return icon;
    }
    let dark = (|| {
        if info.hbmColor.is_null() {
            return None;
        }
        let mut bitmap: BITMAP = zeroed();
        GetObjectW(info.hbmColor, size_of::<BITMAP>() as i32, &mut bitmap as *mut BITMAP as *mut _);
        let (width, height) = (bitmap.bmWidth, bitmap.bmHeight);
        if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
            return None;
        }
        let mut header: BITMAPINFO = zeroed();
        header.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        header.bmiHeader.biWidth = width;
        header.bmiHeader.biHeight = -height;
        header.bmiHeader.biPlanes = 1;
        header.bmiHeader.biBitCount = 32;
        let mut pixels = vec![0u32; (width * height) as usize];
        let screen = GetDC(null_mut());
        let rows = GetDIBits(
            screen,
            info.hbmColor,
            0,
            height as u32,
            pixels.as_mut_ptr() as *mut _,
            &mut header,
            DIB_RGB_COLORS,
        );
        ReleaseDC(null_mut(), screen);
        if rows == 0 {
            return None;
        }
        // Judge by the pixels that are (nearly) opaque; an icon without an
        // alpha channel has none and is left alone.
        let solid: Vec<u32> = pixels.iter().copied().filter(|p| p >> 24 >= 200).collect();
        let pale = solid
            .iter()
            .filter(|&&p| {
                let channels = [p & 0xFF, (p >> 8) & 0xFF, (p >> 16) & 0xFF];
                let (low, high) = (channels.iter().min().unwrap(), channels.iter().max().unwrap());
                *low >= 170 && high - low <= 48
            })
            .count();
        if solid.is_empty() || pale * 100 < solid.len() * 92 {
            return None;
        }
        for pixel in &mut pixels {
            *pixel &= 0xFF00_0000;
        }
        let color = CreateBitmap(width, height, 1, 32, pixels.as_ptr() as *const _);
        let mut parts = info;
        parts.hbmColor = color;
        let dark = CreateIconIndirect(&parts);
        DeleteObject(color);
        (!dark.is_null()).then_some(dark)
    })();
    if !info.hbmColor.is_null() {
        DeleteObject(info.hbmColor);
    }
    if !info.hbmMask.is_null() {
        DeleteObject(info.hbmMask);
    }
    match dark {
        Some(dark) => {
            DestroyIcon(icon);
            dark
        }
        None => icon,
    }
}

/// Record what one icon message says. False when the message is not one.
fn record(bytes: &[u8]) -> bool {
    if bytes.len() < AT_TIP || u32_at(bytes, AT_SIGNATURE) != ICON_DATA_SIGNATURE {
        return false;
    }
    let message = u32_at(bytes, AT_MESSAGE);
    let owner: HWND = handle_at(bytes, AT_OWNER);
    let id = u32_at(bytes, AT_ID);
    let flags = u32_at(bytes, AT_FLAGS);
    let guid = if flags & NIF_GUID != 0 { guid_at(bytes, AT_GUID) } else { None };

    ICONS.with_borrow_mut(|icons| {
        let existing = find(icons, owner, id, guid);
        match message {
            NIM_ADD | NIM_MODIFY => {
                let index = match existing {
                    Some(index) => index,
                    // A change to an icon we never saw being added: take it
                    // on if the message brings the picture along.
                    None if message == NIM_ADD || flags & NIF_ICON != 0 => {
                        icons.push(Icon {
                            owner,
                            id,
                            guid,
                            callback: 0,
                            image: null_mut(),
                            version: 0,
                            hidden: false,
                            place: unsafe { zeroed() },
                        });
                        icons.len() - 1
                    }
                    None => return,
                };
                let icon = &mut icons[index];
                icon.owner = owner;
                icon.id = id;
                if flags & NIF_MESSAGE != 0 {
                    icon.callback = u32_at(bytes, AT_CALLBACK);
                }
                if flags & NIF_ICON != 0 {
                    // The program may destroy its icon right after this
                    // message, so the bar keeps a copy of its own.
                    unsafe {
                        if !icon.image.is_null() {
                            DestroyIcon(icon.image);
                        }
                        icon.image = darken_if_pale(CopyIcon(handle_at(bytes, AT_ICON)));
                    }
                }
                if flags & NIF_STATE != 0 && u32_at(bytes, AT_STATE_MASK) & NIS_HIDDEN != 0 {
                    icon.hidden = u32_at(bytes, AT_STATE) & NIS_HIDDEN != 0;
                }
            }
            NIM_DELETE => {
                if let Some(index) = existing {
                    let gone = icons.remove(index);
                    if !gone.image.is_null() {
                        unsafe { DestroyIcon(gone.image) };
                    }
                }
            }
            NIM_SETVERSION => {
                if let Some(index) = existing {
                    icons[index].version = u32_at(bytes, AT_VERSION);
                }
            }
            _ => {}
        }
    });
    true
}

/// Answer a program that asks where its icon is, if we show that icon.
fn icon_place(bytes: &[u8]) -> Option<LRESULT> {
    let owner: HWND = handle_at(bytes, RECT_AT_OWNER);
    let id = u32_at(bytes, RECT_AT_ID);
    let guid = guid_at(bytes, RECT_AT_GUID).filter(|g| g.iter().any(|b| *b != 0));
    ICONS.with_borrow(|icons| {
        let place = icons[find(icons, owner, id, guid)?].place;
        let pack = |low: i32, high: i32| ((low & 0xFFFF) | ((high & 0xFFFF) << 16)) as LRESULT;
        Some(match u32_at(bytes, RECT_AT_KIND) {
            1 => pack(place.left, place.top),
            _ => pack(place.right - place.left, place.bottom - place.top),
        })
    })
}

unsafe fn pass_on(msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let native = native_bar::tray();
    if native.is_null() {
        return 0;
    }
    let mut result = 0usize;
    SendMessageTimeoutW(native, msg, wparam, lparam, SMTO_ABORTIFHUNG, 1000, &mut result);
    result as LRESULT
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA && lparam != 0 {
        let data = &*(lparam as *const CopyData);
        let bytes: &[u8] = if data.data.is_null() {
            &[]
        } else {
            std::slice::from_raw_parts(data.data, data.len as usize)
        };
        match data.kind {
            COPYDATA_ICON if record(bytes) => {
                InvalidateRect(BAR.get(), null(), 0);
                pass_on(msg, wparam, lparam);
                return 1;
            }
            COPYDATA_ICON_RECT => {
                if let Some(answer) = icon_place(bytes) {
                    return answer;
                }
            }
            _ => {}
        }
        return pass_on(msg, wparam, lparam);
    }
    if msg == WM_ACTIVATEAPP || msg == WM_COMMAND || msg >= WM_USER {
        return pass_on(msg, wparam, lparam);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Run `f` with our window out of the way, so that a taskbar lookup made
/// inside `f` finds the native taskbar.
///
/// SnazzyShell's own docking requests need this. They carry a block of
/// memory shared with the process that owns the taskbar window they find;
/// found through our window, that block would be shared with ourselves and
/// the native taskbar could not read it.
pub fn behind_native<R>(f: impl FnOnce() -> R) -> R {
    let window = WINDOW.get();
    if window.is_null() {
        return f();
    }
    let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    unsafe { SetWindowPos(window, HWND_BOTTOM, 0, 0, 0, 0, keep) };
    let result = f();
    unsafe { SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, keep) };
    result
}

/// Start collecting icons for the given bar window.
pub fn start(bar: HWND) {
    unsafe {
        BAR.set(bar);
        let instance = GetModuleHandleW(null());
        let class_name = wide(TRAY_CLASS);
        let mut class: WNDCLASSEXW = zeroed();
        class.cbSize = size_of::<WNDCLASSEXW>() as u32;
        class.lpfnWndProc = Some(wnd_proc);
        class.hInstance = instance;
        class.lpszClassName = class_name.as_ptr();
        RegisterClassExW(&class);
        // Never shown: it only has to be the first of its class in z-order.
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            null(),
            WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        WINDOW.set(window);
        ANNOUNCE_DUE.set(!window.is_null());
    }
}

/// The announcement is a broadcast, so the bar receives it too. True, once,
/// when the one it just received is our own and not Explorer restarting.
pub fn own_announcement() -> bool {
    OWN_ANNOUNCEMENT.replace(false)
}

pub fn stop() {
    unsafe {
        let window = WINDOW.replace(null_mut());
        if !window.is_null() {
            DestroyWindow(window);
        }
        for icon in ICONS.take() {
            if !icon.image.is_null() {
                DestroyIcon(icon.image);
            }
        }
    }
}

/// Once a second: stay in front of the native taskbar window, keep the same
/// place as the bar, and drop the icons of programs that are gone.
/// Returns true when icons were dropped.
pub fn tick(bar_rect: &RECT) -> bool {
    unsafe {
        let window = WINDOW.get();
        // Ask for the icons: this is the announcement Explorer makes when its
        // taskbar starts, and every program with an icon answers by adding
        // the icon again. It waits for the first tick because the answers
        // must not arrive while the bar is still docking, see `behind_native`.
        if ANNOUNCE_DUE.replace(false) {
            OWN_ANNOUNCEMENT.set(true);
            let announce = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
            SendNotifyMessageW(HWND_BROADCAST, announce, 0, 0);
        }
        if !window.is_null() {
            let r = bar_rect;
            SetWindowPos(window, HWND_TOPMOST, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE);
            SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        ICONS.with_borrow_mut(|icons| {
            let before = icons.len();
            icons.retain(|icon| {
                let alive = IsWindow(icon.owner) != 0;
                if !alive && !icon.image.is_null() {
                    DestroyIcon(icon.image);
                }
                alive
            });
            icons.len() != before
        })
    }
}

/// The pictures of the icons to show, left to right.
pub fn pictures() -> Vec<Picture> {
    ICONS.with_borrow(|icons| {
        let own = network_missing(icons).then_some(Picture::Network);
        own.into_iter()
            .chain(icons.iter().filter(|i| !i.hidden).map(|i| Picture::Icon(i.image)))
            .collect()
    })
}

pub fn count() -> usize {
    ICONS.with_borrow(|icons| {
        icons.iter().filter(|i| !i.hidden).count() + usize::from(network_missing(icons))
    })
}

/// Remember where the bar drew each icon, in screen coordinates.
pub fn set_places(places: &[RECT]) {
    ICONS.with_borrow_mut(|icons| {
        let skip = usize::from(network_missing(icons));
        for (icon, place) in icons.iter_mut().filter(|i| !i.hidden).zip(places.iter().skip(skip)) {
            icon.place = *place;
        }
    });
}

/// The panel with the network list.
fn open_network_panel() {
    if is_windows_11() {
        press_keys(&[VK_LWIN, VK_A]);
    } else {
        let target = wide("ms-availablenetworks:");
        unsafe {
            ShellExecuteW(null_mut(), wide("open").as_ptr(), target.as_ptr(), null(), null(), SW_SHOWNORMAL)
        };
    }
}

/// Tell the program behind the icon at `index` (among those shown) about a
/// mouse button.
pub fn click(index: usize, mouse: Mouse) {
    let own_network = ICONS.with_borrow(|icons| network_missing(icons));
    if own_network && index == 0 {
        if matches!(mouse, Mouse::LeftUp) {
            open_network_panel();
        }
        return;
    }
    let index = index - usize::from(own_network);
    let Some((owner, id, callback, version, guid)) = ICONS.with_borrow(|icons| {
        let icon = icons.iter().filter(|i| !i.hidden).nth(index)?;
        Some((icon.owner, icon.id, icon.callback, icon.version, icon.guid))
    }) else {
        return;
    };
    let left = matches!(mouse, Mouse::LeftDown | Mouse::LeftUp | Mouse::LeftDouble);
    if left && is_system(guid, &SYSTEM_GUID_FIRST) && is_windows_11() {
        // These three have no flyout of their own on Windows 11.
        if matches!(mouse, Mouse::LeftUp) {
            press_keys(&[VK_LWIN, VK_A]);
        }
        return;
    }
    if callback == 0 {
        return;
    }
    let messages: &[u32] = match mouse {
        Mouse::LeftDown => &[WM_LBUTTONDOWN],
        Mouse::LeftUp if version > 3 => &[WM_LBUTTONUP, NIN_SELECT],
        Mouse::LeftUp => &[WM_LBUTTONUP],
        Mouse::LeftDouble => &[WM_LBUTTONDBLCLK],
        Mouse::RightDown => &[WM_RBUTTONDOWN],
        Mouse::RightUp if version > 3 => &[WM_RBUTTONUP, WM_CONTEXTMENU],
        Mouse::RightUp => &[WM_RBUTTONUP],
    };
    unsafe {
        let mut at: POINT = zeroed();
        GetCursorPos(&mut at);
        // Let the program bring its menu or window to the front.
        let mut process = 0u32;
        GetWindowThreadProcessId(owner, &mut process);
        AllowSetForegroundWindow(process);
        for &message in messages {
            let (wparam, lparam) = if version > 3 {
                (
                    ((at.x & 0xFFFF) | ((at.y & 0xFFFF) << 16)) as u32 as WPARAM,
                    (message | (id << 16)) as LPARAM,
                )
            } else {
                (id as WPARAM, message as LPARAM)
            };
            SendNotifyMessageW(owner, callback, wparam, lparam);
        }
    }
}
