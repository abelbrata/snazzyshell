//! Small games in the spirit of the ones a mid-90s desktop came with. They
//! are SnazzyShell's own: own names, own rules where it matters, own drawings.
//!
//! Each game runs in a process of its own (`SnazzyShell.exe --game <name>`),
//! so a game can never take the taskbar down with it. This module is the
//! window they share: a fixed-size window with a Game menu, a timer, and a
//! canvas that is always 96 units to the inch, whatever the screen scaling.

mod cards;
mod mines;
mod pinball;
mod ski;
mod sound;

use std::cell::RefCell;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect, GetStockObject,
    InvalidateRect, LineTo, MoveToEx, Polygon, RoundRect, SelectObject, SetBkMode, SetMapMode,
    SetTextColor, SetViewportExtEx, SetWindowExtEx, DT_CENTER, DT_LEFT, DT_NOCLIP, DT_NOPREFIX,
    DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HDC, MM_ANISOTROPIC, MM_TEXT, NULL_BRUSH, NULL_PEN,
    PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateMenu, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, GetClientRect, GetMessageW, IsZoomed, LoadCursorW, LoadIconW, PostQuitMessage,
    RegisterClassExW, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, CS_DBLCLKS,
    CW_USEDEFAULT, IDC_ARROW, IDI_APPLICATION, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_SHOW, WM_COMMAND, WM_DESTROY, WM_ERASEBKGND,
    WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_PAINT, WM_RBUTTONDOWN, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_MAXIMIZEBOX,
    WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_THICKFRAME,
};

use crate::theme;
use crate::util::wide;

pub const VK_SPACE: u32 = 0x20;
pub const VK_LEFT: u32 = 0x25;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_F2: u32 = 0x71;

const STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME;
const ID_EXIT: usize = 9999;

/// The games, as (name for `--game`, title in the Start menu).
pub const LIST: [(&str, &str); 4] =
    [("mines", "Mines"), ("klondike", "Klondike"), ("snowdash", "Snow Dash"), ("pinball", "Pinball")];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mouse {
    Down,
    Up,
    Double,
    RightDown,
    Move,
}

#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub trait Game {
    fn title(&self) -> &'static str;
    /// Size of the playing area, in units of 1/96 inch.
    fn size(&self) -> (i32, i32);
    /// Entries of the Game menu as (id, label); id 0 is a separator.
    fn menu(&self) -> Vec<(usize, &'static str)>;
    fn command(&mut self, id: usize);
    fn paint(&mut self, canvas: &Canvas);
    /// The playing area to draw for a window this many times as wide as it
    /// is tall. A game that can spread out gives a wider area than `size`.
    fn spread(&mut self, _shape: f32) -> (i32, i32) {
        self.size()
    }
    /// The colour around the playing area when the window is larger than it.
    fn margin(&self) -> COLORREF {
        theme::FACE
    }
    fn mouse(&mut self, _event: Mouse, _x: i32, _y: i32) {}
    fn key(&mut self, _key: u32, _down: bool) {}
    /// Milliseconds between ticks.
    fn interval(&self) -> u32;
    fn tick(&mut self) {}
}

/// Numbers that differ from run to run; good enough to shuffle cards.
pub struct Rng(u64);

impl Rng {
    pub fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9);
        Rng(nanos | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number from 0 up to, not including, `n`.
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 11) % n.max(1) as u64) as usize
    }

    /// A number from 0.0 up to 1.0.
    pub fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// What a game draws on.
pub struct Canvas {
    pub hdc: HDC,
    /// Screen pixels to one unit.
    pub scale: f32,
}

impl Canvas {
    /// Draw in screen pixels for a while (true), or in the usual units again.
    pub fn device_units(&self, on: bool) {
        unsafe {
            if on {
                SetMapMode(self.hdc, MM_TEXT);
            } else {
                // Large numbers, so that any window size scales exactly.
                let shown = (self.scale * 9600.0).round() as i32;
                SetMapMode(self.hdc, MM_ANISOTROPIC);
                SetWindowExtEx(self.hdc, 9600, 9600, null_mut());
                SetViewportExtEx(self.hdc, shown, shown, null_mut());
            }
        }
    }

    pub fn fill(&self, l: i32, t: i32, r: i32, b: i32, color: COLORREF) {
        unsafe { theme::fill(self.hdc, &RECT { left: l, top: t, right: r, bottom: b }, color) }
    }

    pub fn raised(&self, l: i32, t: i32, r: i32, b: i32) {
        unsafe { theme::raised(self.hdc, &RECT { left: l, top: t, right: r, bottom: b }, 1) }
    }

    pub fn sunken(&self, l: i32, t: i32, r: i32, b: i32) {
        unsafe { theme::sunken(self.hdc, &RECT { left: l, top: t, right: r, bottom: b }, 1) }
    }

