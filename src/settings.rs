//! What the user can change about SnazzyShell, where it is kept, and the
//! window to change it in.
//!
//! The settings live in `%APPDATA%\SnazzyShell\settings.ini` as plain
//! `name=value` lines.

use std::cell::{Cell, RefCell};
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{CreateFontW, DeleteObject, HBRUSH, HFONT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, GetDlgItem,
    GetSystemMetrics, GetWindowTextW, WS_GROUP, IsDialogMessageW, LoadCursorW, PostMessageW,
    RegisterClassExW, SendMessageW, SetForegroundWindow, SetWindowTextW, ShowWindow, HMENU,
    IDC_ARROW, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNORMAL, WM_CLOSE, WM_COMMAND, WM_DESTROY,
    WM_SETFONT, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::util::{from_wide, wide};

pub const MAX_ROWS: i32 = 6;
const MAX_BANNER: usize = 40;
const DEFAULT_BANNER: &str = "SnazzyShell";

const CLASS_NAME: &str = "SnazzyShell.Settings";
const ID_OK: isize = 1;
const ID_CANCEL: isize = 2;
const ID_BANNER: isize = 100;
const ID_ROWS: isize = 101;
const ID_STYLE_95: isize = 102;
const ID_STYLE_98: isize = 103;
const ID_STYLE_DOCK: isize = 106;
const ID_TITLE_BARS: isize = 104;

const ES_AUTOHSCROLL: u32 = 0x0080;
const ES_NUMBER: u32 = 0x2000;
const BS_DEFPUSHBUTTON: u32 = 0x0001;
const BS_AUTORADIOBUTTON: u32 = 0x0009;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const EM_SETLIMITTEXT: u32 = 0x00C5;
/// The system colour of dialog backgrounds, as a class brush.
const DIALOG_BRUSH: isize = 15 + 1;

/// Which desktop of the 1990s the bar and the Start menu take after.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// Grey Start menu banner, nothing between Start and the window buttons.
    Classic95,
    /// Blue banner, a longer Start menu, and a Quick Launch strip on the bar.
    Classic98,
    /// A slim bar along the top of the screen and a dock of icons at the bottom.
    Dock,
}

#[derive(Clone)]
pub struct Settings {
    pub style: Style,
    /// The text on the side banner of the Start menu. May be empty.
    pub banner: String,
    /// Rows of window buttons on the bar.
    pub rows: i32,
    /// Retro title bars on the windows of other programs. Experimental.
    pub title_bars: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { style: Style::Classic95, banner: DEFAULT_BANNER.to_owned(), rows: 1, title_bars: false }
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Settings>> = const { RefCell::new(None) };
    static WINDOW: Cell<HWND> = const { Cell::new(null_mut()) };
    static FONT: Cell<HFONT> = const { Cell::new(null_mut()) };
    /// The window that is told when the settings change, and with what message.
    static LISTENER: Cell<(HWND, u32)> = const { Cell::new((null_mut(), 0)) };
}

fn folder() -> Option<PathBuf> {
    Some(Path::new(&std::env::var_os("APPDATA")?).join("SnazzyShell"))
}

fn load() -> Settings {
    let mut settings = Settings::default();
    let Some(folder) = folder() else { return settings };
    match std::fs::read_to_string(folder.join("settings.ini")) {
        Ok(text) => {
            for (name, value) in text.lines().filter_map(|line| line.split_once('=')) {
                match name.trim() {
                    "banner" => settings.banner = value.trim().chars().take(MAX_BANNER).collect(),
                    "rows" => settings.rows = value.trim().parse().unwrap_or(1),
                    "style" if value.trim() == "98" => settings.style = Style::Classic98,
                    "style" if value.trim() == "dock" => settings.style = Style::Dock,
                    "titlebars" => settings.title_bars = value.trim() == "1",
                    _ => {}
                }
            }
        }
        // The first versions kept only the number of rows, in a file of its own.
        Err(_) => {
            if let Ok(rows) = std::fs::read_to_string(folder.join("rows.txt")) {
                settings.rows = rows.trim().parse().unwrap_or(1);
            }
        }
    }
    settings.rows = settings.rows.clamp(1, MAX_ROWS);
    settings
}

