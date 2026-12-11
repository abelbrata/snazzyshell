//! Retro title bars for the windows of other programs. Experimental.
//!
//! Two things are combined:
//!
//! - Windows 11 lets any program set the frame colours and corner shape of a
//!   window. Every application window gets square corners and a grey border.
//! - A window with a standard title bar also gets that bar painted over by
//!   two small windows of ours, owned by it so that they stay right above it:
//!   a click-through one over the title, so dragging, double-clicking and the
//!   system menu keep working as always, and one over the caption buttons
//!   that draws the retro buttons and handles the clicks itself.
//!
//! Windows that draw their own title bar (browsers, most modern apps) only
//! get the corners and the border.
//!
//! Owning a window of another program ties our message queue to that
//! program's. All of this therefore runs on a thread of its own: a program
//! that stops responding can stall the title bars, never the taskbar.

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
    CreateRoundRectRgn, SetPixelV, SetWindowRgn, DT_CENTER,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, GetMonitorInfoW, InvalidateRect,
    MonitorFromWindow, SelectObject, SetBkMode, SetTextColor, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HDC, HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{GetCurrentThreadId, WaitForSingleObject};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, DrawIconEx, EnumWindows,
    GetClientRect, GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowTextW, IsIconic,
    IsWindow, IsWindowVisible, IsZoomed, KillTimer, LoadCursorW, PeekMessageW, PostMessageW,
    PostThreadMessageW, RegisterClassExW, SetForegroundWindow, SetLayeredWindowAttributes,
    SetTimer, SetWindowPos, ShowWindow, TranslateMessage, CS_DBLCLKS, DI_NORMAL, GWL_EXSTYLE,
    GWL_STYLE, HICON, HWND_MESSAGE, GetTitleBarInfo, TITLEBARINFO, HWND_TOPMOST, WS_EX_TOPMOST, IDC_ARROW, LWA_ALPHA, MSG, PM_NOREMOVE, SC_CLOSE,
    SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOWNOACTIVATE,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_NCDESTROY,
    WM_NCLBUTTONDOWN, WM_PAINT, WM_QUIT, WM_RBUTTONUP, WM_SYSCOMMAND, WM_TIMER, WM_USER,
    WNDCLASSEXW, WS_CAPTION, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
};

use crate::settings::Style;
use crate::tasks;
use crate::theme;
use crate::util::{from_wide, wide};

const CLASS_NAME: &str = "SnazzyShell.Frame";
const SYNC_SOON: usize = 1;
const SYNC_REGULARLY: usize = 2;
const MA_NOACTIVATE: LRESULT = 3;
const HTCAPTION: WPARAM = 2;
/// Asks a window to show its system menu at a screen position.
const WM_POPUPSYSTEMMENU: u32 = 0x0313;

const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
const DWMWA_CAPTION_BUTTON_BOUNDS: u32 = 5;
const DWMWA_CLOAKED: u32 = 14;
const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWA_CAPTION_COLOR: u32 = 35;
const DWMWA_TEXT_COLOR: u32 = 36;
const DWM_DEFAULT_COLOR: u32 = 0xFFFF_FFFF;
const CORNERS_DEFAULT: u32 = 0;
const CORNERS_SQUARE: u32 = 1;
const CORNERS_ROUND: u32 = 2;

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;

// Sizes in pixels at 100% scaling.
const BUTTON_WIDTH: i32 = 16;
const BUTTON_HEIGHT: i32 = 14;
const MIN_CAPTION: i32 = 18;
const SYSTEM_BUTTON_WIDTH: i32 = 46;
// The round buttons of the Dock style, at the left end of the bar.
const LIGHT: i32 = 13;
const LIGHT_STEP: i32 = 20;
const LIGHTS_LEFT: i32 = 9;
const LIGHTS_WIDTH: i32 = 72;
/// How round Windows makes the corners of a window.
const WINDOW_CORNER: i32 = 7;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Minimize,
    Maximize,
    Close,
}

/// Where the title bar of a window is, and what it offers.
#[derive(Clone, Copy)]
struct Geometry {
    /// The whole title bar, in screen coordinates.
    strip: RECT,
    /// The x where the system's caption buttons begin.
    split: i32,
    dpi: i32,
    style: u32,
    zoomed: bool,
    /// An always-on-top window; ours must then be that as well.
    on_top: bool,
}

struct Frame {
    target: HWND,
    /// Click-through, over the title.
    caption: HWND,
    /// The one with our buttons: over the system's caption buttons, or at
    /// the left end of the bar in the Dock style.
    buttons: HWND,
    /// Dock style only, else null: over the system's caption buttons, which
    /// that style does not show. It behaves like an empty piece of title bar.
    cover: HWND,
    geometry: Geometry,
    title: String,
    icon: HICON,
    active: bool,
    pressed: Option<Button>,
}

