//! The dock of the Dock style: a tray of large icons at the bottom of the
//! screen. First the programs that are always there (the file manager and
//! the Quick Launch shortcuts), then one icon for every open window, then a
//! button that shows the desktop.
//!
//! The icons near the pointer grow and push the others aside. The window is
//! larger than the tray to leave room for that; every pixel has its own
//! see-through value, so the room is invisible and lets clicks through.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CombineRgn, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePolygonRgn,
    CreateRoundRectRgn, DeleteDC, DeleteObject, DrawTextW, EndPaint, GdiFlush, GetDC, GetObjectW,
    GetTextExtentPoint32W, InvalidateRect, ReleaseDC, SelectObject, SetBkMode, SetTextColor,
    SetWindowRgn, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DT_CENTER, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, HDC, HFONT, HGDIOBJ, PAINTSTRUCT, RGN_OR, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, APPBARDATA, SHFILEINFOW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DrawIconEx, GetClassLongPtrW,
    GetClientRect, GetIconInfo, GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, KillTimer, LoadCursorW, LoadIconW, PostMessageW, RegisterClassExW,
    SendMessageTimeoutW, SetTimer, SetWindowPos, ShowWindow, UpdateLayeredWindow, DI_NORMAL,
    HICON, HWND_BOTTOM, HWND_TOPMOST, ICONINFO, IDC_ARROW, IDI_APPLICATION, SMTO_ABORTIFHUNG,
    SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WM_APP, WM_COMMAND, WM_ERASEBKGND, WM_GETICON, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::bar;
use crate::native_bar;
use crate::theme;
use crate::util::{from_wide, wide};

const CLASS_NAME: &str = "SnazzyShell.Dock";
const LABEL_CLASS: &str = "SnazzyShell.DockLabel";
const GLASS_CLASS: &str = "SnazzyShell.DockGlass";
const WM_DOCKBAR: u32 = WM_APP + 20;
const WM_MOUSELEAVE: u32 = 0x02A3;
const MA_NOACTIVATE: LRESULT = 3;
const ABM_NEW: u32 = 0;
const ABM_REMOVE: u32 = 1;
const ABM_QUERYPOS: u32 = 2;
const ABM_SETPOS: u32 = 3;
const ABE_BOTTOM: u32 = 3;
const ABN_POSCHANGED: usize = 1;
const ABN_FULLSCREENAPP: usize = 2;
const SHGFI_ICON: u32 = 0x100;
const SHGFI_SYSICONINDEX: u32 = 0x4000;
/// The system's list of 48-unit icons.
const SHIL_EXTRALARGE: i32 = 2;
const IID_IMAGE_LIST: GUID =
    GUID { data1: 0x46EB_5926, data2: 0x582E, data3: 0x4017, data4: [0x9F, 0xDF, 0xE8, 0x99, 0x8D, 0xAA, 0x09, 0x50] };
const ICON_BIG: usize = 1;
const ICON_SMALL2: usize = 2;
const GCLP_HICON: i32 = -14;
const GCLP_HICONSM: i32 = -34;
const ANIMATION: usize = 1;
/// 32 bits a pixel with the colours already multiplied by the alpha.
const PARGB: i32 = 0x000E_200B;

// Sizes in 1/96 inch.
const ICON: i32 = 44;
const SLOT: i32 = 56;
const PAD: i32 = 9;
/// The height of the tray the icons stand on.
const TRAY: i32 = 62;
/// Room above the tray for icons that grow under the pointer, and room
/// beside it for the row getting wider.
const GROW: i32 = 30;
const MARGIN: i32 = 64;
/// How far the icons' feet are above the bottom of the tray.
const FOOT: i32 = 11;
/// The strip of screen kept free for the dock, and the gap under the dock.
const STRIP: i32 = 72;
const GAP: i32 = 5;
const SEPARATOR: i32 = 15;
const CORNER: i32 = 20;
/// How much the icon under the pointer grows, and over how many slots to
/// either side the growth fades out.
const MAGNIFY: f32 = 1.5;
const REACH: f32 = 2.4;

