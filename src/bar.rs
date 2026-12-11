//! The bar itself: a window docked to the bottom of the primary screen with a
//! Start button, one button per open window, and a clock.

use std::cell::RefCell;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Globalization::GetTimeFormatEx;
use windows_sys::Win32::Graphics::Gdi::{
    Arc, BeginPaint, BitBlt, CreateBitmap, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
    CreatePatternBrush, CreatePen, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    FillRect, InvalidateRect, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    UpdateWindow, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    HBRUSH, HDC, HFONT, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Shutdown::{ExitWindowsEx, EWX_LOGOFF};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::Shell::{ShellExecuteW, APPBARDATA};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow,
    DestroyMenu, DestroyWindow, DispatchMessageW, DrawIconEx, MessageBoxW, IDYES, MB_ICONQUESTION,
    MB_YESNO, HICON, FindWindowW, GetClientRect,
    GetCursorPos, GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowRect, IsIconic,
    IsWindow, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterShellHookWindow, RegisterWindowMessageW, SetCursor, SetForegroundWindow, SetTimer, SetWindowPos,
    ShowWindow, ShowWindowAsync, TrackPopupMenu, TranslateMessage, DI_NORMAL, HWND_BOTTOM,
    HWND_TOPMOST, CS_DBLCLKS, IDC_ARROW, IDC_SIZENS, MF_SEPARATOR, MF_STRING, MSG, SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE,
    SC_RESTORE, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_RESTORE,
    SW_SHOWNOACTIVATE, SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ENDSESSION,
    WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_NULL, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSCOMMAND, WM_TIMER, WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::start_menu::{self, Choice};
use crate::tasks::{self, Task};
use crate::theme;
use crate::tray::{self, Mouse, Picture};
use crate::settings::{self, Style, MAX_ROWS};
use crate::util::{from_wide, is_windows_11, press_keys, wide};
use crate::frames;
use crate::dock;
use crate::native_bar;

const CLASS_NAME: &str = "SnazzyShell.Taskbar";
const WM_APPBAR: u32 = WM_APP + 1;
/// Posted by the settings window after the user confirmed a change.
const WM_SETTINGS_CHANGED: u32 = WM_APP + 2;
const TICK_TIMER: usize = 1;
const SETTLE_TIMER: usize = 7;

const ABM_NEW: u32 = 0;
const ABM_REMOVE: u32 = 1;
const ABM_QUERYPOS: u32 = 2;
const ABM_SETPOS: u32 = 3;
const ABE_BOTTOM: u32 = 3;
const ABE_TOP: u32 = 1;
/// Height of the bar in the Dock style, where it runs along the top.
const TOP_HEIGHT: i32 = 24;
const TOP_CLOCK_WIDTH: i32 = 122;
const TOP_TRAY_STEP: i32 = 22;
const ABN_POSCHANGED: usize = 1;
const ABN_FULLSCREENAPP: usize = 2;
const MA_NOACTIVATE: LRESULT = 3;
const TIME_NOSECONDS: u32 = 2;

// Sizes in pixels at 100% scaling; `App::px` scales them to the screen.
const ROW_HEIGHT: i32 = 22;
const ROW_GAP: i32 = 3;
const START_WIDTH: i32 = 54;
const CLOCK_WIDTH: i32 = 58;
const TRAY_STEP: i32 = 18;
const DESKTOP_WIDTH: i32 = 10;
/// Quick Launch: the width of one shortcut and of the grip before a strip.
const QUICK_STEP: i32 = 22;
const GRIP_ROOM: i32 = 9;
/// The strip along the top edge that is dragged to make the bar taller.
const RESIZE_ZONE: i32 = 3;
const TASK_MAX_WIDTH: i32 = 160;
const TASK_MIN_WIDTH: i32 = 24;
const TASK_GAP: i32 = 3;
const ICON_SIZE: i32 = 16;

const TASK_RESTORE: usize = 1;
const TASK_MINIMIZE: usize = 2;
const TASK_MAXIMIZE: usize = 3;
const TASK_CLOSE: usize = 4;
const BAR_EXIT: usize = 1;
const BAR_SETTINGS: usize = 2;
/// The native taskbar's own command for showing the desktop and back.
pub(crate) const TOGGLE_DESKTOP: WPARAM = 407;
const VK_LWIN: u16 = 0x5B;
const VK_N: u16 = 0x4E;

struct App {
    hwnd: HWND,
    dpi: i32,
    font: HFONT,
    font_bold: HFONT,
    checker: HBRUSH,
    /// True in the Dock style: the bar is a slim strip along the top, and the
    /// windows are on the dock instead.
    top: bool,
    /// The program the window in front belongs to, for the bar at the top.
    app_name: String,
    /// Rows of window buttons; the bar grows by one row at a time.
    rows: i32,
    /// True while the top edge is being dragged.
    resizing: bool,
    /// The strip of screen that is reserved for the bar right now.
    docked: (i32, i32, i32, i32),
    tasks: Vec<Task>,
    /// Quick Launch shortcuts with their icons; empty in the 95 style.
    quick: Vec<(std::path::PathBuf, HICON)>,
    /// The application window the user is working in; never the bar itself.
    active: HWND,
    clock: String,
    start_open: bool,
    start_closed: Instant,
    shell_hook_msg: u32,
    taskbar_created_msg: u32,
}

struct Layout {
    start: RECT,
    /// The grips before Quick Launch and before the window buttons.
    grips: Vec<RECT>,
    quick: Vec<RECT>,
    tasks: Vec<RECT>,
    /// The sunken area that holds the tray icons and the clock.
    well: RECT,
    icons: Vec<RECT>,
    clock: RECT,
    /// The sliver at the far right that shows the desktop.
    desktop: RECT,
}

enum Hit {
    Resize,
    Start,
    Quick(usize),
    Task(HWND),
    Tray(usize),
    Clock,
    Desktop,
    Nothing,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Run `f` on the bar's state. Returns None before the state exists or while
/// it is already in use further up the call stack. Never call anything inside
/// `f` that can run a message loop or send a message to another window.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

fn contains(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

impl App {
    fn px(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }

    /// Thickness of one bevel line.
    fn line(&self) -> i32 {
        ((self.dpi + 48) / 96).max(1)
    }

    fn bar_height(&self) -> i32 {
        if self.top {
            return self.px(TOP_HEIGHT);
        }
        self.px(6) + self.rows * self.px(ROW_HEIGHT) + (self.rows - 1) * self.px(ROW_GAP)
    }

    /// The bar along the top: the logo, then room for the name of the
    /// program in front, and the tray icons and clock at the right.
    fn layout_top(&self, client: &RECT) -> Layout {
        let start = RECT { left: self.px(6), top: 0, right: self.px(6 + 30), bottom: client.bottom };
        let desktop = RECT { left: client.right, top: 0, right: client.right, bottom: client.bottom };
        let shown = tray::count() as i32;
        let right = client.right - self.px(8);
        let clock = RECT { left: right - self.px(TOP_CLOCK_WIDTH), top: 0, right, bottom: client.bottom };
        let well = RECT { left: clock.left - self.px(6) - shown * self.px(TOP_TRAY_STEP), ..clock };
        let icon = self.px(ICON_SIZE);
        let icon_top = (client.bottom - icon) / 2;
        let icons = (0..shown)
            .map(|i| {
                let left = well.left + i * self.px(TOP_TRAY_STEP) + (self.px(TOP_TRAY_STEP) - icon) / 2;
                RECT { left, top: icon_top, right: left + icon, bottom: icon_top + icon }
            })
            .collect();
        Layout { start, grips: Vec::new(), quick: Vec::new(), tasks: Vec::new(), well, icons, clock, desktop }
    }

    fn layout(&self, client: &RECT) -> Layout {
        if self.top {
            return self.layout_top(client);
        }
        let top = self.px(4);
        let bottom = client.bottom - self.px(2);
        let row = self.px(ROW_HEIGHT);
        let start = RECT { left: self.px(2), top, right: self.px(2 + START_WIDTH), bottom: top + row };

        // From the right: show desktop, then the well with clock and icons.
        // The sliver reaches the very corner of the screen.
        let desktop = RECT {
            left: client.right - self.px(DESKTOP_WIDTH),
            top: 0,
            right: client.right,
            bottom: client.bottom,
        };
        let shown = tray::count() as i32;
        let well_right = desktop.left - self.px(2);
        let well = RECT {
            left: well_right - self.px(4) - shown * self.px(TRAY_STEP) - self.px(CLOCK_WIDTH),
            top,
            right: well_right,
            bottom,
        };
        let clock = RECT { left: well.right - self.px(CLOCK_WIDTH), ..well };
        let icon = self.px(ICON_SIZE);
        let icon_top = top + (row - icon) / 2;
        let icons = (0..shown)
            .map(|i| {
                let left = well.left + self.px(4) + i * self.px(TRAY_STEP);
                RECT { left, top: icon_top, right: left + icon, bottom: icon_top + icon }
            })
            .collect();

        // Quick Launch: a grip, the shortcuts, and a second grip.
        let mut first = start.right + self.px(4);
        let mut grips = Vec::new();
        let mut quick = Vec::new();
        if !self.quick.is_empty() {
            let grip = |left: i32| RECT { left: left + self.px(2), top: top + self.px(1), right: left + self.px(5), bottom: top + row - self.px(1) };
            grips.push(grip(first));
            first += self.px(GRIP_ROOM);
            for _ in &self.quick {
                quick.push(RECT { left: first, top, right: first + self.px(QUICK_STEP), bottom: top + row });
                first += self.px(QUICK_STEP);
            }
            grips.push(grip(first));
            first += self.px(GRIP_ROOM);
        }

        // Window buttons fill the rows between there and the well.
        let room = well.left - self.px(4) - first;
        let gap = self.px(TASK_GAP);
        let count = self.tasks.len() as i32;
        let per_row = ((count + self.rows - 1) / self.rows).max(1);
        let width = ((room - gap * (per_row - 1)) / per_row)
            .clamp(self.px(TASK_MIN_WIDTH), self.px(TASK_MAX_WIDTH));
        let tasks = (0..count)
            .map(|i| {
                let left = first + (i % per_row) * (width + gap);
                let top = top + (i / per_row) * self.px(ROW_HEIGHT + ROW_GAP);
                RECT { left, top, right: left + width, bottom: top + row }
            })
            .collect();
        Layout { start, grips, quick, tasks, well, icons, clock, desktop }
    }

    fn hit(&self, client: &RECT, x: i32, y: i32) -> Hit {
        if !self.top && y < self.px(RESIZE_ZONE) {
            return Hit::Resize;
        }
        let layout = self.layout(client);
        if contains(&layout.desktop, x, y) {
            return Hit::Desktop;
        }
        if contains(&layout.start, x, y) {
            return Hit::Start;
        }
        if let Some(index) = layout.icons.iter().position(|r| contains(r, x, y)) {
            return Hit::Tray(index);
        }
        if let Some(index) = layout.quick.iter().position(|r| contains(r, x, y)) {
            return Hit::Quick(index);
        }
        if contains(&layout.clock, x, y) {
            return Hit::Clock;
        }
        for (rect, task) in layout.tasks.iter().zip(&self.tasks) {
            if contains(rect, x, y) {
                return Hit::Task(task.hwnd);
            }
        }
        Hit::Nothing
    }

    unsafe fn make_fonts(&mut self) {
        if !self.font.is_null() {
            DeleteObject(self.font);
            DeleteObject(self.font_bold);
        }
        // The original bitmap font only exists for 100% scaling. The bar
        // at the top uses a modern face, smoothed.
        let face = wide(if self.top {
            "Segoe UI"
        } else if self.dpi == 96 {
            "MS Sans Serif"
        } else {
            "Microsoft Sans Serif"
        });
        let (points, quality) = if self.top { (9, 5) } else { (8, 3) };
        let height = -((points * self.dpi + 36) / 72);
        let make = |weight: i32| {
            // Default character set; in the retro styles no anti-aliasing:
            // crisp like the original.
            CreateFontW(height, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, quality, 0, face.as_ptr())
        };
        self.font = make(400);
        self.font_bold = make(700);
    }

    /// The bar along the top of the screen, in the Dock style.
    unsafe fn draw_top(&self, hdc: HDC, client: &RECT) {
        let line = self.line();
        let layout = self.layout(client);
        theme::fill(hdc, client, theme::rgb(238, 238, 241));
        theme::fill(hdc, &RECT { top: client.bottom - line, ..*client }, theme::rgb(168, 168, 176));
        SetBkMode(hdc, TRANSPARENT as _);
        SetTextColor(hdc, theme::rgb(20, 20, 24));
        if self.start_open {
            // A soft pill behind the logo while its menu is open.
            let pill = windows_sys::Win32::Graphics::Gdi::CreateSolidBrush(theme::rgb(204, 208, 222));
            let old_brush = SelectObject(hdc, pill);
            let old_pen = SelectObject(hdc, windows_sys::Win32::Graphics::Gdi::GetStockObject(windows_sys::Win32::Graphics::Gdi::NULL_PEN));
            windows_sys::Win32::Graphics::Gdi::RoundRect(hdc, layout.start.left, self.px(2), layout.start.right, client.bottom - self.px(2), self.px(10), self.px(10));
            SelectObject(hdc, old_pen);
            SelectObject(hdc, old_brush);
            DeleteObject(pill);
        }
        let size = self.px(17);
        theme::pear(hdc, (layout.start.left + layout.start.right - size) / 2, (client.bottom - size) / 2 - self.px(1), size, theme::rgb(20, 20, 24));

        // The program in front, and the title of its window.
        let format = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        let mut text = RECT { left: layout.start.right + self.px(8), top: 0, right: layout.well.left - self.px(16), bottom: client.bottom - line };
        SelectObject(hdc, self.font_bold);
        let name = wide(&self.app_name);
        let mut measure = text;
        DrawTextW(hdc, name.as_ptr(), -1, &mut measure, format | windows_sys::Win32::Graphics::Gdi::DT_CALCRECT);
        DrawTextW(hdc, name.as_ptr(), -1, &mut text, format);
        text.left = (measure.right + self.px(14)).min(text.right);
        // A window that is named after its program is not named twice.
        let named = |title: &str| {
            let (title, name) = (title.trim().to_lowercase(), self.app_name.to_lowercase());
            title == name || title.replace(' ', "") == name
        };
        if let Some(task) = self.tasks.iter().find(|task| task.hwnd == self.active && !named(&task.title)) {
            SelectObject(hdc, self.font);
            SetTextColor(hdc, theme::rgb(84, 84, 92));
            DrawTextW(hdc, wide(&task.title).as_ptr(), -1, &mut text, format);
            SetTextColor(hdc, theme::rgb(20, 20, 24));
        }

        let icon = self.px(ICON_SIZE);
        for (rect, picture) in layout.icons.iter().zip(tray::pictures()) {
            match picture {
                Picture::Icon(image) => {
                    DrawIconEx(hdc, rect.left, rect.top, image, icon, icon, 0, null_mut(), DI_NORMAL);
                }
                Picture::Network => self.draw_network(hdc, rect),
            }
        }
        SelectObject(hdc, self.font);
        let mut text = RECT { bottom: client.bottom - line, ..layout.clock };
        let clock = wide(&self.clock);
        DrawTextW(hdc, clock.as_ptr(), -1, &mut text, windows_sys::Win32::Graphics::Gdi::DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }

    unsafe fn draw(&self, hdc: HDC, client: &RECT) {
        if self.top {
            return self.draw_top(hdc, client);
        }
        let line = self.line();
        let layout = self.layout(client);
        theme::fill(hdc, client, theme::FACE);
        let edge = RECT { left: 0, top: line, right: client.right, bottom: line * 2 };
        theme::fill(hdc, &edge, theme::HIGHLIGHT);
        SetBkMode(hdc, TRANSPARENT as _);
        SetTextColor(hdc, theme::TEXT);

        // Start button.
        let nudge = if self.start_open { line } else { 0 };
        if self.start_open {
            theme::sunken(hdc, &layout.start, line);
        } else {
            theme::raised(hdc, &layout.start, line);
        }
        let icon = self.px(ICON_SIZE);
        let logo_left = layout.start.left + self.px(4) + nudge;
        let logo_top = (layout.start.top + layout.start.bottom - icon) / 2 + nudge;
        theme::logo(hdc, logo_left, logo_top, self.px(15));
        let mut text = RECT {
            left: logo_left + icon + self.px(3),
            top: layout.start.top + nudge,
            right: layout.start.right - self.px(2),
            bottom: layout.start.bottom + nudge,
        };
        SelectObject(hdc, self.font_bold);
        let label = wide("Start");
        DrawTextW(hdc, label.as_ptr(), -1, &mut text, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);

        // Quick Launch.
        for grip in &layout.grips {
            theme::well(hdc, grip, line);
            theme::fill(hdc, &RECT { left: grip.left, top: grip.top, right: grip.right - line, bottom: grip.bottom - line }, theme::HIGHLIGHT);
            theme::fill(hdc, &RECT { left: grip.left + line, top: grip.top + line, right: grip.right - line, bottom: grip.bottom - line }, theme::FACE);
        }
        for (rect, (_, image)) in layout.quick.iter().zip(&self.quick) {
            let left = (rect.left + rect.right - icon) / 2;
            let icon_top = (rect.top + rect.bottom - icon) / 2;
            DrawIconEx(hdc, left, icon_top, *image, icon, icon, 0, null_mut(), DI_NORMAL);
        }

        // Tray icons and clock, in one well.
        theme::well(hdc, &layout.well, line);
        for (rect, picture) in layout.icons.iter().zip(tray::pictures()) {
            match picture {
                Picture::Icon(image) => {
                    DrawIconEx(hdc, rect.left, rect.top, image, icon, icon, 0, null_mut(), DI_NORMAL);
                }
                Picture::Network => self.draw_network(hdc, rect),
            }
        }
        // Show desktop: a narrow button in the corner.
        let sliver = RECT {
            left: layout.desktop.left + line,
            top: layout.start.top,
            right: layout.desktop.right - line,
            bottom: layout.well.bottom,
        };
        theme::raised(hdc, &sliver, line);
        SelectObject(hdc, self.font);
        let mut text = layout.clock;
        let clock = wide(&self.clock);
        DrawTextW(hdc, clock.as_ptr(), -1, &mut text, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);

        // One button per window.
        for (rect, task) in layout.tasks.iter().zip(&self.tasks) {
            let active = task.hwnd == self.active;
            let nudge = if active { line } else { 0 };
            if active {
                theme::sunken(hdc, rect, line);
                // The pattern brush paints its two colours from these.
                SetTextColor(hdc, theme::FACE);
                SetBkColor(hdc, theme::HIGHLIGHT);
                FillRect(hdc, &theme::inset(rect, line * 2), self.checker);
                SetTextColor(hdc, theme::TEXT);
            } else {
                theme::raised(hdc, rect, line);
            }
            let icon_left = rect.left + self.px(4) + nudge;
            let icon_top = (rect.top + rect.bottom - icon) / 2 + nudge;
            DrawIconEx(hdc, icon_left, icon_top, task.icon, icon, icon, 0, null_mut(), DI_NORMAL);
            let mut text = RECT {
                left: icon_left + icon + self.px(3),
                top: rect.top + nudge,
                right: rect.right - self.px(4),
                bottom: rect.bottom + nudge,
            };
            if text.right > text.left {
                SelectObject(hdc, if active { self.font_bold } else { self.font });
                let title = wide(&task.title);
                let format = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
                DrawTextW(hdc, title.as_ptr(), -1, &mut text, format);
            }
        }
    }

    /// A wireless symbol: a dot with three arcs above it.
    unsafe fn draw_network(&self, hdc: HDC, rect: &RECT) {
        let unit = (rect.right - rect.left) / 4;
        let (cx, cy) = ((rect.left + rect.right) / 2, rect.bottom - self.line() * 2);
        let pen = CreatePen(PS_SOLID as _, (self.line() * 2).max(2), theme::DARK);
        let old_pen = SelectObject(hdc, pen);
        for radius in [unit, unit * 2, unit * 3] {
            // Counter-clockwise from upper right to upper left: the top quarter.
            Arc(hdc, cx - radius, cy - radius, cx + radius, cy + radius, cx + radius, cy - radius, cx - radius, cy - radius);
        }
        SelectObject(hdc, old_pen);
        DeleteObject(pen);
        let dot = RECT { left: cx - self.line(), top: cy - self.line(), right: cx + self.line(), bottom: cy + self.line() };
        theme::fill(hdc, &dot, theme::DARK);
    }
}

/// The time, and with `dated` the day in front of it: "Fri 11 Dec  13:07".
fn clock_text(dated: bool) -> String {
    let mut buf = [0u16; 32];
    let len = unsafe {
        GetTimeFormatEx(null(), TIME_NOSECONDS, null(), null(), buf.as_mut_ptr(), buf.len() as i32)
    };
    // The length counts the closing NUL.
    let time = from_wide(&buf, (len - 1).max(0) as usize);
    if !dated {
        return time;
    }
    let mut day = [0u16; 32];
    let len = unsafe {
        windows_sys::Win32::Globalization::GetDateFormatEx(
            null(),
            0,
            null(),
            wide("ddd d MMM").as_ptr(),
            day.as_mut_ptr(),
            day.len() as i32,
            null(),
        )
    };
    format!("{}   {}", from_wide(&day, (len - 1).max(0) as usize), time)
}

/// The name of the program a window belongs to, from its file name.
unsafe fn program_name(window: HWND) -> String {
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW};
    let mut process = 0u32;
    windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(window, &mut process);
    let handle = OpenProcess(0x1000, 0, process);
    if handle.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    let found = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
    windows_sys::Win32::Foundation::CloseHandle(handle);
    if found == 0 {
        return String::new();
    }
    let path = from_wide(&buf, len as usize);
    let stem = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut letters = stem.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

fn appbar_data(hwnd: HWND) -> APPBARDATA {
    let mut data: APPBARDATA = unsafe { zeroed() };
    data.cbSize = size_of::<APPBARDATA>() as u32;
    data.hWnd = hwnd;
    data
}

unsafe fn register_appbar(hwnd: HWND) {
    let mut data = appbar_data(hwnd);
    data.uCallbackMessage = WM_APPBAR;
    native_bar::appbar_message(ABM_NEW, &mut data);
}

/// Reserve a strip of the primary screen and move the bar onto it: at the
/// bottom, or along the top in the Dock style.
unsafe fn dock(hwnd: HWND) {
    let Some((height, top)) = with_app(|app| (app.bar_height(), app.top)) else { return };
    let (width, bottom) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let mut data = appbar_data(hwnd);
    if top {
        data.uEdge = ABE_TOP;
        data.rc = RECT { left: 0, top: 0, right: width, bottom: height };
        native_bar::appbar_message(ABM_QUERYPOS, &mut data);
        data.rc.bottom = data.rc.top + height;
    } else {
        data.uEdge = ABE_BOTTOM;
        data.rc = RECT { left: 0, top: bottom - height, right: width, bottom };
        native_bar::appbar_message(ABM_QUERYPOS, &mut data);
        data.rc.top = data.rc.bottom - height;
    }
    let rc = data.rc;
    // Reserving a strip makes Windows report a position change, which leads
    // back here: stop when the strip is already the one we have.
    let strip = (rc.left, rc.top, rc.right, rc.bottom);
    if with_app(|app| std::mem::replace(&mut app.docked, strip) == strip) != Some(false) {
        return;
    }
    native_bar::appbar_message(ABM_SETPOS, &mut data);
    SetWindowPos(hwnd, HWND_TOPMOST, rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top, SWP_NOACTIVATE);
    InvalidateRect(hwnd, null(), 0);
}

/// Bring the list of buttons in line with the open windows. Buttons keep
/// their place; new windows are added at the end. Returns true on any change.
unsafe fn refresh(hwnd: HWND) -> bool {
    let found = tasks::enumerate(hwnd);
    let Some(known) = with_app(|app| {
        app.tasks.iter().map(|t| (t.hwnd, t.title.clone())).collect::<Vec<_>>()
    }) else {
        return false;
    };
    // Icons are asked for outside `with_app`: the question is a message to
    // another window, and messages for the bar can arrive while it waits.
    let mut fresh_icons = Vec::new();
    for (window, title) in &found {
        let unchanged = known.iter().any(|(w, t)| w == window && t == title);
        if !unchanged {
            fresh_icons.push((*window, tasks::icon_for(*window)));
        }
    }
    let foreground = GetForegroundWindow();
    let top = with_app(|app| app.top).unwrap_or(false);
    let clock = clock_text(top);
    let program = if top { program_name(foreground) } else { String::new() };
    let changed = with_app(|app| {
        let mut changed = !fresh_icons.is_empty();
        let before = app.tasks.len();
        app.tasks.retain(|t| found.iter().any(|(w, _)| *w == t.hwnd));
        changed |= app.tasks.len() != before;
        for (window, title) in found {
            let icon = fresh_icons.iter().find(|(w, _)| *w == window).map(|(_, icon)| *icon);
            match app.tasks.iter_mut().find(|t| t.hwnd == window) {
                Some(task) => {
                    task.title = title;
                    if let Some(icon) = icon {
                        task.icon = icon;
                    }
                }
                None => app.tasks.push(Task { hwnd: window, title, icon: icon.unwrap_or(null_mut()) }),
            }
        }
        if foreground != app.hwnd && foreground != dock::window() && (foreground != app.active || (top && app.app_name.is_empty())) {
            app.active = foreground;
            // A window that is no task, the desktop for one, shows no name
            // of its own.
            app.app_name = if app.tasks.iter().any(|task| task.hwnd == foreground) && !program.is_empty() {
                program.clone()
            } else {
                "Desktop".to_owned()
            };
            changed = true;
        }
        if clock != app.clock {
            app.clock = clock;
            changed = true;
        }
        changed
    })
    .unwrap_or(false);
    if top {
        let list = with_app(|app| (app.tasks.iter().map(|t| (t.hwnd, t.title.clone())).collect::<Vec<_>>(), app.active));
        if let Some((windows, active)) = list {
            dock::update(&windows, active);
        }
    }
    changed
}

unsafe fn refresh_and_repaint(hwnd: HWND) {
    if refresh(hwnd) {
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    // Draw off-screen first, so the bar never flickers.
    let buffer_dc = CreateCompatibleDC(hdc);
    let bitmap = CreateCompatibleBitmap(hdc, client.right, client.bottom);
    let old = SelectObject(buffer_dc, bitmap);
    let icons = with_app(|app| {
        app.draw(buffer_dc, &client);
        app.layout(&client).icons
    });
    // Programs may ask where their tray icon is on the screen.
    if let Some(mut icons) = icons {
        let mut window: RECT = zeroed();
        GetWindowRect(hwnd, &mut window);
        for r in &mut icons {
            *r = RECT {
                left: r.left + window.left,
                top: r.top + window.top,
                right: r.right + window.left,
                bottom: r.bottom + window.top,
            };
        }
        tray::set_places(&icons);
    }
    BitBlt(hdc, 0, 0, client.right, client.bottom, buffer_dc, 0, 0, SRCCOPY);
    SelectObject(buffer_dc, old);
    DeleteObject(bitmap);
    DeleteDC(buffer_dc);
    EndPaint(hwnd, &ps);
}

pub(crate) unsafe fn open(target: &str, parameters: Option<&str>) {
    let parameters = parameters.map(wide);
    ShellExecuteW(
        null_mut(),
        wide("open").as_ptr(),
        wide(target).as_ptr(),
        parameters.as_ref().map_or(null(), |p| p.as_ptr()),
        null(),
        SW_SHOWNORMAL,
    );
}

/// Fill the Quick Launch strip from the folder Windows keeps for it, or
/// empty it when the style has none.
unsafe fn load_quick_launch(hwnd: HWND) {
    let mut quick = Vec::new();
    if settings::get().style == Style::Classic98 {
        if let Some(base) = std::env::var_os("APPDATA") {
            let folder = std::path::Path::new(&base).join(r"Microsoft\Internet Explorer\Quick Launch");
            let mut shortcuts: Vec<_> = std::fs::read_dir(folder)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
                .collect();
            shortcuts.sort();
            // Loading an icon can take a while and must not hold our state.
            for path in shortcuts.into_iter().take(12) {
                let icon = start_menu::file_icon(&path);
                quick.push((path, icon));
            }
        }
    }
    with_app(|app| app.quick = quick);
    InvalidateRect(hwnd, null(), 0);
}

/// Put the bar where the style wants it, and start or stop the dock.
unsafe fn apply_style(hwnd: HWND) {
    let top = settings::get().style == Style::Dock;
    let moved = with_app(|app| {
        if app.top == top {
            return false;
        }
        app.top = top;
        app.make_fonts();
        app.docked = (0, 0, 0, 0);
        app.clock = clock_text(top);
        app.app_name.clear();
        true
    });
    if moved == Some(true) {
        dock(hwnd);
    }
    glass(hwnd, top);
    if top {
        dock::start();
        refresh(hwnd);
    } else {
        dock::stop();
    }
    InvalidateRect(hwnd, null(), 0);
}

/// Make the bar a little see-through, as the Dock style has it, or solid.
unsafe fn glass(hwnd: HWND, on: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, SetLayeredWindowAttributes, SetWindowLongPtrW};
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_LAYERED: isize = 0x0008_0000;
    let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    if on {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED);
        SetLayeredWindowAttributes(hwnd, 0, 222, 2);
    } else if style & WS_EX_LAYERED != 0 {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style & !WS_EX_LAYERED);
    }
}

/// Switch the retro title bars on or off as the settings say. They are
/// restarted on every change, which also picks up a new style.
fn apply_title_bars() {
    let settings = settings::get();
    frames::stop();
    if settings.title_bars {
        frames::start(settings.style);
    }
}

unsafe fn show_start_menu(hwnd: HWND) {
    // The click that dismisses the menu lands on the Start button again;
    // it must close the menu, not reopen it.
    let just_closed =
        with_app(|app| app.start_closed.elapsed() < Duration::from_millis(250)).unwrap_or(true);
    if just_closed {
        return;
    }
    let Some((corner, previous, dpi, top)) = with_app(|app| {
        app.start_open = true;
        (app.px(if app.top { 6 } else { 2 }), app.active, app.dpi, app.top)
    }) else {
        return;
    };
    InvalidateRect(hwnd, null(), 0);
    UpdateWindow(hwnd);
    let mut bar: RECT = zeroed();
    GetWindowRect(hwnd, &mut bar);
    let at = POINT { x: bar.left + corner, y: if top { bar.bottom } else { bar.top } };
    let choice = start_menu::show(hwnd, at, dpi, top);
    with_app(|app| {
        app.start_open = false;
        app.start_closed = Instant::now();
    });
    InvalidateRect(hwnd, null(), 0);
    match choice {
        Choice::Launch(path) => open(&path.to_string_lossy(), None),
        Choice::Open(target, parameters) => open(target, parameters),
        Choice::Keys(keys) => press_keys(keys),
        // Closing the desktop is how Windows is asked for its shut down dialog.
        Choice::ShutDown => {
            PostMessageW(FindWindowW(wide("Progman").as_ptr(), null()), WM_CLOSE, 0, 0);
        }
        Choice::ShellSettings => settings::open(hwnd, WM_SETTINGS_CHANGED, dpi),
        Choice::Files => {
            if let Ok(program) = std::env::current_exe() {
                open(&program.to_string_lossy(), Some("--files"));
            }
        }
        Choice::Game(name) => {
            if let Ok(program) = std::env::current_exe() {
                open(&program.to_string_lossy(), Some(&format!("--game {name}")));
            }
        }
        Choice::LogOff => {
            let answer = MessageBoxW(
                hwnd,
                wide("Are you sure you want to log off?").as_ptr(),
                wide("Log Off Windows").as_ptr(),
                MB_YESNO | MB_ICONQUESTION,
            );
            if answer == IDYES {
                ExitWindowsEx(EWX_LOGOFF, 0);
            }
        }
        Choice::Exit => {
            DestroyWindow(hwnd);
        }
        Choice::About => {
            let text = "SnazzyShell\n\nA desktop shell for Windows with a choice of looks:\nClassic 95, Classic 98 and Dock.\n\nOpen source. Not affiliated with Microsoft or Apple.";
            // With SnazzyShell's own icon, resource number 1 of the exe.
            use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxIndirectW, MSGBOXPARAMSW};
            let (text, title) = (wide(text), wide("About SnazzyShell"));
            let mut params: MSGBOXPARAMSW = zeroed();
            params.cbSize = size_of::<MSGBOXPARAMSW>() as u32;
            params.hwndOwner = hwnd;
            params.hInstance = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null());
            params.lpszText = text.as_ptr();
            params.lpszCaption = title.as_ptr();
            params.dwStyle = 0x80;
            params.lpszIcon = 1 as _;
            MessageBoxIndirectW(&params);
        }
        Choice::Lock => {
            windows_sys::Win32::System::Shutdown::LockWorkStation();
        }
        Choice::Nothing => {
            // Opening the menu took the focus; hand it back.
            if IsWindow(previous) != 0 {
                SetForegroundWindow(previous);
            }
        }
    }
}