struct State {
    style: Style,
    control: HWND,
    frames: Vec<Frame>,
    /// Every window whose corners and border were changed, to put them back.
    dressed: Vec<HWND>,
    fonts: HashMap<i32, HFONT>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// The thread that runs the title bars, while they are switched on.
static THREAD: Mutex<Option<(u32, JoinHandle<()>)>> = Mutex::new(None);

fn px(v: i32, dpi: i32) -> i32 {
    v * dpi / 96
}

fn same(a: &RECT, b: &RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

unsafe fn set_attribute(window: HWND, attribute: u32, value: u32) {
    DwmSetWindowAttribute(window, attribute, &value as *const u32 as *const _, size_of::<u32>() as u32);
}

unsafe fn rect_attribute(window: HWND, attribute: u32) -> Option<RECT> {
    let mut rect: RECT = zeroed();
    let result = DwmGetWindowAttribute(window, attribute, &mut rect as *mut RECT as *mut _, size_of::<RECT>() as u32);
    (result == 0).then_some(rect)
}

/// True for the windows of applications: the ones that get square corners.
unsafe fn is_application_window(window: HWND) -> bool {
    if IsWindowVisible(window) == 0 || IsIconic(window) != 0 {
        return false;
    }
    if GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 {
        return false;
    }
    let mut cloaked = 0u32;
    DwmGetWindowAttribute(window, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, size_of::<u32>() as u32);
    cloaked == 0
}

/// The title bar of a window, if it has a standard one.
unsafe fn geometry(window: HWND) -> Option<Geometry> {
    let style = GetWindowLongPtrW(window, GWL_STYLE) as u32;
    if style & WS_CAPTION != WS_CAPTION || !is_application_window(window) {
        return None;
    }
    let frame = rect_attribute(window, DWMWA_EXTENDED_FRAME_BOUNDS)?;
    let mut client = POINT { x: 0, y: 0 };
    ClientToScreen(window, &mut client);
    let dpi = (GetDpiForWindow(window) as i32).max(96);
    // A program that draws its own title bar starts its content at the top.
    if client.y - frame.top < px(MIN_CAPTION, dpi) {
        return None;
    }
    // A menu bar lies between the title bar and the content, and must stay
    // visible: ask Windows where the title bar itself ends.
    let mut bottom = client.y;
    let mut info: TITLEBARINFO = zeroed();
    info.cbSize = size_of::<TITLEBARINFO>() as u32;
    if GetTitleBarInfo(window, &mut info) != 0 {
        let end = info.rcTitleBar.bottom;
        if end > frame.top + px(MIN_CAPTION, dpi) / 2 && end < bottom {
            bottom = end;
        }
    }
    let zoomed = IsZoomed(window) != 0;
    let on_top = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
    let edge = if zoomed { 0 } else { 1 };
    let mut strip = RECT {
        left: frame.left + edge,
        top: frame.top + edge,
        right: frame.right - edge,
        bottom,
    };
    // A maximised window reaches past the edges of its screen.
    let mut monitor: MONITORINFO = zeroed();
    monitor.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut monitor) != 0 {
        strip.left = strip.left.max(monitor.rcMonitor.left);
        strip.top = strip.top.max(monitor.rcMonitor.top);
        strip.right = strip.right.min(monitor.rcMonitor.right);
    }
    let system_buttons = match rect_attribute(window, DWMWA_CAPTION_BUTTON_BOUNDS) {
        Some(bounds) if bounds.right > bounds.left => bounds.right - bounds.left,
        _ => {
            let count = if style & (WS_MINIMIZEBOX | WS_MAXIMIZEBOX) != 0 { 3 } else { 1 };
            count * px(SYSTEM_BUTTON_WIDTH, dpi)
        }
    };
    let split = (strip.right - system_buttons).max(strip.left);
    (strip.right > strip.left && strip.bottom > strip.top).then_some(Geometry { strip, split, dpi, style, zoomed, on_top })
}

unsafe fn title_of(window: HWND) -> String {
    let mut text = [0u16; 256];
    let len = GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32).max(0) as usize;
    from_wide(&text, len)
}

// ----------------------------------------------------------------- drawing