    unsafe fn shape(&self, fill: Option<COLORREF>, outline: Option<COLORREF>, width: i32, draw: impl FnOnce()) {
        let brush = fill.map(|color| CreateSolidBrush(color));
        let pen = outline.map(|color| CreatePen(PS_SOLID as _, width, color));
        let old_brush = SelectObject(self.hdc, brush.unwrap_or_else(|| GetStockObject(NULL_BRUSH)));
        let old_pen = SelectObject(self.hdc, pen.unwrap_or_else(|| GetStockObject(NULL_PEN)));
        draw();
        SelectObject(self.hdc, old_brush);
        SelectObject(self.hdc, old_pen);
        if let Some(brush) = brush {
            DeleteObject(brush);
        }
        if let Some(pen) = pen {
            DeleteObject(pen);
        }
    }

    pub fn ellipse(&self, cx: i32, cy: i32, rx: i32, ry: i32, fill: Option<COLORREF>, outline: Option<COLORREF>) {
        unsafe {
            self.shape(fill, outline, 1, || {
                Ellipse(self.hdc, cx - rx, cy - ry, cx + rx + 1, cy + ry + 1);
            })
        }
    }

    pub fn round_rect(&self, l: i32, t: i32, r: i32, b: i32, corner: i32, fill: Option<COLORREF>, outline: Option<COLORREF>) {
        unsafe {
            self.shape(fill, outline, 1, || {
                RoundRect(self.hdc, l, t, r, b, corner, corner);
            })
        }
    }

    pub fn polygon(&self, points: &[(i32, i32)], fill: Option<COLORREF>, outline: Option<COLORREF>) {
        let points: Vec<POINT> = points.iter().map(|&(x, y)| POINT { x, y }).collect();
        unsafe {
            self.shape(fill, outline, 1, || {
                Polygon(self.hdc, points.as_ptr(), points.len() as i32);
            })
        }
    }

    pub fn line(&self, x1: i32, y1: i32, x2: i32, y2: i32, color: COLORREF, width: i32) {
        unsafe {
            self.shape(None, Some(color), width, || {
                MoveToEx(self.hdc, x1, y1, null_mut());
                LineTo(self.hdc, x2, y2);
            })
        }
    }

    /// One line of text inside the box (left, top, right, bottom).
    pub fn text(&self, text: &str, at: (i32, i32, i32, i32), color: COLORREF, size: i32, bold: bool, align: Align) {
        unsafe {
            let weight = if bold { 700 } else { 400 };
            let font = CreateFontW(-size, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 3, 0, wide("Arial").as_ptr());
            let old = SelectObject(self.hdc, font);
            SetBkMode(self.hdc, TRANSPARENT as _);
            SetTextColor(self.hdc, color);
            let mut rect = RECT { left: at.0, top: at.1, right: at.2, bottom: at.3 };
            let side = match align {
                Align::Left => DT_LEFT,
                Align::Center => DT_CENTER,
                Align::Right => DT_RIGHT,
            };
            let text = wide(text);
            DrawTextW(self.hdc, text.as_ptr(), -1, &mut rect, side | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP);
            SelectObject(self.hdc, old);
            DeleteObject(font);
        }
    }

    pub fn logo(&self, left: i32, top: i32, size: i32) {
        unsafe { theme::logo(self.hdc, left, top, size) }
    }
}

thread_local! {
    static GAME: RefCell<Option<Box<dyn Game>>> = const { RefCell::new(None) };
}

fn with_game<R>(f: impl FnOnce(&mut dyn Game) -> R) -> Option<R> {
    GAME.with(|game| {
        let mut game = game.try_borrow_mut().ok()?;
        game.as_mut().map(|game| f(game.as_mut()))
    })
}

/// How the playing area sits in the window: it is as large as fits, in the
/// middle. Gives pixels per game unit, then the area's left, top, width and
/// height in pixels.
unsafe fn view(hwnd: HWND) -> (f32, i32, i32, i32, i32) {
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let shape = client.right.max(1) as f32 / client.bottom.max(1) as f32;
    let (width, height) = with_game(|game| game.spread(shape)).unwrap_or((1, 1));
    let dpi = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
    let grow = (client.right as f32 / (width as f32 * dpi)).min(client.bottom as f32 / (height as f32 * dpi));
    // At its own size, or all but, the area is drawn exactly as designed.
    let grow = if (grow - 1.0).abs() < 0.01 { 1.0 } else { grow };
    let scale = (dpi * grow).max(0.1);
    let (w, h) = (((width as f32 * scale).round() as i32).max(1), ((height as f32 * scale).round() as i32).max(1));
    (scale, (client.right - w) / 2, (client.bottom - h) / 2, w, h)
}