/// A click on a window's button: bring it forward, or minimise it when it is
/// already the window in front.
pub(crate) unsafe fn toggle_task(target: HWND) {
    if GetForegroundWindow() == target && IsIconic(target) == 0 {
        PostMessageW(target, WM_SYSCOMMAND, SC_MINIMIZE as WPARAM, 0);
        return;
    }
    if IsIconic(target) != 0 {
        ShowWindowAsync(target, SW_RESTORE);
    }
    SetForegroundWindow(target);
}

/// Show a small popup menu at the mouse pointer and return the picked id.
/// It opens upwards, or downwards from the bar at the top.
unsafe fn popup(hwnd: HWND, entries: &[(usize, &str)]) -> usize {
    let down = hwnd != dock::window() && with_app(|app| app.top).unwrap_or(false);
    let menu = CreatePopupMenu();
    for &(id, label) in entries {
        if id == 0 {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        } else {
            AppendMenuW(menu, MF_STRING, id, wide(label).as_ptr());
        }
    }
    let mut at: POINT = zeroed();
    GetCursorPos(&mut at);
    SetForegroundWindow(hwnd);
    let flags = TPM_LEFTALIGN | if down { 0 } else { TPM_BOTTOMALIGN } | TPM_RETURNCMD | TPM_NONOTIFY;
    let picked = TrackPopupMenu(menu, flags, at.x, at.y, 0, hwnd, null()) as usize;
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
    picked
}