/// The colour of the title bar at a position from 0 (left) to `width`.
fn bar_color(style: Style, active: bool, at: i32, width: i32) -> COLORREF {
    let (from, to) = match (style, active) {
        (Style::Classic95, true) => ((0, 0, 128), (0, 0, 128)),
        (Style::Classic95, false) => ((128, 128, 128), (128, 128, 128)),
        (Style::Classic98, true) => ((0, 0, 128), (16, 132, 208)),
        (Style::Classic98, false) => ((128, 128, 128), (192, 192, 192)),
        (Style::Dock, true) => ((232, 232, 236), (232, 232, 236)),
        (Style::Dock, false) => ((244, 244, 246), (244, 244, 246)),
    };
    let blend = |a: i32, b: i32| (a + (b - a) * at / width.max(1)) as u32;
    theme::rgb(blend(from.0, to.0), blend(from.1, to.1), blend(from.2, to.2))
}

/// The retro buttons a title bar shows, right to left, with their places in
/// the buttons window and whether they can be used.
fn button_places(style: Style, geometry: &Geometry) -> Vec<(Button, RECT, bool)> {
    let dpi = geometry.dpi;
    if style == Style::Dock {
        // Close, minimise, maximise, from the left.
        let size = px(LIGHT, dpi);
        let top = (geometry.strip.bottom - geometry.strip.top - size) / 2;
        let place = |index: i32| {
            let left = px(LIGHTS_LEFT + index * LIGHT_STEP, dpi);
            RECT { left, top, right: left + size, bottom: top + size }
        };
        let sizable = geometry.style & (WS_MINIMIZEBOX | WS_MAXIMIZEBOX) != 0;
        let mut places = vec![(Button::Close, place(0), geometry.style & WS_SYSMENU != 0)];
        if sizable {
            places.push((Button::Minimize, place(1), geometry.style & WS_MINIMIZEBOX != 0));
            places.push((Button::Maximize, place(2), geometry.style & WS_MAXIMIZEBOX != 0));
        }
        return places;
    }
    let (width, height) = (geometry.strip.right - geometry.split, geometry.strip.bottom - geometry.strip.top);
    let (w, h) = (px(BUTTON_WIDTH, dpi), px(BUTTON_HEIGHT, dpi));
    let top = (height - h) / 2;
    let place = |left: i32| RECT { left, top, right: left + w, bottom: top + h };
    let mut places = Vec::new();
    let mut left = width - px(2, dpi) - w;
    if geometry.style & WS_SYSMENU != 0 {
        places.push((Button::Close, place(left), true));
        left -= px(2, dpi) + w;
    }
    if geometry.style & (WS_MINIMIZEBOX | WS_MAXIMIZEBOX) != 0 {
        places.push((Button::Maximize, place(left), geometry.style & WS_MAXIMIZEBOX != 0));
        left -= w;
        places.push((Button::Minimize, place(left), geometry.style & WS_MINIMIZEBOX != 0));
    }
    places
}

unsafe fn draw_glyph(hdc: HDC, button: Button, zoomed: bool, at: &RECT, dpi: i32, color: COLORREF) {
    let dot = |x: i32, y: i32, w: i32, h: i32| {
        let rect = RECT {
            left: at.left + px(x, dpi),
            top: at.top + px(y, dpi),
            right: at.left + px(x + w, dpi),
            bottom: at.top + px(y + h, dpi),
        };
        theme::fill(hdc, &rect, color);
    };
    let outline = |x: i32, y: i32, w: i32, h: i32| {
        dot(x, y, w, 2);
        dot(x, y, 1, h);
        dot(x + w - 1, y, 1, h);
        dot(x, y + h - 1, w, 1);
    };
    match button {
        Button::Minimize => dot(4, 9, 6, 2),
        Button::Maximize if zoomed => {
            outline(5, 2, 6, 6);
            theme::fill(hdc, &RECT { left: at.left + px(3, dpi), top: at.top + px(5, dpi), right: at.left + px(9, dpi), bottom: at.top + px(11, dpi) }, theme::FACE);
            outline(3, 5, 6, 6);
        }
        Button::Maximize => outline(3, 2, 9, 9),
        Button::Close => {
            for step in 0..7 {
                dot(4 + step, 3 + step, 2, 1);
                dot(10 - step, 3 + step, 2, 1);
            }
        }
    }
}

/// A filled circle with smooth edges, on a background of one known colour.
unsafe fn disc(hdc: HDC, place: &RECT, color: (i32, i32, i32), paper: (i32, i32, i32)) {
    let size = place.right - place.left;
    let (middle, radius) = (size as f32 / 2.0, size as f32 / 2.0);
    for y in 0..size {
        for x in 0..size {
            // How much of this pixel lies inside the circle, from 16 samples.
            let mut inside = 0;
            for sample in 0..16 {
                let dx = x as f32 + (sample % 4) as f32 / 4.0 + 0.125 - middle;
                let dy = y as f32 + (sample / 4) as f32 / 4.0 + 0.125 - middle;
                if dx * dx + dy * dy <= radius * radius {
                    inside += 1;
                }
            }
            if inside > 0 {
                let mix = |ink: i32, under: i32| ((ink * inside + under * (16 - inside)) / 16) as u32;
                let shade = theme::rgb(mix(color.0, paper.0), mix(color.1, paper.1), mix(color.2, paper.2));
                SetPixelV(hdc, place.left + x, place.top + y, shade);
            }
        }
    }
}