fn save(settings: &Settings) {
    let Some(folder) = folder() else { return };
    let _ = std::fs::create_dir_all(&folder);
    let style = match settings.style {
        Style::Classic95 => "95",
        Style::Classic98 => "98",
        Style::Dock => "dock",
    };
    let text = format!(
        "style={style}\nbanner={}\nrows={}\ntitlebars={}\n",
        settings.banner,
        settings.rows,
        u8::from(settings.title_bars)
    );
    let _ = std::fs::write(folder.join("settings.ini"), text);
}

/// The settings as they are now.
pub fn get() -> Settings {
    CURRENT.with_borrow_mut(|current| current.get_or_insert_with(load).clone())
}

/// Change the settings and write them to disk.
pub fn update(change: impl FnOnce(&mut Settings)) {
    let mut settings = get();
    change(&mut settings);
    save(&settings);
    CURRENT.set(Some(settings));
}

// ------------------------------------------------------------------ window

unsafe fn control(
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    ex_style: u32,
    id: isize,
    place: (i32, i32, i32, i32),
    dpi: i32,
) -> HWND {
    let px = |v: i32| v * dpi / 96;
    let hwnd = CreateWindowExW(
        ex_style,
        wide(class).as_ptr(),
        wide(text).as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        px(place.0),
        px(place.1),
        px(place.2),
        px(place.3),
        parent,
        id as HMENU,
        GetModuleHandleW(null()),
        null(),
    );
    SendMessageW(hwnd, WM_SETFONT, FONT.get() as WPARAM, 1);
    hwnd
}

unsafe fn text_of(window: HWND, id: isize) -> String {
    let mut buf = [0u16; 128];
    let len = GetWindowTextW(GetDlgItem(window, id as i32), buf.as_mut_ptr(), buf.len() as i32);
    from_wide(&buf, len.max(0) as usize)
}