/// The menu of a window's button: restore, minimise, maximise or close it.
/// `owner` is the bar or the dock, whichever was clicked.
pub(crate) unsafe fn task_menu(owner: HWND, target: HWND) {
    let entries = [
        (TASK_RESTORE, "&Restore"),
        (TASK_MINIMIZE, "Mi&nimize"),
        (TASK_MAXIMIZE, "Ma&ximize"),
        (0, ""),
        (TASK_CLOSE, "&Close"),
    ];
    let command = match popup(owner, &entries) {
        TASK_RESTORE => SC_RESTORE,
        TASK_MINIMIZE => SC_MINIMIZE,
        TASK_MAXIMIZE => SC_MAXIMIZE,
        TASK_CLOSE => SC_CLOSE,
        _ => return,
    };
    PostMessageW(target, WM_SYSCOMMAND, command as WPARAM, 0);
}

/// The bar's own menu: settings and exit. Also shown by the dock.
pub(crate) unsafe fn bar_menu(owner: HWND) {
    let Some(hwnd) = with_app(|app| app.hwnd) else { return };
    let entries = [(BAR_SETTINGS, "&Settings..."), (0, ""), (BAR_EXIT, "E&xit SnazzyShell")];
    match popup(owner, &entries) {
        BAR_SETTINGS => {
            let dpi = with_app(|app| app.dpi).unwrap_or(96);
            settings::open(hwnd, WM_SETTINGS_CHANGED, dpi);
        }
        BAR_EXIT => {
            DestroyWindow(hwnd);
        }
        _ => {}
    }
}