/// The title bar of the Dock style: light, the title in the middle, and
/// three round buttons at the left.
unsafe fn draw_dock(state: &State, frame: &Frame, window: HWND, hdc: HDC, client: &RECT) {
    let geometry = &frame.geometry;
    let dpi = geometry.dpi;
    let paper = if frame.active { (232, 232, 236) } else { (244, 244, 246) };
    theme::fill(hdc, client, theme::rgb(paper.0 as u32, paper.1 as u32, paper.2 as u32));
    // Where this window is along the bar.
    let total = geometry.strip.right - geometry.strip.left;
    let lights = px(LIGHTS_WIDTH, dpi).min(geometry.split - geometry.strip.left);
    let offset = if window == frame.buttons {
        0
    } else if window == frame.cover {
        geometry.split - geometry.strip.left
    } else {
        lights
    };
    if let Some(&font) = state.fonts.get(&dpi) {
        let old = SelectObject(hdc, font);
        SetBkMode(hdc, TRANSPARENT as _);
        SetTextColor(hdc, if frame.active { theme::rgb(58, 58, 64) } else { theme::rgb(160, 160, 168) });
        // Centred on the whole bar, and clear of the buttons on both sides.
        let mut text = RECT { left: lights - offset, top: 0, right: total - lights - offset, bottom: client.bottom };
        let title = wide(&frame.title);
        DrawTextW(hdc, title.as_ptr(), -1, &mut text, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
        SelectObject(hdc, old);
    }
    if window != frame.buttons {
        return;
    }
    for (button, place, enabled) in button_places(state.style, geometry) {
        let (fill, rim) = match (frame.active && enabled, button) {
            (false, _) => ((208, 208, 212), (190, 190, 196)),
            (true, Button::Close) => ((255, 95, 87), (224, 68, 62)),
            (true, Button::Minimize) => ((254, 188, 46), (222, 160, 35)),
            (true, Button::Maximize) => ((40, 200, 64), (26, 170, 44)),
        };
        // Darker while it is held down.
        let dim = |c: (i32, i32, i32)| if frame.pressed == Some(button) { (c.0 * 3 / 4, c.1 * 3 / 4, c.2 * 3 / 4) } else { c };
        disc(hdc, &place, dim(rim), paper);
        disc(hdc, &theme::inset(&place, ((dpi + 48) / 96).max(1)), dim(fill), dim(rim));
    }
}

unsafe fn draw(state: &State, frame: &Frame, window: HWND, hdc: HDC, client: &RECT) {
    if state.style == Style::Dock {
        return draw_dock(state, frame, window, hdc, client);
    }
    let geometry = &frame.geometry;
    let dpi = geometry.dpi;
    let line = ((dpi + 48) / 96).max(1);
    let total = geometry.strip.right - geometry.strip.left;
    // Both of our windows paint one continuous bar.
    let offset = if window == frame.buttons { geometry.split - geometry.strip.left } else { 0 };
    let step = px(4, dpi).max(1);
    let mut x = 0;
    while x < client.right {
        let color = bar_color(state.style, frame.active, offset + x, total);
        theme::fill(hdc, &RECT { left: x, top: 0, right: x + step, bottom: client.bottom }, color);
        x += step;
    }

    // The icon and the title run on under the system's wide button area, up
    // to our own, smaller buttons: a narrow window keeps a readable title.
    let places = button_places(state.style, geometry);
    {
        let icon = px(16, dpi);
        let left = px(2, dpi) - offset;
        let buttons_left = places.iter().map(|(_, place, _)| place.left).min();
        let limit = buttons_left.map_or(total, |x| geometry.split - geometry.strip.left + x) - offset;
        DrawIconEx(hdc, left, (client.bottom - icon) / 2, frame.icon, icon, icon, 0, null_mut(), DI_NORMAL);
        if let Some(&font) = state.fonts.get(&dpi) {
            let old = SelectObject(hdc, font);
            SetBkMode(hdc, TRANSPARENT as _);
            SetTextColor(hdc, if frame.active { theme::HIGHLIGHT } else { theme::FACE });
            let mut text = RECT { left: left + icon + px(4, dpi), top: 0, right: limit - px(3, dpi), bottom: client.bottom };
            let title = wide(&frame.title);
            DrawTextW(hdc, title.as_ptr(), -1, &mut text, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
            SelectObject(hdc, old);
        }
    }
    if window != frame.buttons {
        return;
    }

    for (button, place, enabled) in places {
        let pressed = frame.pressed == Some(button);
        theme::fill(hdc, &place, theme::FACE);
        if pressed {
            theme::sunken(hdc, &place, line);
        } else {
            theme::raised(hdc, &place, line);
        }
        let nudge = if pressed { line } else { 0 };
        let at = RECT { left: place.left + nudge, top: place.top + nudge, right: place.right + nudge, bottom: place.bottom + nudge };
        if enabled {
            draw_glyph(hdc, button, geometry.zoomed, &at, dpi, theme::TEXT);
        } else {
            // Not available: grey with a white shadow.
            let shadow = RECT { left: at.left + line, top: at.top + line, right: at.right + line, bottom: at.bottom + line };
            draw_glyph(hdc, button, geometry.zoomed, &shadow, dpi, theme::HIGHLIGHT);
            draw_glyph(hdc, button, geometry.zoomed, &at, dpi, theme::SHADOW);
        }
    }
}

unsafe fn paint(window: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(window, &mut ps);
    let mut client: RECT = zeroed();
    GetClientRect(window, &mut client);
    let buffer_dc = CreateCompatibleDC(hdc);
    let bitmap = CreateCompatibleBitmap(hdc, client.right, client.bottom);
    let old = SelectObject(buffer_dc, bitmap);
    STATE.with(|state| {
        let Ok(state) = state.try_borrow() else { return };
        let Some(state) = state.as_ref() else { return };
        if let Some(frame) = state.frames.iter().find(|f| f.caption == window || f.buttons == window || f.cover == window) {
            draw(state, frame, window, buffer_dc, &client);
        }
    });
    BitBlt(hdc, 0, 0, client.right, client.bottom, buffer_dc, 0, 0, SRCCOPY);
    SelectObject(buffer_dc, old);
    DeleteObject(bitmap);
    DeleteDC(buffer_dc);
    EndPaint(window, &ps);
}

// ------------------------------------------------------------------- input

fn button_at(style: Style, frame: &Frame, x: i32, y: i32) -> Option<Button> {
    button_places(style, &frame.geometry)
        .into_iter()
        .find(|(_, r, enabled)| *enabled && x >= r.left && x < r.right && y >= r.top && y < r.bottom)
        .map(|(button, _, _)| button)
}

/// A mouse message for the buttons window of a frame.
unsafe fn mouse(window: HWND, msg: u32, lparam: LPARAM) {
    let (x, y) = ((lparam & 0xFFFF) as i16 as i32, ((lparam >> 16) & 0xFFFF) as i16 as i32);
    let mut screen = POINT { x, y };
    ClientToScreen(window, &mut screen);
    let position = ((screen.x & 0xFFFF) | ((screen.y & 0xFFFF) << 16)) as LPARAM;

    // Decide with the state borrowed, act after: the actions talk to the
    // other program.
    let Some((target, zoomed, over, pressed)) = STATE.with_borrow_mut(|state| {
        let state = state.as_mut()?;
        let style = state.style;
        let frame = state.frames.iter_mut().find(|f| f.buttons == window || f.cover == window)?;
        let over = if frame.buttons == window { button_at(style, frame, x, y) } else { None };
        let was = frame.pressed;
        match msg {
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => frame.pressed = over,
            WM_LBUTTONUP => frame.pressed = None,
            _ => {}
        }
        Some((frame.target, frame.geometry.zoomed, over, was))
    }) else {
        return;
    };
    InvalidateRect(window, null(), 0);
    match msg {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if over.is_some() => {
            SetCapture(window);
        }
        // Beside the buttons the bar behaves like a title bar: double-click
        // to maximise, drag to move.
        WM_LBUTTONDBLCLK => {
            let command = if zoomed { SC_RESTORE } else { SC_MAXIMIZE };
            PostMessageW(target, WM_SYSCOMMAND, command as WPARAM, 0);
        }
        WM_LBUTTONDOWN => {
            SetForegroundWindow(target);
            PostMessageW(target, WM_NCLBUTTONDOWN, HTCAPTION, position);
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            if let (Some(button), true) = (pressed, pressed == over) {
                let command = match button {
                    Button::Minimize => SC_MINIMIZE,
                    Button::Maximize if zoomed => SC_RESTORE,
                    Button::Maximize => SC_MAXIMIZE,
                    Button::Close => SC_CLOSE,
                };
                PostMessageW(target, WM_SYSCOMMAND, command as WPARAM, 0);
            }
        }
        WM_RBUTTONUP => {
            PostMessageW(target, WM_POPUPSYSTEMMENU, 0, position);
        }
        _ => {}
    }
}

unsafe extern "system" fn wnd_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(window);
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE,
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONUP => {
            mouse(window, msg, lparam);
            0
        }
        // The program closed its window and Windows took ours along.
        WM_NCDESTROY => {
            STATE.with(|state| {
                if let Ok(mut state) = state.try_borrow_mut() {
                    if let Some(state) = state.as_mut() {
                        state.frames.retain(|f| f.caption != window && f.buttons != window && f.cover != window);
                    }
                }
            });
            DefWindowProcW(window, msg, wparam, lparam)
        }
        _ => DefWindowProcW(window, msg, wparam, lparam),
    }
}