/// Make the window fit the playing area; a game may change size.
unsafe fn fit(hwnd: HWND) {
    if IsZoomed(hwnd) != 0 {
        InvalidateRect(hwnd, null(), 0);
        return;
    }
    let Some((width, height)) = with_game(|game| game.size()) else { return };
    let dpi = GetDpiForWindow(hwnd).max(96);
    let scale = |v: i32| v * dpi as i32 / 96;
    let mut rect = RECT { left: 0, top: 0, right: scale(width), bottom: scale(height) };
    AdjustWindowRectExForDpi(&mut rect, STYLE, 1, 0, dpi);
    let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
    SetWindowPos(hwnd, null_mut(), 0, 0, rect.right - rect.left, rect.bottom - rect.top, flags);
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let (scale, left, top, width, height) = view(hwnd);
    let buffer = CreateCompatibleDC(hdc);
    let bitmap = CreateCompatibleBitmap(hdc, width, height);
    let old = SelectObject(buffer, bitmap);
    // Games draw in units of 1/96 inch; Windows scales them to the window.
    let canvas = Canvas { hdc: buffer, scale };
    canvas.device_units(false);
    with_game(|game| game.paint(&canvas));
    SetMapMode(buffer, MM_TEXT);
    BitBlt(hdc, left, top, width, height, buffer, 0, 0, SRCCOPY);
    // Whatever of the window is left over around the playing area.
    let brush = CreateSolidBrush(with_game(|game| game.margin()).unwrap_or(theme::FACE));
    for (l, t, r, b) in [
        (0, 0, client.right, top),
        (0, top + height, client.right, client.bottom),
        (0, top, left, top + height),
        (left + width, top, client.right, top + height),
    ] {
        if r > l && b > t {
            FillRect(hdc, &RECT { left: l, top: t, right: r, bottom: b }, brush);
        }
    }
    DeleteObject(brush);
    SelectObject(buffer, old);
    DeleteObject(bitmap);
    DeleteDC(buffer);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_MOUSEMOVE => {
            let (scale, left, top, _, _) = view(hwnd);
            let x = (((lparam & 0xFFFF) as i16 as i32 - left) as f32 / scale).floor() as i32;
            let y = ((((lparam >> 16) & 0xFFFF) as i16 as i32 - top) as f32 / scale).floor() as i32;
            let event = match msg {
                WM_LBUTTONDOWN => Mouse::Down,
                WM_LBUTTONUP => Mouse::Up,
                WM_LBUTTONDBLCLK => Mouse::Double,
                WM_RBUTTONDOWN => Mouse::RightDown,
                _ => Mouse::Move,
            };
            match event {
                Mouse::Down => {
                    SetCapture(hwnd);
                }
                Mouse::Up => {
                    ReleaseCapture();
                }
                _ => {}
            }
            with_game(|game| game.mouse(event, x, y));
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_KEYDOWN | WM_KEYUP => {
            with_game(|game| game.key(wparam as u32, msg == WM_KEYDOWN));
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_TIMER => {
            with_game(|game| game.tick());
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_COMMAND => {
            let id = wparam & 0xFFFF;
            if id == ID_EXIT {
                DestroyWindow(hwnd);
            } else {
                with_game(|game| game.command(id));
                fit(hwnd);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn host(game: Box<dyn Game>) {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let instance = GetModuleHandleW(null());
    let class_name = wide("SnazzyShell.Game");
    let mut class: WNDCLASSEXW = zeroed();
    class.cbSize = size_of::<WNDCLASSEXW>() as u32;
    class.style = CS_DBLCLKS;
    class.lpfnWndProc = Some(wnd_proc);
    class.hInstance = instance;
    class.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    class.hIcon = crate::theme::app_icon(32);
    class.hIconSm = crate::theme::app_icon(16);
    if class.hIcon.is_null() {
        class.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
    }
    class.lpszClassName = class_name.as_ptr();
    RegisterClassExW(&class);

    let entries = CreatePopupMenu();
    for (id, label) in game.menu() {
        if id == 0 {
            AppendMenuW(entries, MF_SEPARATOR, 0, null());
        } else {
            AppendMenuW(entries, MF_STRING, id, wide(label).as_ptr());
        }
    }
    AppendMenuW(entries, MF_SEPARATOR, 0, null());
    AppendMenuW(entries, MF_STRING, ID_EXIT, wide("E&xit").as_ptr());
    let menu = CreateMenu();
    AppendMenuW(menu, MF_POPUP, entries as usize, wide("&Game").as_ptr());

    let title = wide(game.title());
    let interval = game.interval();
    let (width, height) = game.size();
    let dpi = GetDpiForSystem().max(96) as i32;
    GAME.set(Some(game));
    let hwnd = CreateWindowExW(
        0,
        class_name.as_ptr(),
        title.as_ptr(),
        STYLE,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        width * dpi / 96,
        height * dpi / 96,
        null_mut(),
        menu,
        instance,
        null(),
    );
    if hwnd.is_null() {
        return;
    }
    fit(hwnd);
    SetTimer(hwnd, 1, interval, None);
    ShowWindow(hwnd, SW_SHOW);

    let mut msg: MSG = zeroed();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

/// Run a game by name until its window is closed. False for an unknown name.
pub fn run(name: &str) -> bool {
    let game: Box<dyn Game> = match name {
        "mines" => Box::new(mines::Mines::new()),
        "klondike" => Box::new(cards::Klondike::new()),
        "snowdash" => Box::new(ski::SnowDash::new()),
        "pinball" => Box::new(pinball::Pinball::new()),
        _ => return false,
    };
    unsafe { host(game) };
    true
}