unsafe fn context_menu(hwnd: HWND, hit: Hit) {
    match hit {
        Hit::Task(target) => task_menu(hwnd, target),
        _ => {
            let entries = [(BAR_SETTINGS, "&Settings..."), (0, ""), (BAR_EXIT, "E&xit SnazzyShell")];
            match popup(hwnd, &entries) {
                BAR_SETTINGS => {
                    let dpi = with_app(|app| app.dpi).unwrap_or(96);
                    settings::open(hwnd, WM_SETTINGS_CHANGED, dpi);
                }
                BAR_EXIT => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
        }
    }
}

unsafe fn hit_at(hwnd: HWND, lparam: LPARAM) -> Hit {
    let x = (lparam & 0xFFFF) as i16 as i32;
    let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    with_app(|app| app.hit(&client, x, y)).unwrap_or(Hit::Nothing)
}

/// True when the mouse pointer is on the strip that resizes the bar.
unsafe fn pointer_on_top_edge(hwnd: HWND) -> bool {
    let mut at: POINT = zeroed();
    GetCursorPos(&mut at);
    let mut bar: RECT = zeroed();
    GetWindowRect(hwnd, &mut bar);
    let zone = with_app(|app| app.px(RESIZE_ZONE)).unwrap_or(0);
    at.x >= bar.left && at.x < bar.right && at.y >= bar.top && at.y < bar.top + zone
}

/// While the top edge is dragged: fit as many rows as reach up to the pointer.
unsafe fn resize_to_pointer(hwnd: HWND) {
    let mut at: POINT = zeroed();
    GetCursorPos(&mut at);
    let mut bar: RECT = zeroed();
    GetWindowRect(hwnd, &mut bar);
    let wanted = bar.bottom - at.y;
    let changed = with_app(|app| {
        let step = app.px(ROW_HEIGHT + ROW_GAP);
        let rows = ((wanted - app.px(3) + step / 2) / step).clamp(1, MAX_ROWS);
        let changed = rows != app.rows;
        app.rows = rows;
        changed
    });
    if changed == Some(true) {
        dock(hwnd);
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        // Clicking the bar must not take the focus away from the application.
        WM_MOUSEACTIVATE => MA_NOACTIVATE,
        WM_TIMER if wparam == SETTLE_TIMER => {
            windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, SETTLE_TIMER);
            refresh_and_repaint(hwnd);
            0
        }
        WM_TIMER if wparam == TICK_TIMER => {
            native_bar::keep_hidden();
            let mut bar: RECT = zeroed();
            GetWindowRect(hwnd, &mut bar);
            if tray::tick(&bar) {
                InvalidateRect(hwnd, null(), 0);
            }
            refresh_and_repaint(hwnd);
            0
        }
        WM_SETCURSOR => {
            let resize = with_app(|app| app.resizing).unwrap_or(false) || pointer_on_top_edge(hwnd);
            SetCursor(LoadCursorW(null_mut(), if resize { IDC_SIZENS } else { IDC_ARROW }));
            1
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            match hit_at(hwnd, lparam) {
                Hit::Resize => {
                    with_app(|app| app.resizing = true);
                    SetCapture(hwnd);
                }
                Hit::Start => show_start_menu(hwnd),
                Hit::Task(target) => {
                    toggle_task(target);
                    refresh_and_repaint(hwnd);
                }
                Hit::Quick(index) => {
                    let path = with_app(|app| app.quick.get(index).map(|(path, _)| path.clone()));
                    if let Some(Some(path)) = path {
                        open(&path.to_string_lossy(), None);
                    }
                }
                Hit::Tray(index) => {
                    let double = msg == WM_LBUTTONDBLCLK;
                    tray::click(index, if double { Mouse::LeftDouble } else { Mouse::LeftDown });
                }
                // Windows 11 keeps the calendar in its notification panel.
                Hit::Clock => {
                    if is_windows_11() {
                        press_keys(&[VK_LWIN, VK_N]);
                    }
                }
                Hit::Desktop => {
                    PostMessageW(native_bar::tray(), WM_COMMAND, TOGGLE_DESKTOP, 0);
                }
                Hit::Nothing => {}
            }
            0
        }
        WM_MOUSEMOVE => {
            if with_app(|app| app.resizing) == Some(true) {
                resize_to_pointer(hwnd);
            }
            0
        }
        WM_LBUTTONUP => {
            if with_app(|app| app.resizing) == Some(true) {
                ReleaseCapture();
            } else if let Hit::Tray(index) = hit_at(hwnd, lparam) {
                tray::click(index, Mouse::LeftUp);
            }
            0
        }
        // The drag ended, by releasing the button or otherwise.
        WM_CAPTURECHANGED => {
            let rows = with_app(|app| std::mem::take(&mut app.resizing).then_some(app.rows));
            if let Some(Some(rows)) = rows {
                settings::update(|settings| settings.rows = rows);
            }
            0
        }
        WM_RBUTTONDOWN => {
            if let Hit::Tray(index) = hit_at(hwnd, lparam) {
                tray::click(index, Mouse::RightDown);
            }
            0
        }
        WM_RBUTTONUP => {
            match hit_at(hwnd, lparam) {
                Hit::Tray(index) => tray::click(index, Mouse::RightUp),
                hit => context_menu(hwnd, hit),
            }
            0
        }
        WM_APPBAR => {
            match wparam {
                ABN_POSCHANGED => dock(hwnd),
                // A full-screen application or game goes over the bar.
                ABN_FULLSCREENAPP => {
                    let place = if lparam != 0 { HWND_BOTTOM } else { HWND_TOPMOST };
                    SetWindowPos(hwnd, place, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                _ => {}
            }
            0
        }
        WM_SETTINGS_CHANGED => {
            let rows = settings::get().rows;
            if with_app(|app| std::mem::replace(&mut app.rows, rows) != rows) == Some(true) {
                dock(hwnd);
            }
            apply_style(hwnd);
            load_quick_launch(hwnd);
            apply_title_bars();
            0
        }
        WM_DPICHANGED => {
            with_app(|app| {
                app.dpi = ((wparam >> 16) & 0xFFFF) as i32;
                app.make_fonts();
            });
            dock(hwnd);
            dock::place();
            0
        }
        WM_DISPLAYCHANGE => {
            dock(hwnd);
            dock::place();
            0
        }
        // Logging off or shutting down: leave the native taskbar as it was.
        WM_ENDSESSION => {
            if wparam != 0 {
                native_bar::restore();
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TICK_TIMER);
            DeregisterShellHookWindow(hwnd);
            settings::close();
            dock::stop();
            frames::stop();
            tray::stop();
            native_bar::appbar_message(ABM_REMOVE, &mut appbar_data(hwnd));
            native_bar::restore();
            PostQuitMessage(0);
            0
        }
        _ => {
            let registered = with_app(|app| (app.shell_hook_msg, app.taskbar_created_msg));
            match registered {
                // A window was opened, closed, renamed or brought forward.
                Some((shell_hook, _)) if msg == shell_hook => {
                    refresh_and_repaint(hwnd);
                    // Which window is in front settles a moment after one
                    // closes: look once more then.
                    SetTimer(hwnd, SETTLE_TIMER, 120, None);
                    0
                }
                // Explorer restarted: its taskbar is back and our strip is gone.
                Some((_, taskbar_created)) if msg == taskbar_created => {
                    if tray::own_announcement() {
                        return 0;
                    }
                    with_app(|app| app.docked = (0, 0, 0, 0));
                    native_bar::hide();
                    register_appbar(hwnd);
                    dock(hwnd);
                    0
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }
    }
}

/// Ask the SnazzyShell that is running to close, which restores the native taskbar.
pub fn ask_running_instance_to_quit() {
    unsafe {
        let running = FindWindowW(wide(CLASS_NAME).as_ptr(), null());
        if !running.is_null() {
            PostMessageW(running, WM_CLOSE, 0, 0);
        }
    }
}

/// Create the bar and run until it is closed.
pub fn run() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(null());
        let class_name = wide(CLASS_NAME);
        let mut class: WNDCLASSEXW = zeroed();
        class.cbSize = size_of::<WNDCLASSEXW>() as u32;
        // The cursor is set in WM_SETCURSOR: it changes on the top edge.
        class.style = CS_DBLCLKS;
        class.lpfnWndProc = Some(wnd_proc);
        class.hInstance = instance;
        class.lpszClassName = class_name.as_ptr();
        RegisterClassExW(&class);

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            wide("SnazzyShell").as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return;
        }

        // An 8x8 one-bit checkerboard for the button of the window in front.
        let rows: [u16; 8] = [0x00AA, 0x0055, 0x00AA, 0x0055, 0x00AA, 0x0055, 0x00AA, 0x0055];
        let pattern = CreateBitmap(8, 8, 1, 1, rows.as_ptr() as *const _);
        let checker = CreatePatternBrush(pattern);
        DeleteObject(pattern);

        let mut app = App {
            hwnd,
            dpi: GetDpiForWindow(hwnd).max(96) as i32,
            top: settings::get().style == Style::Dock,
            app_name: String::new(),
            font: null_mut(),
            font_bold: null_mut(),
            checker,
            rows: settings::get().rows,
            resizing: false,
            docked: (0, 0, 0, 0),
            tasks: Vec::new(),
            quick: Vec::new(),
            active: null_mut(),
            clock: clock_text(settings::get().style == Style::Dock),
            start_open: false,
            start_closed: Instant::now(),
            shell_hook_msg: RegisterWindowMessageW(wide("SHELLHOOK").as_ptr()),
            taskbar_created_msg: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
        };
        app.make_fonts();
        APP.with(|cell| *cell.borrow_mut() = Some(app));

        load_quick_launch(hwnd);
        apply_title_bars();
        native_bar::hide();
        tray::start(hwnd);
        register_appbar(hwnd);
        dock(hwnd);
        RegisterShellHookWindow(hwnd);
        if settings::get().style == Style::Dock {
            glass(hwnd, true);
            dock::start();
        }
        refresh(hwnd);
        SetTimer(hwnd, TICK_TIMER, 1000, None);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if !settings::handles(&msg) {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