unsafe extern "system" fn control_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_TIMER {
        if wparam == SYNC_SOON {
            KillTimer(window, SYNC_SOON);
        }
        sync();
        return 0;
    }
    DefWindowProcW(window, msg, wparam, lparam)
}

// ------------------------------------------------------------ bookkeeping

unsafe fn overlay(owner: HWND, click_through: bool) -> HWND {
    let mut ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    if click_through {
        ex_style |= WS_EX_LAYERED | WS_EX_TRANSPARENT;
    }
    let window = CreateWindowExW(
        ex_style,
        wide(CLASS_NAME).as_ptr(),
        null(),
        WS_POPUP,
        0,
        0,
        0,
        0,
        owner,
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if click_through && !window.is_null() {
        SetLayeredWindowAttributes(window, 0, 255, LWA_ALPHA);
    }
    window
}

/// Move the two windows of a frame onto its title bar.
unsafe fn place(frame: &Frame) {
    let g = &frame.geometry;
    let height = g.strip.bottom - g.strip.top;
    // Windows keeps our windows above their owner, except when the owner is
    // an always-on-top window: then ours must be told to be that as well.
    let (after, flags) = if g.on_top { (HWND_TOPMOST, SWP_NOACTIVATE) } else { (null_mut(), SWP_NOACTIVATE | SWP_NOZORDER) };
    if frame.cover.is_null() {
        SetWindowPos(frame.caption, after, g.strip.left, g.strip.top, g.split - g.strip.left, height, flags);
        SetWindowPos(frame.buttons, after, g.split, g.strip.top, g.strip.right - g.split, height, flags);
    } else {
        // Dock style: our buttons at the left, the title, and a cover over
        // the system's buttons at the right.
        let lights = px(LIGHTS_WIDTH, g.dpi).min(g.split - g.strip.left);
        let cover = g.strip.right - g.split;
        SetWindowPos(frame.buttons, after, g.strip.left, g.strip.top, lights, height, flags);
        SetWindowPos(frame.caption, after, g.strip.left + lights, g.strip.top, g.split - g.strip.left - lights, height, flags);
        SetWindowPos(frame.cover, after, g.split, g.strip.top, cover, height, flags);
        // The window's top corners are round, so the two outer pieces are
        // as well; the windows own their regions from here on.
        if g.zoomed {
            SetWindowRgn(frame.buttons, null_mut(), 1);
            SetWindowRgn(frame.cover, null_mut(), 1);
        } else {
            let round = px(WINDOW_CORNER, g.dpi) * 2;
            SetWindowRgn(frame.buttons, CreateRoundRectRgn(0, 0, lights + round + 1, height + round + 1, round, round), 1);
            SetWindowRgn(frame.cover, CreateRoundRectRgn(-round, 0, cover + 1, height + round + 1, round, round), 1);
        }
        InvalidateRect(frame.cover, null(), 0);
    }
    InvalidateRect(frame.caption, null(), 0);
    InvalidateRect(frame.buttons, null(), 0);
}

/// Tell Windows the colours that show around and behind our painting.
unsafe fn dress(style: Style, frame: &Frame) {
    // Our pieces vanish the moment the window closes, so the window must
    // not fade out after them with its own title bar showing.
    set_attribute(frame.target, DWMWA_TRANSITIONS_FORCEDISABLED, 1);
    set_attribute(frame.target, DWMWA_CAPTION_COLOR, bar_color(style, frame.active, 0, 1));
    let ink = match (style, frame.active) {
        (Style::Dock, true) => theme::rgb(58, 58, 64),
        (Style::Dock, false) => theme::rgb(160, 160, 168),
        (_, true) => theme::HIGHLIGHT,
        (_, false) => theme::FACE,
    };
    set_attribute(frame.target, DWMWA_TEXT_COLOR, ink);
}

unsafe fn undress(window: HWND) {
    if IsWindow(window) != 0 {
        set_attribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, CORNERS_DEFAULT);
        set_attribute(window, DWMWA_BORDER_COLOR, DWM_DEFAULT_COLOR);
        set_attribute(window, DWMWA_CAPTION_COLOR, DWM_DEFAULT_COLOR);
        set_attribute(window, DWMWA_TEXT_COLOR, DWM_DEFAULT_COLOR);
        set_attribute(window, DWMWA_TRANSITIONS_FORCEDISABLED, 0);
    }
}