unsafe fn apply(window: HWND) {
    let banner: String = text_of(window, ID_BANNER).trim().chars().take(MAX_BANNER).collect();
    let rows = text_of(window, ID_ROWS).trim().parse::<i32>().ok();
    let classic_98 = SendMessageW(GetDlgItem(window, ID_STYLE_98 as i32), BM_GETCHECK, 0, 0) == 1;
    let dock = SendMessageW(GetDlgItem(window, ID_STYLE_DOCK as i32), BM_GETCHECK, 0, 0) == 1;
    let title_bars = SendMessageW(GetDlgItem(window, ID_TITLE_BARS as i32), BM_GETCHECK, 0, 0) == 1;
    update(|settings| {
        settings.title_bars = title_bars;
        settings.style = if dock {
            Style::Dock
        } else if classic_98 {
            Style::Classic98
        } else {
            Style::Classic95
        };
        settings.banner = banner;
        if let Some(rows) = rows {
            settings.rows = rows.clamp(1, MAX_ROWS);
        }
    });
    let (listener, message) = LISTENER.get();
    PostMessageW(listener, message, 0, 0);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // Enter and Esc arrive as the OK and Cancel commands.
        WM_COMMAND => {
            match (wparam & 0xFFFF) as isize {
                ID_OK => {
                    apply(hwnd);
                    DestroyWindow(hwnd);
                }
                ID_CANCEL => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            WINDOW.set(null_mut());
            DeleteObject(FONT.replace(null_mut()));
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Open the settings window, or bring it forward when it is already open.
/// `listener` receives `message` after the user confirmed a change.
pub fn open(listener: HWND, message: u32, dpi: i32) {
    unsafe {
        let existing = WINDOW.get();
        if !existing.is_null() {
            SetForegroundWindow(existing);
            return;
        }
        LISTENER.set((listener, message));
        let instance = GetModuleHandleW(null());
        let class_name = wide(CLASS_NAME);
        let mut class: WNDCLASSEXW = zeroed();
        class.cbSize = size_of::<WNDCLASSEXW>() as u32;
        class.lpfnWndProc = Some(wnd_proc);
        class.hInstance = instance;
        class.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        class.hbrBackground = DIALOG_BRUSH as HBRUSH;
        class.lpszClassName = class_name.as_ptr();
        class.hIcon = crate::theme::app_icon(32);
        class.hIconSm = crate::theme::app_icon(16);
        // Fails harmlessly from the second time on.
        RegisterClassExW(&class);

        let px = |v: i32| v * dpi / 96;
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let mut frame = RECT { left: 0, top: 0, right: px(330), bottom: px(184) };
        AdjustWindowRectEx(&mut frame, style, 0, WS_EX_DLGMODALFRAME);
        let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
        let window = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class_name.as_ptr(),
            wide("SnazzyShell Settings").as_ptr(),
            style,
            (GetSystemMetrics(SM_CXSCREEN) - width) / 2,
            (GetSystemMetrics(SM_CYSCREEN) - height) / 2,
            width,
            height,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            return;
        }
        WINDOW.set(window);
        let face = wide(if dpi == 96 { "MS Sans Serif" } else { "Microsoft Sans Serif" });
        FONT.set(CreateFontW(-((8 * dpi + 36) / 72), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 0, 0, face.as_ptr()));

        let settings = get();
        control(window, "STATIC", "Style:", 0, 0, -1, (12, 14, 100, 16), dpi);
        let radio = WS_TABSTOP | BS_AUTORADIOBUTTON;
        let style_95 = control(window, "BUTTON", "Classic &95", radio | WS_GROUP, 0, ID_STYLE_95, (120, 12, 74, 18), dpi);
        let style_98 = control(window, "BUTTON", "Classic 9&8", radio, 0, ID_STYLE_98, (196, 12, 74, 18), dpi);
        let style_dock = control(window, "BUTTON", "&Dock", radio, 0, ID_STYLE_DOCK, (272, 12, 50, 18), dpi);
        let chosen = match settings.style {
            Style::Classic95 => style_95,
            Style::Classic98 => style_98,
            Style::Dock => style_dock,
        };
        SendMessageW(chosen, BM_SETCHECK, 1, 0);
        control(window, "STATIC", "Start menu &banner text:", WS_GROUP, 0, -1, (12, 45, 150, 16), dpi);
        let banner = control(
            window,
            "EDIT",
            &settings.banner,
            WS_TABSTOP | ES_AUTOHSCROLL,
            WS_EX_CLIENTEDGE,
            ID_BANNER,
            (166, 42, 152, 21),
            dpi,
        );
        SendMessageW(banner, EM_SETLIMITTEXT, MAX_BANNER, 0);
        control(window, "STATIC", &format!("Taskbar &rows (1-{MAX_ROWS}):"), 0, 0, -1, (12, 75, 150, 16), dpi);
        control(
            window,
            "EDIT",
            &settings.rows.to_string(),
            WS_TABSTOP | ES_NUMBER,
            WS_EX_CLIENTEDGE,
            ID_ROWS,
            (166, 72, 40, 21),
            dpi,
        );
        let title_bars = control(
            window,
            "BUTTON",
            "Retro &title bars on application windows (experimental)",
            WS_TABSTOP | BS_AUTOCHECKBOX,
            0,
            ID_TITLE_BARS,
            (12, 104, 306, 18),
            dpi,
        );
        SendMessageW(title_bars, BM_SETCHECK, usize::from(settings.title_bars), 0);
        control(window, "BUTTON", "OK", WS_TABSTOP | BS_DEFPUSHBUTTON, 0, ID_OK, (158, 149, 75, 23), dpi);
        control(window, "BUTTON", "Cancel", WS_TABSTOP, 0, ID_CANCEL, (243, 149, 75, 23), dpi);

        ShowWindow(window, SW_SHOWNORMAL);
        SetForegroundWindow(window);
        SetFocus(banner);
        // Select the text, ready to be typed over.
        SetWindowTextW(banner, wide(&settings.banner).as_ptr());
        SendMessageW(banner, 0x00B1, 0, -1);
    }
}

/// Close the settings window without saving, if it is open.
pub fn close() {
    let window = WINDOW.get();
    if !window.is_null() {
        unsafe { DestroyWindow(window) };
    }
}

/// Let the settings window have a message first: Tab, Enter and Esc work in
/// it like in a dialog. True when the message needs no further handling.
pub fn handles(msg: &MSG) -> bool {
    let window = WINDOW.get();
    !window.is_null() && unsafe { IsDialogMessageW(window, msg) } != 0
}