#[repr(C)]
struct StartupInput {
    version: u32,
    callback: *const c_void,
    no_thread: i32,
    no_codecs: i32,
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const StartupInput, output: *mut c_void) -> i32;
    fn GdipCreateBitmapFromScan0(width: i32, height: i32, stride: i32, format: i32, scan0: *mut u8, bitmap: *mut *mut c_void) -> i32;
    fn GdipGetImageGraphicsContext(image: *mut c_void, graphics: *mut *mut c_void) -> i32;
    fn GdipDisposeImage(image: *mut c_void) -> i32;
    fn GdipDeleteGraphics(graphics: *mut c_void) -> i32;
    fn GdipSetInterpolationMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipSetSmoothingMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipSetPixelOffsetMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipDrawImageRect(graphics: *mut c_void, image: *mut c_void, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipCreateSolidFill(color: u32, brush: *mut *mut c_void) -> i32;
    fn GdipDeleteBrush(brush: *mut c_void) -> i32;
    fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut *mut c_void) -> i32;
    fn GdipDeletePen(pen: *mut c_void) -> i32;
    fn GdipFillEllipse(graphics: *mut c_void, brush: *mut c_void, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipDrawEllipse(graphics: *mut c_void, pen: *mut c_void, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipFillRectangle(graphics: *mut c_void, brush: *mut c_void, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipCreatePath(mode: i32, path: *mut *mut c_void) -> i32;
    fn GdipDeletePath(path: *mut c_void) -> i32;
    fn GdipAddPathArc(path: *mut c_void, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> i32;
    fn GdipClosePathFigure(path: *mut c_void) -> i32;
    fn GdipFillPath(graphics: *mut c_void, brush: *mut c_void, path: *mut c_void) -> i32;
    fn GdipDrawPath(graphics: *mut c_void, pen: *mut c_void, path: *mut c_void) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn SHGetImageList(list: i32, id: *const GUID, out: *mut *mut c_void) -> i32;
}

#[link(name = "comctl32")]
extern "system" {
    fn ImageList_GetIcon(list: *mut c_void, index: i32, flags: u32) -> HICON;
}

/// What Windows is told to make a window blur whatever lies behind it.
#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    /// The tint over the blur, as alpha, blue, green, red.
    tint: u32,
    animation: u32,
}

#[repr(C)]
struct CompositionData {
    attribute: u32,
    data: *mut c_void,
    size: usize,
}

/// Turn a window into frosted glass. Windows has no documented way to do
/// this, so the function is looked up by name; false when it is missing or
/// refuses.
unsafe fn frost(window: HWND) -> bool {
    let Some(set) = GetProcAddress(GetModuleHandleW(wide("user32.dll").as_ptr()), c"SetWindowCompositionAttribute".as_ptr() as *const u8) else {
        return false;
    };
    let set: unsafe extern "system" fn(HWND, *mut CompositionData) -> i32 = std::mem::transmute(set);
    // State 4 is a blur with a tint; attribute 19 is the accent policy.
    let mut policy = AccentPolicy { state: 4, flags: 0, tint: 0x50F6_F2F0, animation: 0 };
    let mut data = CompositionData { attribute: 19, data: &mut policy as *mut AccentPolicy as *mut c_void, size: size_of::<AccentPolicy>() };
    set(window, &mut data) != 0
}

/// A picture with see-through parts, ready to be drawn at any size.
struct Art {
    image: *mut c_void,
    /// The pixels the picture is made of; it reads them every time it is drawn.
    _pixels: Vec<u32>,
}

impl Drop for Art {
    fn drop(&mut self) {
        if !self.image.is_null() {
            unsafe { GdipDisposeImage(self.image) };
        }
    }
}

/// What an icon on the dock stands for.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Pinned(usize),
    Window(usize),
    Desktop,
}

struct Pin {
    path: PathBuf,
    /// What the program is started with.
    arguments: Option<&'static str>,
    title: String,
    art: Art,
}

struct Open {
    hwnd: HWND,
    title: String,
    art: Art,
}

/// One place in the row: an icon, or the line between two groups.
struct Cell {
    slot: Option<Slot>,
    left: f32,
    width: f32,
    /// 1 at rest, more under the pointer.
    scale: f32,
}

struct Dock {
    hwnd: HWND,
    label: HWND,
    /// The frosted glass behind the tray, or null when Windows has none.
    glass: HWND,
    /// Where the glass is on the screen right now.
    glass_at: (i32, i32, i32, i32),
    dpi: i32,
    font: HFONT,
    pins: Vec<Pin>,
    windows: Vec<Open>,
    hover: Option<Slot>,
    /// Where the pointer is or last was, across the dock's window.
    pointer: f32,
    /// True while the pointer is over the dock.
    inside: bool,
    /// How far the icons have grown: 0 at rest, 1 fully grown.
    power: f32,
    animating: bool,
    /// True while Windows will tell us when the pointer leaves the dock.
    tracking: bool,
    /// The strip of screen that is reserved right now.
    strip: (i32, i32, i32, i32),
    /// The size of the dock's window.
    size: (i32, i32),
    label_text: String,
}

thread_local! {
    static DOCK: RefCell<Option<Dock>> = const { RefCell::new(None) };
    static DOCK_WINDOW: std::cell::Cell<HWND> = const { std::cell::Cell::new(null_mut()) };
}

/// Run `f` on the dock's state. None when there is no dock, or while the
/// state is in use further up the call stack. Never send a message to
/// another window inside `f`.
fn with_dock<R>(f: impl FnOnce(&mut Dock) -> R) -> Option<R> {
    DOCK.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

/// A rectangle with round corners, as a path the caller deletes.
unsafe fn round_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> *mut c_void {
    let mut path = null_mut();
    GdipCreatePath(0, &mut path);
    let d = radius * 2.0;
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    path
}

unsafe fn fill_path(graphics: *mut c_void, path: *mut c_void, color: u32) {
    let mut brush = null_mut();
    GdipCreateSolidFill(color, &mut brush);
    GdipFillPath(graphics, brush, path);
    GdipDeleteBrush(brush);
}

unsafe fn stroke_path(graphics: *mut c_void, path: *mut c_void, color: u32) {
    let mut pen = null_mut();
    GdipCreatePen1(color, 1.0, 2, &mut pen);
    GdipDrawPath(graphics, pen, path);
    GdipDeletePen(pen);
}

unsafe fn fill_rect(graphics: *mut c_void, x: f32, y: f32, w: f32, h: f32, color: u32) {
    let mut brush = null_mut();
    GdipCreateSolidFill(color, &mut brush);
    GdipFillRectangle(graphics, brush, x, y, w, h);
    GdipDeleteBrush(brush);
}

/// A drawing surface of the given size: a device context with a bitmap
/// selected into it, and the bitmap's pixels.
unsafe fn surface(width: i32, height: i32) -> Option<(HDC, HGDIOBJ, HGDIOBJ, *mut u32)> {
    let dc = CreateCompatibleDC(null_mut());
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = width;
    // Rows from the top down.
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let mut bits: *mut c_void = null_mut();
    let bitmap = CreateDIBSection(dc, &info, 0, &mut bits, null_mut(), 0);
    if bitmap.is_null() || bits.is_null() {
        DeleteDC(dc);
        return None;
    }
    let old = SelectObject(dc, bitmap);
    Some((dc, bitmap as HGDIOBJ, old, bits as *mut u32))
}

impl Dock {
    fn px(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }

    fn fx(&self, v: i32) -> f32 {
        (v * self.dpi) as f32 / 96.0
    }

    /// The row at rest, measured from its own left end, and its width.
    /// Slots get narrower when there are more windows than fit the screen.
    fn rest(&self, screen: i32) -> (Vec<Cell>, f32) {
        let mut order: Vec<Option<Slot>> = Vec::new();
        order.extend((0..self.pins.len()).map(|i| Some(Slot::Pinned(i))));
        if !self.pins.is_empty() && !self.windows.is_empty() {
            order.push(None);
        }
        order.extend((0..self.windows.len()).map(|i| Some(Slot::Window(i))));
        order.push(None);
        order.push(Some(Slot::Desktop));

        let count = order.iter().flatten().count() as i32;
        let lines = order.len() as i32 - count;
        let room = screen - self.px(MARGIN + PAD) * 2 - lines * self.px(SEPARATOR);
        let step = self.px(SLOT).min(room / count.max(1)).max(self.px(22)) as f32;
        let mut left = 0.0;
        let mut cells = Vec::new();
        for slot in order {
            let width = if slot.is_some() { step } else { self.fx(SEPARATOR) };
            cells.push(Cell { slot, left, width, scale: 1.0 });
            left += width;
        }
        (cells, left)
    }

    /// The width of the dock's window: the row at rest, the padding of the
    /// tray, and room to either side for the row getting wider.
    fn width(&self, screen: i32) -> i32 {
        self.rest(screen).1.ceil() as i32 + self.px(MARGIN + PAD) * 2
    }

    /// The row as it is now, across the dock's window: the icons near the
    /// pointer are larger and push the others aside, and the point under
    /// the pointer stays where it is.
    fn row(&self, screen: i32) -> Vec<Cell> {
        let (mut cells, _) = self.rest(screen);
        let start = self.fx(MARGIN + PAD);
        for cell in &mut cells {
            cell.left += start;
        }
        if self.power <= 0.0 {
            return cells;
        }
        let reach = self.fx(SLOT) * REACH;
        let anchor = cells.iter().position(|cell| self.pointer < cell.left + cell.width).unwrap_or(cells.len() - 1);
        let along = ((self.pointer - cells[anchor].left) / cells[anchor].width).clamp(0.0, 1.0);
        for cell in &mut cells {
            if cell.slot.is_some() {
                let away = ((self.pointer - (cell.left + cell.width / 2.0)).abs() / reach).min(1.0);
                let near = (1.0 + (away * std::f32::consts::PI).cos()) / 2.0;
                cell.scale = 1.0 + (MAGNIFY - 1.0) * self.power * near;
            }
        }
        let mut left = start;
        for cell in &mut cells {
            cell.left = left;
            cell.width *= cell.scale;
            left += cell.width;
        }
        let shift = self.pointer - (cells[anchor].left + along * cells[anchor].width);
        for cell in &mut cells {
            cell.left += shift;
        }
        cells
    }

    fn title_of(&self, slot: Slot) -> String {
        match slot {
            Slot::Pinned(index) => self.pins.get(index).map(|pin| pin.title.clone()).unwrap_or_default(),
            Slot::Window(index) => self.windows.get(index).map(|open| open.title.clone()).unwrap_or_default(),
            Slot::Desktop => "Show desktop".to_owned(),
        }
    }

    /// Draw the dock into a new picture as large as its window. The caller
    /// hands it to the window and then deletes the device context and the
    /// bitmap.
    unsafe fn picture(&self, screen: i32) -> Option<(HWND, HDC, HGDIOBJ, HGDIOBJ, SIZE, (i32, i32, i32, i32))> {
        let (width, height) = self.size;
        if width <= 0 || height <= 0 {
            return None;
        }
        let (dc, bitmap, old, bits) = surface(width, height)?;
        let mut canvas = null_mut();
        GdipCreateBitmapFromScan0(width, height, width * 4, PARGB, bits as *mut u8, &mut canvas);
        let mut g = null_mut();
        GdipGetImageGraphicsContext(canvas, &mut g);
        GdipSetSmoothingMode(g, 4);
        GdipSetInterpolationMode(g, 7);
        GdipSetPixelOffsetMode(g, 2);

        let cells = self.row(screen);
        let bottom = height as f32;
        // The tray: frosted, with a darker rim and a light line inside it.
        let tray_left = cells.first().map_or(0.0, |cell| cell.left) - self.fx(PAD);
        let tray_right = cells.last().map_or(0.0, |cell| cell.left + cell.width) + self.fx(PAD);
        let tray_top = bottom - self.fx(TRAY);
        let tray = round_path(tray_left + 0.5, tray_top + 0.5, tray_right - tray_left - 1.0, self.fx(TRAY) - 1.0, self.fx(CORNER));
        // Over glass the tray is only a light veil.
        fill_path(g, tray, if self.glass.is_null() { 0xC4F4_F4F8 } else { 0x58FF_FFFF });
        stroke_path(g, tray, 0x5A50_5868);
        GdipDeletePath(tray);
        let shine = round_path(tray_left + 1.5, tray_top + 1.5, tray_right - tray_left - 3.0, self.fx(TRAY) - 3.0, self.fx(CORNER) - 1.0);
        stroke_path(g, shine, 0x90FF_FFFF);
        GdipDeletePath(shine);

        let foot = bottom - self.fx(FOOT);
        for cell in &cells {
            let middle = cell.left + cell.width / 2.0;
            let Some(slot) = cell.slot else {
                fill_rect(g, middle - 0.5, tray_top + self.fx(12), 1.0, self.fx(TRAY - 24), 0x6040_4858);
                continue;
            };
            let size = (self.fx(ICON) * cell.scale).min(cell.width - 2.0);
            let (left, top) = (middle - size / 2.0, foot - size);
            match slot {
                Slot::Pinned(index) => {
                    if let Some(pin) = self.pins.get(index) {
                        GdipDrawImageRect(g, pin.art.image, left, top, size, size);
                    }
                }
                Slot::Window(index) => {
                    if let Some(open) = self.windows.get(index) {
                        GdipDrawImageRect(g, open.art.image, left, top, size, size);
                        // A dot under every open window; a ring when it is minimised.
                        let dot = self.fx(4);
                        let (x, y) = (middle - dot / 2.0, bottom - self.fx(8));
                        if IsIconic(open.hwnd) != 0 {
                            let mut pen = null_mut();
                            GdipCreatePen1(0xE030_3440, 1.0, 2, &mut pen);
                            GdipDrawEllipse(g, pen, x, y, dot, dot);
                            GdipDeletePen(pen);
                        } else {
                            let mut brush = null_mut();
                            GdipCreateSolidFill(0xF030_3440, &mut brush);
                            GdipFillEllipse(g, brush, x, y, dot, dot);
                            GdipDeleteBrush(brush);
                        }
                    }
                }
                Slot::Desktop => self.draw_desktop(g, left, top, size),
            }
        }
        GdipDeleteGraphics(g);
        GdipDisposeImage(canvas);
        GdiFlush();
        let tray = (tray_left.round() as i32, tray_top.round() as i32, tray_right.round() as i32, height);
        Some((self.hwnd, dc, bitmap, old, SIZE { cx: width, cy: height }, tray))
    }

    /// The button that shows the desktop: a small screen on a stand.
    unsafe fn draw_desktop(&self, g: *mut c_void, left: f32, top: f32, size: f32) {
        let unit = size / 10.0;
        let frame = round_path(left + unit, top + unit * 1.5, size - unit * 2.0, size - unit * 4.5, unit);
        fill_path(g, frame, 0xFF3C_404C);
        GdipDeletePath(frame);
        let glass = round_path(left + unit * 1.7, top + unit * 2.2, size - unit * 3.4, size - unit * 5.9, unit * 0.5);
        fill_path(g, glass, 0xFF6E_AEF0);
        GdipDeletePath(glass);
        let middle = left + size / 2.0;
        fill_rect(g, middle - unit * 0.6, top + size - unit * 3.0, unit * 1.2, unit, 0xFF3C_404C);
        fill_rect(g, middle - unit * 2.2, top + size - unit * 2.0, unit * 4.4, unit * 0.8, 0xFF3C_404C);
    }
}

/// Draw the dock afresh.
unsafe fn render() {
    let screen = GetSystemMetrics(SM_CXSCREEN);
    let Some(Some((hwnd, dc, bitmap, old, size, tray))) = with_dock(|dock| dock.picture(screen)) else {
        return;
    };
    // The glass lies right behind the tray and follows it as it widens.
    let mut at: RECT = zeroed();
    GetWindowRect(hwnd, &mut at);
    let wanted = (at.left + tray.0, at.top + tray.1, tray.2 - tray.0, tray.3 - tray.1);
    let glass = with_dock(|dock| (std::mem::replace(&mut dock.glass_at, wanted) != wanted).then_some((dock.glass, dock.px(CORNER) * 2)));
    if let Some(Some((glass, corner))) = glass {
        if !glass.is_null() {
            SetWindowPos(glass, hwnd, wanted.0, wanted.1, wanted.2, wanted.3, SWP_NOACTIVATE);
            // The window owns the region from here on.
            SetWindowRgn(glass, CreateRoundRectRgn(0, 0, wanted.2 + 1, wanted.3 + 1, corner, corner), 1);
        }
    }
    let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
    let origin = POINT { x: 0, y: 0 };
    UpdateLayeredWindow(hwnd, null_mut(), null(), &size, dc, &origin, 0, &blend, ULW_ALPHA);
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
}

fn appbar_data(hwnd: HWND) -> APPBARDATA {
    let mut data: APPBARDATA = unsafe { zeroed() };
    data.cbSize = size_of::<APPBARDATA>() as u32;
    data.hWnd = hwnd;
    data
}

/// How many pixels wide an icon is.
unsafe fn icon_size(icon: HICON) -> i32 {
    let mut info: ICONINFO = zeroed();
    if GetIconInfo(icon, &mut info) == 0 {
        return 32;
    }
    let mut bitmap: BITMAP = zeroed();
    let source = if info.hbmColor.is_null() { info.hbmMask } else { info.hbmColor };
    GetObjectW(source as HGDIOBJ, size_of::<BITMAP>() as i32, &mut bitmap as *mut BITMAP as *mut c_void);
    for part in [info.hbmColor, info.hbmMask] {
        if !part.is_null() {
            DeleteObject(part as HGDIOBJ);
        }
    }
    if (16..=256).contains(&bitmap.bmWidth) {
        bitmap.bmWidth
    } else {
        32
    }
}

/// An icon drawn on one flat colour, as rows of pixels.
unsafe fn stamp(icon: HICON, size: i32, paper: u32) -> Vec<u32> {
    let count = (size * size) as usize;
    let Some((dc, bitmap, old, bits)) = surface(size, size) else {
        return vec![paper; count];
    };
    let pixels = std::slice::from_raw_parts_mut(bits, count);
    pixels.fill(paper);
    DrawIconEx(dc, 0, 0, icon, size, size, 0, null_mut(), DI_NORMAL);
    GdiFlush();
    let copy = pixels.to_vec();
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
    copy
}

/// Turn an icon into a picture with see-through parts. Drawing it on black
/// and on white shows how solid every pixel is, whatever kind of icon it is.
unsafe fn art_of(icon: HICON) -> Art {
    let size = icon_size(icon);
    let (black, white) = (stamp(icon, size, 0), stamp(icon, size, 0x00FF_FFFF));
    let mut pixels: Vec<u32> = black
        .iter()
        .zip(&white)
        .map(|(b, w)| {
            let through = (((w >> 8) & 0xFF) as i32 - ((b >> 8) & 0xFF) as i32).clamp(0, 255) as u32;
            ((255 - through) << 24) | (b & 0x00FF_FFFF)
        })
        .collect();
    let mut image = null_mut();
    GdipCreateBitmapFromScan0(size, size, size * 4, PARGB, pixels.as_mut_ptr() as *mut u8, &mut image);
    Art { image, _pixels: pixels }
}

/// The picture of a file or shortcut, from the system's list of large
/// icons, without the little arrow of a shortcut.
unsafe fn file_art(path: &std::path::Path) -> Art {
    let name = wide(&path.to_string_lossy());
    let mut info: SHFILEINFOW = zeroed();
    let mut icon: HICON = null_mut();
    if SHGetFileInfoW(name.as_ptr(), 0, &mut info, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX) != 0 {
        let mut list: *mut c_void = null_mut();
        if SHGetImageList(SHIL_EXTRALARGE, &IID_IMAGE_LIST, &mut list) >= 0 && !list.is_null() {
            icon = ImageList_GetIcon(list, info.iIcon, 1);
            // Give the list back: the third entry of every COM object.
            let table = *(list as *const *const unsafe extern "system" fn(*mut c_void) -> u32);
            (*table.add(2))(list);
        }
    }
    if icon.is_null() {
        let mut info: SHFILEINFOW = zeroed();
        SHGetFileInfoW(name.as_ptr(), 0, &mut info, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON);
        icon = info.hIcon;
    }
    if icon.is_null() {
        return art_of(LoadIconW(null_mut(), IDI_APPLICATION));
    }
    let art = art_of(icon);
    DestroyIcon(icon);
    art
}

/// The picture of SnazzyShell's own file browser.
unsafe fn files_art() -> Art {
    let icon = theme::files_icon(256);
    if icon.is_null() {
        let folder = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
        return file_art(&folder);
    }
    let art = art_of(icon);
    DestroyIcon(icon);
    art
}

/// The file of the program a window belongs to.
unsafe fn program_of(hwnd: HWND) -> Option<PathBuf> {
    let mut process = 0u32;
    GetWindowThreadProcessId(hwnd, &mut process);
    let handle = OpenProcess(0x1000, 0, process);
    if handle.is_null() {
        return None;
    }
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    let found = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
    CloseHandle(handle);
    (found != 0).then(|| PathBuf::from(from_wide(&buf, len as usize)))
}

/// The picture for a window: the large icon of its program, or else the
/// window's own icon. This asks the window itself, so it must not run
/// while the dock's state is borrowed.
unsafe fn window_art(hwnd: HWND) -> Art {
    // A Store app's window belongs to a host program whose icon says nothing.
    let host = |path: &PathBuf| path.file_name().is_some_and(|name| name.eq_ignore_ascii_case("ApplicationFrameHost.exe"));
    // SnazzyShell's own windows (the file browser, the games) say more than its program file.
    let own = |path: &PathBuf| std::env::current_exe().is_ok_and(|program| program == *path);
    let program = program_of(hwnd);
    if let Some(path) = program.as_ref().filter(|path| !host(path) && !own(path)) {
        return file_art(path);
    }
    // The file browser's window icon is small; its large picture is ours.
    if program.as_ref().is_some_and(own) {
        let mut class = [0u16; 64];
        let len = windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        if from_wide(&class, len) == "SnazzyShell.Files" {
            return files_art();
        }
    }
    for kind in [ICON_BIG, ICON_SMALL2] {
        let mut icon = 0usize;
        SendMessageTimeoutW(hwnd, WM_GETICON, kind, 0, SMTO_ABORTIFHUNG, 100, &mut icon);
        if icon != 0 {
            return art_of(icon as HICON);
        }
    }
    for index in [GCLP_HICON, GCLP_HICONSM] {
        let icon = GetClassLongPtrW(hwnd, index);
        if icon != 0 {
            return art_of(icon as HICON);
        }
    }
    art_of(LoadIconW(null_mut(), IDI_APPLICATION))
}

/// The programs that are always on the dock: the file manager, then the
/// shortcuts of the Quick Launch folder.
unsafe fn load_pins() -> Vec<Pin> {
    let mut pins = Vec::new();
    // First SnazzyShell's own file browser, with the picture of a folder.
    if let Ok(program) = std::env::current_exe() {
        pins.push(Pin { art: files_art(), path: program, arguments: Some("--files"), title: "Files".to_owned() });
    }
    if let Some(base) = std::env::var_os("APPDATA") {
        let folder = PathBuf::from(base).join(r"Microsoft\Internet Explorer\Quick Launch");
        let mut shortcuts: Vec<_> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
            .collect();
        shortcuts.sort();
        for path in shortcuts.into_iter().take(10) {
            let title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            pins.push(Pin { art: file_art(&path), path, arguments: None, title });
        }
    }
    pins
}

/// The dock's window, or null when there is no dock.
pub fn window() -> HWND {
    // Read without `with_dock`: this is asked while the state is in use.
    DOCK_WINDOW.with(|cell| cell.get())
}

/// Reserve the strip at the bottom of the screen and put the dock in the
/// middle of it, as wide as its icons need.
pub fn place() {
    unsafe {
        let screen = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let Some((hwnd, width, height, strip, gap)) =
            with_dock(|dock| (dock.hwnd, dock.width(screen.0), dock.px(TRAY + GROW), dock.px(STRIP), dock.px(GAP)))
        else {
            return;
        };
        let mut data = appbar_data(hwnd);
        data.uEdge = ABE_BOTTOM;
        data.rc = RECT { left: 0, top: screen.1 - strip, right: screen.0, bottom: screen.1 };
        native_bar::appbar_message(ABM_QUERYPOS, &mut data);
        data.rc.top = data.rc.bottom - strip;
        let rc = data.rc;
        // Reserving a strip makes Windows report a position change, which
        // leads back here: only reserve a strip that is new.
        let wanted = (rc.left, rc.top, rc.right, rc.bottom);
        if with_dock(|dock| std::mem::replace(&mut dock.strip, wanted) != wanted) == Some(true) {
            native_bar::appbar_message(ABM_SETPOS, &mut data);
        }
        let left = (rc.left + rc.right - width) / 2;
        let top = rc.bottom - gap - height;
        let mut now: RECT = zeroed();
        GetWindowRect(hwnd, &mut now);
        if (now.left, now.top, now.right - now.left, now.bottom - now.top) != (left, top, width, height) {
            SetWindowPos(hwnd, HWND_TOPMOST, left, top, width, height, SWP_NOACTIVATE);
        }
        with_dock(|dock| dock.size = (width, height));
        render();
    }
}

/// Tell the dock which windows are open, in the bar's order.
pub fn update(windows: &[(HWND, String)], _active: HWND) {
    unsafe {
        let Some(known) = with_dock(|dock| dock.windows.iter().map(|open| open.hwnd).collect::<Vec<_>>()) else {
            return;
        };
        // Pictures are fetched outside the state: see `window_art`.
        let mut fresh: Vec<(HWND, Art)> =
            windows.iter().filter(|(hwnd, _)| !known.contains(hwnd)).map(|(hwnd, _)| (*hwnd, window_art(*hwnd))).collect();
        let resized = with_dock(|dock| {
            let before = dock.windows.len();
            let mut old = std::mem::take(&mut dock.windows);
            let mut next = Vec::with_capacity(windows.len());
            for (hwnd, title) in windows {
                let art = if let Some(at) = old.iter().position(|open| open.hwnd == *hwnd) {
                    old.swap_remove(at).art
                } else if let Some(at) = fresh.iter().position(|(window, _)| window == hwnd) {
                    fresh.swap_remove(at).1
                } else {
                    continue;
                };
                next.push(Open { hwnd: *hwnd, title: title.clone(), art });
            }
            dock.windows = next;
            dock.windows.len() != before
        });
        if resized == Some(true) {
            with_dock(|dock| dock.hover = None);
            show_label();
            place();
        } else {
            render();
        }
    }
}

/// Show the name of the icon under the pointer above it, or hide the label.
unsafe fn show_label() {
    let screen = GetSystemMetrics(SM_CXSCREEN);
    let Some((label, dock_window, font, dpi, target)) = with_dock(|dock| {
        let target = dock.hover.and_then(|slot| {
            let cells = dock.row(screen);
            let cell = cells.iter().find(|cell| cell.slot == Some(slot))?;
            Some((dock.title_of(slot), (cell.left + cell.width / 2.0) as i32))
        });
        dock.label_text = target.as_ref().map(|(text, _)| text.clone()).unwrap_or_default();
        (dock.label, dock.hwnd, dock.font, dock.dpi, target)
    }) else {
        return;
    };
    let Some((text, middle)) = target.filter(|(text, _)| !text.is_empty()) else {
        ShowWindow(label, SW_HIDE);
        return;
    };
    let px = |v: i32| v * dpi / 96;
    let shown: Vec<u16> = text.encode_utf16().take(60).collect();
    let hdc = GetDC(label);
    let old = SelectObject(hdc, font);
    let mut size: SIZE = zeroed();
    GetTextExtentPoint32W(hdc, shown.as_ptr(), shown.len() as i32, &mut size);
    SelectObject(hdc, old);
    ReleaseDC(label, hdc);
    // A rounded plate with a small pointer under its middle.
    let (width, plate, tip) = (size.cx + px(22), size.cy + px(10), px(6));
    let mut dock_rect: RECT = zeroed();
    GetWindowRect(dock_window, &mut dock_rect);
    let left = (dock_rect.left + middle - width / 2).clamp(0, (screen - width).max(0));
    let top = dock_rect.top + px(8) - plate - tip;
    SetWindowPos(label, HWND_TOPMOST, left, top, width, plate + tip, SWP_NOACTIVATE);
    let shape = CreateRoundRectRgn(0, 0, width + 1, plate + 1, px(10), px(10));
    let at = (dock_rect.left + middle - left).clamp(px(12), (width - px(12)).max(px(12)));
    let points = [POINT { x: at - tip, y: plate - 1 }, POINT { x: at + tip, y: plate - 1 }, POINT { x: at, y: plate + tip }];
    let pointer = CreatePolygonRgn(points.as_ptr(), 3, 2);
    CombineRgn(shape, shape, pointer, RGN_OR);
    DeleteObject(pointer as HGDIOBJ);
    // The window owns the region from here on.
    SetWindowRgn(label, shape, 1);
    ShowWindow(label, SW_SHOWNOACTIVATE);
    InvalidateRect(label, null(), 0);
}

unsafe fn slot_at(lparam: LPARAM) -> Option<Slot> {
    let x = (lparam & 0xFFFF) as i16 as f32;
    let screen = GetSystemMetrics(SM_CXSCREEN);
    with_dock(|dock| dock.row(screen).iter().find(|cell| x >= cell.left && x < cell.left + cell.width).and_then(|cell| cell.slot))
        .flatten()
}

/// Let the icons grow or shrink a step; true while there is more to do.
fn step() -> bool {
    with_dock(|dock| {
        let goal = if dock.inside { 1.0 } else { 0.0 };
        dock.power += (goal - dock.power) * 0.34;
        if (goal - dock.power).abs() < 0.01 {
            dock.power = goal;
            dock.animating = false;
        }
        dock.animating
    })
    .unwrap_or(false)
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        // Clicking the dock must not take the focus away from the application.
        WM_MOUSEACTIVATE => MA_NOACTIVATE,
        WM_MOUSEMOVE => {
            let x = (lparam & 0xFFFF) as i16 as f32;
            let moved = with_dock(|dock| {
                dock.pointer = x;
                dock.inside = true;
                let track = !std::mem::replace(&mut dock.tracking, true);
                let animate = dock.power < 1.0 && !std::mem::replace(&mut dock.animating, true);
                (track, animate)
            });
            if let Some((track, animate)) = moved {
                if track {
                    let mut event = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    TrackMouseEvent(&mut event);
                }
                if animate {
                    SetTimer(hwnd, ANIMATION, 16, None);
                }
                let slot = slot_at(lparam);
                let changed = with_dock(|dock| std::mem::replace(&mut dock.hover, slot) != slot);
                render();
                if changed == Some(true) {
                    show_label();
                }
            }
            0
        }
        WM_MOUSELEAVE => {
            let animate = with_dock(|dock| {
                dock.tracking = false;
                dock.inside = false;
                dock.hover = None;
                dock.power > 0.0 && !std::mem::replace(&mut dock.animating, true)
            });
            if animate == Some(true) {
                SetTimer(hwnd, ANIMATION, 16, None);
            }
            show_label();
            0
        }
        WM_TIMER if wparam == ANIMATION => {
            if !step() {
                KillTimer(hwnd, ANIMATION);
            }
            render();
            0
        }
        WM_LBUTTONUP => {
            match slot_at(lparam) {
                Some(Slot::Pinned(index)) => {
                    let pin = with_dock(|dock| dock.pins.get(index).map(|pin| (pin.path.clone(), pin.arguments))).flatten();
                    if let Some((path, arguments)) = pin {
                        bar::open(&path.to_string_lossy(), arguments);
                    }
                }
                Some(Slot::Window(index)) => {
                    let target = with_dock(|dock| dock.windows.get(index).map(|open| open.hwnd)).flatten();
                    if let Some(target) = target {
                        bar::toggle_task(target);
                    }
                }
                Some(Slot::Desktop) => {
                    PostMessageW(native_bar::tray(), WM_COMMAND, bar::TOGGLE_DESKTOP, 0);
                }
                None => {}
            }
            0
        }
        WM_RBUTTONUP => {
            let target = match slot_at(lparam) {
                Some(Slot::Window(index)) => with_dock(|dock| dock.windows.get(index).map(|open| open.hwnd)).flatten(),
                _ => None,
            };
            with_dock(|dock| dock.hover = None);
            show_label();
            match target {
                Some(target) => bar::task_menu(hwnd, target),
                None => bar::bar_menu(hwnd),
            }
            0
        }
        WM_DOCKBAR => {
            match wparam {
                ABN_POSCHANGED => place(),
                // A full-screen application or game goes over the dock.
                ABN_FULLSCREENAPP => {
                    let order = if lparam != 0 { HWND_BOTTOM } else { HWND_TOPMOST };
                    SetWindowPos(hwnd, order, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    if let Some(glass) = with_dock(|dock| dock.glass).filter(|glass| !glass.is_null()) {
                        SetWindowPos(glass, hwnd, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    }
                }
                _ => {}
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// The glass paints nothing but black, which the blur shows through.
unsafe extern "system" fn glass_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut client: RECT = zeroed();
            GetClientRect(hwnd, &mut client);
            theme::fill(hdc, &client, 0);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => MA_NOACTIVATE,
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn label_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut client: RECT = zeroed();
            GetClientRect(hwnd, &mut client);
            theme::fill(hdc, &client, theme::rgb(232, 232, 240));
            if let Some((font, text, tip)) =
                with_dock(|dock| (dock.font, dock.label_text.clone(), dock.px(6))).filter(|(_, text, _)| !text.is_empty())
            {
                let old = SelectObject(hdc, font);
                SetBkMode(hdc, TRANSPARENT as _);
                SetTextColor(hdc, theme::rgb(30, 30, 38));
                let shown: Vec<u16> = text.encode_utf16().take(60).collect();
                let mut plate = RECT { bottom: client.bottom - tip, ..client };
                DrawTextW(hdc, shown.as_ptr(), shown.len() as i32, &mut plate, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                SelectObject(hdc, old);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => MA_NOACTIVATE,
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Create the dock, if there is none yet.
pub fn start() {
    thread_local! {
        static DRAWING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    unsafe {
        if !window().is_null() {
            return;
        }
        if !DRAWING.with(|started| started.replace(true)) {
            let input = StartupInput { version: 1, callback: null(), no_thread: 0, no_codecs: 0 };
            let mut token = 0usize;
            GdiplusStartup(&mut token, &input, null_mut());
        }
        let instance = GetModuleHandleW(null());
        for (name, procedure) in [(CLASS_NAME, wnd_proc as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT), (LABEL_CLASS, label_proc), (GLASS_CLASS, glass_proc)] {
            let class_name = wide(name);
            let mut class: WNDCLASSEXW = zeroed();
            class.cbSize = size_of::<WNDCLASSEXW>() as u32;
            class.lpfnWndProc = Some(procedure);
            class.hInstance = instance;
            class.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            class.lpszClassName = class_name.as_ptr();
            // Fails harmlessly from the second time on.
            RegisterClassExW(&class);
        }
        let make = |class: &str, extra: u32| {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | extra,
                wide(class).as_ptr(),
                wide("SnazzyShell Dock").as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            )
        };
        // Every pixel of the dock has its own see-through value.
        let hwnd = make(CLASS_NAME, WS_EX_LAYERED);
        if hwnd.is_null() {
            return;
        }
        let label = make(LABEL_CLASS, 0);
        let mut glass = make(GLASS_CLASS, 0);
        if !glass.is_null() && !frost(glass) {
            DestroyWindow(glass);
            glass = null_mut();
        }
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let font = CreateFontW(-((9 * dpi + 36) / 72), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr());
        // Loading icons can take a while and must not hold the state.
        let pins = load_pins();
        DOCK_WINDOW.with(|cell| cell.set(hwnd));
        DOCK.with(|cell| {
            *cell.borrow_mut() = Some(Dock {
                hwnd,
                label,
                glass,
                glass_at: (0, 0, 0, 0),
                dpi,
                font,
                pins,
                windows: Vec::new(),
                hover: None,
                pointer: 0.0,
                inside: false,
                power: 0.0,
                animating: false,
                tracking: false,
                strip: (0, 0, 0, 0),
                size: (0, 0),
                label_text: String::new(),
            })
        });
        let mut data = appbar_data(hwnd);
        data.uCallbackMessage = WM_DOCKBAR;
        native_bar::appbar_message(ABM_NEW, &mut data);
        place();
        if !glass.is_null() {
            ShowWindow(glass, SW_SHOWNOACTIVATE);
        }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

/// Remove the dock and give its strip of the screen back.
pub fn stop() {
    unsafe {
        let Some(dock) = DOCK.with(|cell| cell.try_borrow_mut().ok().and_then(|mut dock| dock.take())) else {
            return;
        };
        DOCK_WINDOW.with(|cell| cell.set(null_mut()));
        native_bar::appbar_message(ABM_REMOVE, &mut appbar_data(dock.hwnd));
        KillTimer(dock.hwnd, ANIMATION);
        DestroyWindow(dock.label);
        if !dock.glass.is_null() {
            DestroyWindow(dock.glass);
        }
        DestroyWindow(dock.hwnd);
        DeleteObject(dock.font as HGDIOBJ);
    }
}