unsafe extern "system" fn collect(window: HWND, lparam: LPARAM) -> BOOL {
    let found = &mut *(lparam as *mut Vec<HWND>);
    if is_application_window(window) {
        found.push(window);
    }
    1
}

/// Bring our windows in line with the windows that are open now.
unsafe fn sync() {
    let mut open: Vec<HWND> = Vec::new();
    EnumWindows(Some(collect), &mut open as *mut Vec<HWND> as LPARAM);
    let foreground = GetForegroundWindow();
    let titled: Vec<(HWND, Geometry)> = open.iter().filter_map(|&w| geometry(w).map(|g| (w, g))).collect();

    // Icons are asked from the programs themselves; that must not happen
    // while the state is borrowed, so find out first which are needed.
    let Some(known) = STATE.with_borrow(|state| {
        state.as_ref().map(|state| state.frames.iter().map(|f| f.target).collect::<Vec<_>>())
    }) else {
        return;
    };
    let fresh: Vec<(HWND, Geometry, HICON, String)> = titled
        .iter()
        .filter(|(window, _)| !known.contains(window))
        .map(|&(window, geometry)| (window, geometry, tasks::icon_for(window), title_of(window)))
        .collect();

    let mut closed: Vec<Frame> = Vec::new();
    STATE.with_borrow_mut(|state| {
        let Some(state) = state.as_mut() else { return };

        // Corners and border for every application window.
        for &window in &open {
            if !state.dressed.contains(&window) {
                if state.style == Style::Dock {
                    set_attribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, CORNERS_ROUND);
                    set_attribute(window, DWMWA_BORDER_COLOR, theme::rgb(196, 196, 204));
                } else {
                    set_attribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, CORNERS_SQUARE);
                    set_attribute(window, DWMWA_BORDER_COLOR, theme::FACE);
                }
                state.dressed.push(window);
            }
        }
        state.dressed.retain(|&window| IsWindow(window) != 0);

        // Frames whose window lost its title bar, was minimised or is gone.
        let (kept, gone): (Vec<Frame>, Vec<Frame>) =
            std::mem::take(&mut state.frames).into_iter().partition(|f| titled.iter().any(|(w, _)| *w == f.target));
        state.frames = kept;
        closed = gone;

        for (window, geometry, icon, title) in fresh {
            state.fonts.entry(geometry.dpi).or_insert_with(|| {
                if state.style == Style::Dock {
                    return CreateFontW(-((9 * geometry.dpi + 36) / 72), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr());
                }
                let face = wide(if geometry.dpi == 96 { "MS Sans Serif" } else { "Microsoft Sans Serif" });
                CreateFontW(-((8 * geometry.dpi + 36) / 72), 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 3, 0, face.as_ptr())
            });
            let (caption, buttons) = (overlay(window, true), overlay(window, false));
            let cover = if state.style == Style::Dock { overlay(window, false) } else { null_mut() };
            // Windows refuses this for programs that run as administrator.
            if caption.is_null() || buttons.is_null() || (state.style == Style::Dock && cover.is_null()) {
                DestroyWindow(caption);
                DestroyWindow(buttons);
                DestroyWindow(cover);
                continue;
            }
            let frame = Frame { target: window, caption, buttons, cover, geometry, title, icon, active: window == foreground, pressed: None };
            place(&frame);
            dress(state.style, &frame);
            ShowWindow(caption, SW_SHOWNOACTIVATE);
            ShowWindow(buttons, SW_SHOWNOACTIVATE);
            if !cover.is_null() {
                ShowWindow(cover, SW_SHOWNOACTIVATE);
            }
            state.frames.push(frame);
        }

        for frame in &mut state.frames {
            let Some((_, geometry)) = titled.iter().find(|(w, _)| *w == frame.target) else { continue };
            let title = title_of(frame.target);
            let active = frame.target == foreground;
            let moved = !same(&geometry.strip, &frame.geometry.strip)
                || geometry.split != frame.geometry.split
                || geometry.zoomed != frame.geometry.zoomed
                || geometry.on_top != frame.geometry.on_top
                || geometry.style != frame.geometry.style;
            let changed = moved || title != frame.title || active != frame.active;
            frame.geometry = *geometry;
            frame.title = title;
            if active != frame.active {
                frame.active = active;
                dress(state.style, frame);
            }
            if changed {
                place(frame);
            }
        }
    });

    for frame in closed {
        DestroyWindow(frame.caption);
        DestroyWindow(frame.buttons);
        DestroyWindow(frame.cover);
        undress(frame.target);
    }
}

/// Follow a window while it is being moved or resized.
unsafe fn follow(window: HWND) -> bool {
    STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return false };
        let Some(frame) = state.as_mut().and_then(|s| s.frames.iter_mut().find(|f| f.target == window)) else {
            return false;
        };
        match geometry(window) {
            Some(geometry) => {
                frame.geometry = geometry;
                place(frame);
                true
            }
            None => false,
        }
    })
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, window: HWND, object: i32, child: i32, _: u32, _: u32) {
    // Only events about a window as a whole; not its parts, not the pointer.
    if window.is_null() || object != 0 || child != 0 {
        return;
    }
    if event == EVENT_OBJECT_LOCATIONCHANGE && follow(window) {
        return;
    }
    // Anything else about a window may change which title bars are needed:
    // shown, hidden, minimised, renamed, brought to the front.
    if event != EVENT_OBJECT_LOCATIONCHANGE {
        if let Some(control) = STATE.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|s| s.control))) {
            // Many events come in bursts: wait a moment and handle them at
            // once. A window coming to the front is shown at once.
            SetTimer(control, SYNC_SOON, if event == EVENT_SYSTEM_FOREGROUND { 5 } else { 40 }, None);
        }
    }
}

unsafe fn run(style: Style, ready: std::sync::mpsc::Sender<u32>) {
    let mut msg: MSG = zeroed();
    // Make sure this thread has a message queue before its id is handed out.
    PeekMessageW(&mut msg, null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
    let _ = ready.send(GetCurrentThreadId());

    let instance = GetModuleHandleW(null());
    let class_name = wide(CLASS_NAME);
    let mut class: WNDCLASSEXW = zeroed();
    class.cbSize = size_of::<WNDCLASSEXW>() as u32;
    class.style = CS_DBLCLKS;
    class.lpfnWndProc = Some(wnd_proc);
    class.hInstance = instance;
    class.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    class.lpszClassName = class_name.as_ptr();
    RegisterClassExW(&class);
    let control_name = wide("SnazzyShell.FrameControl");
    let mut control_class: WNDCLASSEXW = zeroed();
    control_class.cbSize = size_of::<WNDCLASSEXW>() as u32;
    control_class.lpfnWndProc = Some(control_proc);
    control_class.hInstance = instance;
    control_class.lpszClassName = control_name.as_ptr();
    RegisterClassExW(&control_class);
    let control = CreateWindowExW(0, control_name.as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), instance, null());

    STATE.set(Some(State { style, control, frames: Vec::new(), dressed: Vec::new(), fonts: HashMap::new() }));
    let hook = SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_OBJECT_UNCLOAKED,
        null_mut(),
        Some(on_event),
        0,
        0,
        WINEVENT_SKIPOWNPROCESS,
    );
    sync();
    // Our own windows send no events, and events can be missed.
    SetTimer(control, SYNC_REGULARLY, 1500, None);

    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    UnhookWinEvent(hook);
    if let Some(state) = STATE.take() {
        for frame in &state.frames {
            DestroyWindow(frame.caption);
            DestroyWindow(frame.buttons);
            DestroyWindow(frame.cover);
        }
        for &window in &state.dressed {
            undress(window);
        }
        for font in state.fonts.into_values() {
            DeleteObject(font);
        }
    }
    DestroyWindow(control);
}

/// Switch the retro title bars on, in the given style.
pub fn start(style: Style) {
    let mut thread = THREAD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if thread.is_some() {
        return;
    }
    let (ready, id) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || unsafe { run(style, ready) });
    if let Ok(id) = id.recv() {
        *thread = Some((id, handle));
    }
}

/// Switch them off and give every window its own look back.
pub fn stop() {
    let thread = THREAD.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    if let Some((id, handle)) = thread {
        use std::os::windows::io::AsRawHandle;
        // Give the thread time to put the windows back, but do not wait
        // forever: it may be stuck on a program that stopped responding.
        unsafe {
            PostThreadMessageW(id, WM_QUIT, 0, 0);
            WaitForSingleObject(handle.as_raw_handle() as _, 2000);
        }
    }
}
