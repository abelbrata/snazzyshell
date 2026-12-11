//! Files: a small file browser in the look of the Dock style. A sidebar of
//! places, a toolbar with back, forward and up, and the folder's contents
//! as a grid of icons or as a list. It opens folders and files; it does not
//! copy, move, rename or delete anything.
//!
//! It runs in a process of its own, started with `--files [folder]`.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AlphaBlend, GetObjectW, IntersectClipRect, RestoreDC, SaveDC, ScreenToClient, BITMAP, BLENDFUNCTION, HBITMAP,
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, GetStockObject, InvalidateRect,
    LineTo, MoveToEx, RoundRect, SelectObject, SetBkMode, SetTextColor, DT_CALCRECT, DT_CENTER,
    DT_EDITCONTROL, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    DT_WORDBREAK, HDC, HFONT, NULL_PEN, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, SetProcessDpiAwarenessContext};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
use windows_sys::Win32::UI::Shell::{
    SHGetFileInfoW, SHGetFolderPathW, SHGetStockIconInfo, ShellExecuteW, SHFILEINFOW, SHSTOCKICONINFO,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetClientRect, GetCursorPos, GetMessageW, LoadCursorW, PostQuitMessage, RegisterClassExW,
    SetWindowTextW, ShowWindow, TrackPopupMenu, TranslateMessage, CS_DBLCLKS, CW_USEDEFAULT,
    IDC_ARROW, MF_SEPARATOR, MF_STRING, MSG, SW_SHOWNORMAL, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_CHAR, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONUP, WM_SIZE, WM_SYSKEYDOWN, WNDCLASSEXW,
    WS_OVERLAPPEDWINDOW,
};

use crate::theme::{fill, rgb};
use crate::util::{from_wide, wide};

const CLASS_NAME: &str = "SnazzyShell.Files";
const SHGFI_SYSICONINDEX: u32 = 0x4000;
const SHGSI_ICON: u32 = 0x100;
const SIID_FOLDER: i32 = 3;
/// The system's lists of 16-unit and 48-unit icons.
const SHIL_SMALL: i32 = 1;
const SHIL_EXTRALARGE: i32 = 2;
const IID_IMAGE_LIST: GUID =
    GUID { data1: 0x46EB_5926, data2: 0x582E, data3: 0x4017, data4: [0x9F, 0xDF, 0xE8, 0x99, 0x8D, 0xAA, 0x09, 0x50] };
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
const VK_BACK: usize = 0x08;
const VK_RETURN: usize = 0x0D;
const VK_LEFT: usize = 0x25;
const VK_UP: usize = 0x26;
const VK_RIGHT: usize = 0x27;
const VK_DOWN: usize = 0x28;
const VK_F5: usize = 0x74;
const VK_MENU: i32 = 0x12;

// Sizes in 1/96 inch.
const TOOLBAR: i32 = 46;
const SIDEBAR: i32 = 184;
const PATH_BAR: i32 = 26;
const PLACE_ROW: i32 = 28;
const CELL_WIDTH: i32 = 108;
const CELL_HEIGHT: i32 = 104;
const LIST_ROW: i32 = 26;
const LIST_HEAD: i32 = 26;
const BUTTON: i32 = 28;
const COLUMN_WIDTH: i32 = 210;
const COLUMN_ROW: i32 = 24;
const PREVIEW_WIDTH: i32 = 270;
const PREVIEW_PICTURE: i32 = 210;
const IID_IMAGE_FACTORY: GUID =
    GUID { data1: 0xBCC1_8B79, data2: 0xBA16, data3: 0x442F, data4: [0x80, 0xC4, 0x8A, 0x59, 0xC3, 0x0C, 0x46, 0x3B] };

const PAPER: u32 = rgb(255, 255, 255);
const PANEL: u32 = rgb(236, 236, 241);
const EDGE: u32 = rgb(214, 214, 222);
const INK: u32 = rgb(30, 30, 36);
const FAINT: u32 = rgb(128, 128, 138);
const BLUE: u32 = rgb(52, 120, 246);
const PILL: u32 = rgb(218, 218, 226);

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *const c_void, model: u32) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn SHCreateItemFromParsingName(path: *const u16, context: *mut c_void, id: *const GUID, out: *mut *mut c_void) -> i32;
    fn SHGetImageList(list: i32, id: *const GUID, out: *mut *mut c_void) -> i32;
}

#[link(name = "comctl32")]
extern "system" {
    fn ImageList_Draw(list: *mut c_void, index: i32, hdc: HDC, x: i32, y: i32, style: u32) -> i32;
    fn ImageList_GetIconSize(list: *mut c_void, width: *mut i32, height: *mut i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn FileTimeToLocalFileTime(time: *const u64, local: *mut u64) -> i32;
    fn FileTimeToSystemTime(time: *const u64, parts: *mut [u16; 8]) -> i32;
}

struct Entry {
    name: String,
    path: PathBuf,
    folder: bool,
    size: u64,
    /// When it was last changed, as Windows counts time.
    changed: u64,
    /// Its place in the system's icon lists, looked up when first drawn.
    icon: Cell<Option<i32>>,
}

/// A line of the sidebar: a heading, or a place to go to.
struct Place {
    name: String,
    path: Option<PathBuf>,
    icon: Cell<Option<i32>>,
}

/// What a click on the toolbar does.
#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Back,
    Forward,
    Up,
    Icons,
    List,
    Columns,
}

/// One column of the column view: a folder and what is chosen in it.
struct Column {
    path: PathBuf,
    entries: Vec<Entry>,
    selected: Option<usize>,
    scroll: i32,
}

impl Column {
    fn read(path: PathBuf) -> Column {
        Column { entries: read_folder(&path).unwrap_or_default(), path, selected: None, scroll: 0 }
    }
}

/// The picture shown for the file chosen in the column view.
struct Preview {
    path: PathBuf,
    bitmap: HBITMAP,
    width: i32,
    height: i32,
}

/// The picture Windows has for a file: its thumbnail, or else its icon, at
/// most `size` pixels each way. The bitmap may be null.
unsafe fn thumbnail(path: &Path, size: i32) -> (HBITMAP, i32, i32) {
    let mut factory: *mut c_void = null_mut();
    let found = SHCreateItemFromParsingName(wide(&path.to_string_lossy()).as_ptr(), null_mut(), &IID_IMAGE_FACTORY, &mut factory);
    if found < 0 || factory.is_null() {
        return (null_mut(), 0, 0);
    }
    // The interface's functions: three every interface has, then GetImage.
    type Release = unsafe extern "system" fn(*mut c_void) -> u32;
    type GetImage = unsafe extern "system" fn(*mut c_void, SIZE, i32, *mut HBITMAP) -> i32;
    let table = *(factory as *const *const usize);
    let release: Release = std::mem::transmute(*table.add(2));
    let get_image: GetImage = std::mem::transmute(*table.add(3));
    let mut bitmap: HBITMAP = null_mut();
    get_image(factory, SIZE { cx: size, cy: size }, 0, &mut bitmap);
    release(factory);
    let mut info: BITMAP = zeroed();
    if !bitmap.is_null() {
        GetObjectW(bitmap, size_of::<BITMAP>() as i32, &mut info as *mut BITMAP as *mut c_void);
    }
    (bitmap, info.bmWidth, info.bmHeight.abs())
}

unsafe fn entry_icon(entry: &Entry) -> i32 {
    entry.icon.get().unwrap_or_else(|| {
        let found = icon_index(&entry.path);
        entry.icon.set(Some(found));
        found
    })
}

/// Fetch the picture for the chosen file when it is not the one held.
/// Windows may take a while over it, so the browser is not held meanwhile.
unsafe fn refresh_preview() {
    let Some((want, have, size, hwnd)) = with_browser(|browser| {
        (browser.preview_target(), browser.preview.as_ref().map(|preview| preview.path.clone()), browser.px(PREVIEW_PICTURE), browser.hwnd)
    }) else {
        return;
    };
    if want == have {
        return;
    }
    let fresh = want.map(|path| {
        let (bitmap, width, height) = thumbnail(&path, size);
        Preview { path, bitmap, width, height }
    });
    with_browser(|browser| {
        if let Some(old) = browser.preview.take() {
            DeleteObject(old.bitmap);
        }
        browser.preview = fresh;
    });
    InvalidateRect(hwnd, null(), 0);
}

struct Browser {
    hwnd: HWND,
    dpi: i32,
    font: HFONT,
    bold: HFONT,
    small: HFONT,
    large_icons: *mut c_void,
    small_icons: *mut c_void,
    path: PathBuf,
    entries: Vec<Entry>,
    /// False when the folder could not be read.
    readable: bool,
    selected: Option<usize>,
    scroll: i32,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    list: bool,
    /// The column view: each folder on the way down beside the last.
    columns: bool,
    trail: Vec<Column>,
    /// The column the keys work in.
    focus: usize,
    /// How far the columns are moved to the left.
    slide: i32,
    preview: Option<Preview>,
    places: Vec<Place>,
}

thread_local! {
    static BROWSER: RefCell<Option<Browser>> = const { RefCell::new(None) };
}

/// Run `f` on the browser. None while it is in use further up the call
/// stack. Never start a dialog or a menu inside `f`.
fn with_browser<R>(f: impl FnOnce(&mut Browser) -> R) -> Option<R> {
    BROWSER.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

unsafe fn icon_index(path: &Path) -> i32 {
    let mut info: SHFILEINFOW = zeroed();
    SHGetFileInfoW(wide(&path.to_string_lossy()).as_ptr(), 0, &mut info, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX);
    info.iIcon
}

unsafe fn image_list(which: i32) -> *mut c_void {
    let mut list: *mut c_void = null_mut();
    SHGetImageList(which, &IID_IMAGE_LIST, &mut list);
    list
}

unsafe fn known_folder(id: i32) -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    if SHGetFolderPathW(null_mut(), id, null_mut(), 0, buf.as_mut_ptr()) != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
    let path = PathBuf::from(from_wide(&buf, len));
    path.is_dir().then_some(path)
}

/// The sidebar: the user's own folders, then the drives.
unsafe fn places() -> Vec<Place> {
    let place = |name: &str, path: PathBuf| Place { name: name.to_owned(), path: Some(path), icon: Cell::new(None) };
    let heading = |name: &str| Place { name: name.to_owned(), path: None, icon: Cell::new(None) };
    let mut list = vec![heading("Favourites")];
    let home = known_folder(0x28);
    // Desktop, Documents, Pictures, Music, Videos, by the numbers Windows gives them.
    for (name, id) in [("Desktop", 0x10), ("Documents", 0x05)] {
        if let Some(path) = known_folder(id) {
            list.push(place(name, path));
        }
    }
    if let Some(downloads) = home.as_ref().map(|home| home.join("Downloads")).filter(|path| path.is_dir()) {
        list.push(place("Downloads", downloads));
    }
    for (name, id) in [("Pictures", 0x27), ("Music", 0x0D), ("Videos", 0x0E)] {
        if let Some(path) = known_folder(id) {
            list.push(place(name, path));
        }
    }
    if let Some(home) = home {
        list.push(place("Home", home));
    }
    list.push(heading("Locations"));
    let drives = GetLogicalDrives();
    for letter in 0..26u8 {
        if drives & (1 << letter) != 0 {
            let name = format!("{}:", (b'A' + letter) as char);
            list.push(place(&format!("Disk {name}"), PathBuf::from(format!("{name}\\"))));
        }
    }
    list
}

fn read_folder(path: &Path) -> Option<Vec<Entry>> {
    let mut entries: Vec<Entry> = std::fs::read_dir(path)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let data = entry.metadata().ok()?;
            if data.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 {
                return None;
            }
            Some(Entry {
                name: entry.file_name().to_string_lossy().into_owned(),
                path: entry.path(),
                folder: data.is_dir(),
                size: data.file_size(),
                changed: data.last_write_time(),
                icon: Cell::new(None),
            })
        })
        .collect();
    // Folders first, then by name without regard to case.
    entries.sort_by_cached_key(|entry| (!entry.folder, entry.name.to_lowercase()));
    Some(entries)
}

fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

fn date_text(time: u64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let mut local = 0u64;
    // Year, month, day of week, day, hour, minute, second, millisecond.
    let mut parts = [0u16; 8];
    unsafe {
        if FileTimeToLocalFileTime(&time, &mut local) == 0 || FileTimeToSystemTime(&local, &mut parts) == 0 {
            return String::new();
        }
    }
    let month = MONTHS.get(parts[1].wrapping_sub(1) as usize).copied().unwrap_or("");
    format!("{} {} {}, {:02}.{:02}", parts[3], month, parts[0], parts[4], parts[5])
}

unsafe fn rounded(hdc: HDC, r: &RECT, radius: i32, color: u32) {
    let brush = CreateSolidBrush(color);
    let old_brush = SelectObject(hdc, brush);
    let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
    RoundRect(hdc, r.left, r.top, r.right + 1, r.bottom + 1, radius, radius);
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_brush);
    DeleteObject(brush);
}

unsafe fn stroke(hdc: HDC, points: &[(i32, i32)], width: i32, color: u32) {
    let pen = CreatePen(PS_SOLID as _, width, color);
    let old = SelectObject(hdc, pen);
    MoveToEx(hdc, points[0].0, points[0].1, null_mut());
    for &(x, y) in &points[1..] {
        LineTo(hdc, x, y);
    }
    SelectObject(hdc, old);
    DeleteObject(pen);
}

unsafe fn text(hdc: HDC, words: &str, r: &RECT, format: u32) {
    let words: Vec<u16> = words.encode_utf16().collect();
    let mut r = *r;
    DrawTextW(hdc, words.as_ptr(), words.len() as i32, &mut r, format | DT_NOPREFIX);
}

impl Browser {
    fn px(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }

    unsafe fn make_fonts(&mut self) {
        for font in [self.font, self.bold, self.small] {
            if !font.is_null() {
                DeleteObject(font);
            }
        }
        let make = |points: i32, weight: i32| {
            CreateFontW(-((points * self.dpi + 36) / 72), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr())
        };
        self.font = make(9, 400);
        self.bold = make(11, 600);
        self.small = make(8, 600);
    }

    fn client(&self) -> RECT {
        let mut r: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(self.hwnd, &mut r) };
        r
    }

    /// Where the folder's contents are shown.
    fn content(&self) -> RECT {
        let c = self.client();
        RECT { left: self.px(SIDEBAR), top: self.px(TOOLBAR), right: c.right, bottom: c.bottom - self.px(PATH_BAR) }
    }

    fn columns(&self) -> usize {
        let content = self.content();
        ((content.right - content.left - self.px(12)) / self.px(CELL_WIDTH)).max(1) as usize
    }

    /// Where an entry is, in the window, with the scrolling taken in.
    fn entry_rect(&self, index: usize) -> RECT {
        let content = self.content();
        if self.list {
            let top = content.top + self.px(LIST_HEAD) + index as i32 * self.px(LIST_ROW) - self.scroll;
            return RECT { left: content.left + self.px(8), top, right: content.right - self.px(8), bottom: top + self.px(LIST_ROW) };
        }
        let columns = self.columns();
        let left = content.left + self.px(10) + (index % columns) as i32 * self.px(CELL_WIDTH);
        let top = content.top + self.px(10) + (index / columns) as i32 * self.px(CELL_HEIGHT) - self.scroll;
        RECT { left, top, right: left + self.px(CELL_WIDTH), bottom: top + self.px(CELL_HEIGHT) }
    }

    /// How far the contents can be scrolled.
    fn scroll_limit(&self) -> i32 {
        let content = self.content();
        let height = if self.list {
            self.px(LIST_HEAD) + self.entries.len() as i32 * self.px(LIST_ROW) + self.px(8)
        } else {
            let rows = self.entries.len().div_ceil(self.columns()) as i32;
            rows * self.px(CELL_HEIGHT) + self.px(20)
        };
        (height - (content.bottom - content.top)).max(0)
    }

    fn entry_at(&self, x: i32, y: i32) -> Option<usize> {
        let content = self.content();
        if self.columns || x < content.left || y < content.top || y >= content.bottom {
            return None;
        }
        (0..self.entries.len()).find(|&index| {
            let r = self.entry_rect(index);
            x >= r.left && x < r.right && y >= r.top && y < r.bottom
        })
    }

    /// The buttons of the toolbar with their places.
    fn tools(&self) -> Vec<(Tool, RECT)> {
        let size = self.px(BUTTON);
        let top = (self.px(TOOLBAR) - size) / 2;
        let at = |left: i32| RECT { left, top, right: left + size, bottom: top + size };
        let start = self.px(SIDEBAR) + self.px(12);
        let end = self.client().right - self.px(12);
        vec![
            (Tool::Back, at(start)),
            (Tool::Forward, at(start + size + self.px(2))),
            (Tool::Up, at(start + size * 2 + self.px(8))),
            (Tool::Icons, at(end - size * 3 - self.px(4))),
            (Tool::List, at(end - size * 2 - self.px(2))),
            (Tool::Columns, at(end - size)),
        ]
    }

    fn place_rect(&self, index: usize) -> RECT {
        let top = self.px(10) + index as i32 * self.px(PLACE_ROW);
        RECT { left: self.px(8), top, right: self.px(SIDEBAR) - self.px(8), bottom: top + self.px(PLACE_ROW) }
    }

    /// Show another folder. `remember` keeps the one that is left for Back.
    unsafe fn go(&mut self, path: PathBuf, remember: bool) {
        if remember && path != self.path {
            self.back.push(self.path.clone());
            self.forward.clear();
        }
        self.path = path;
        self.reload();
    }

    unsafe fn reload(&mut self) {
        let read = read_folder(&self.path);
        self.readable = read.is_some();
        self.entries = read.unwrap_or_default();
        self.selected = None;
        self.scroll = 0;
        let name = match self.path.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => self.path.to_string_lossy().trim_end_matches('\\').to_owned(),
        };
        SetWindowTextW(self.hwnd, wide(&name).as_ptr());
        if self.columns {
            self.trail = vec![Column::read(self.path.clone())];
            self.focus = 0;
            self.slide = 0;
        }
        InvalidateRect(self.hwnd, null(), 0);
    }

    unsafe fn step_back(&mut self) {
        if let Some(path) = self.back.pop() {
            self.forward.push(self.path.clone());
            self.go(path, false);
        }
    }

    unsafe fn step_forward(&mut self) {
        if let Some(path) = self.forward.pop() {
            self.back.push(self.path.clone());
            self.go(path, false);
        }
    }

    unsafe fn step_up(&mut self) {
        if let Some(parent) = self.path.parent().map(Path::to_path_buf) {
            self.go(parent, true);
        }
    }

    /// Select an entry and bring it into view.
    unsafe fn select(&mut self, index: usize) {
        self.selected = Some(index);
        let content = self.content();
        let r = self.entry_rect(index);
        let head = if self.list { self.px(LIST_HEAD) } else { 0 };
        if r.top < content.top + head {
            self.scroll -= content.top + head - r.top;
        } else if r.bottom > content.bottom {
            self.scroll += r.bottom - content.bottom;
        }
        self.scroll = self.scroll.clamp(0, self.scroll_limit());
        InvalidateRect(self.hwnd, null(), 0);
    }

    /// Change between the icons, the list and the columns.
    unsafe fn set_view(&mut self, list: bool, columns: bool) {
        self.list = list;
        self.columns = columns;
        self.scroll = 0;
        // Either way the folder is read afresh, into what the view needs.
        self.reload();
    }

    /// What Enter or a double click opens.
    fn chosen(&self) -> Option<(PathBuf, bool)> {
        if self.columns {
            // A folder is open already, in the next column.
            return self.preview_target().map(|path| (path, false));
        }
        self.selected.and_then(|index| self.entries.get(index)).map(|entry| (entry.path.clone(), entry.folder))
    }

    /// The file chosen in the column view, which gets a preview.
    fn preview_target(&self) -> Option<PathBuf> {
        if !self.columns {
            return None;
        }
        let column = self.trail.get(self.focus)?;
        let entry = column.entries.get(column.selected?)?;
        (!entry.folder).then(|| entry.path.clone())
    }

    /// How far the columns can be moved to the left.
    fn slide_limit(&self) -> i32 {
        let content = self.content();
        let preview = if self.preview_target().is_some() { self.px(PREVIEW_WIDTH) } else { 0 };
        (self.trail.len() as i32 * self.px(COLUMN_WIDTH) + preview - (content.right - content.left)).max(0)
    }

    /// The column and row at a point of the window.
    fn column_at(&self, x: i32, y: i32) -> Option<(usize, Option<usize>)> {
        let content = self.content();
        if x < content.left || y < content.top || y >= content.bottom {
            return None;
        }
        let index = ((x - content.left + self.slide) / self.px(COLUMN_WIDTH)) as usize;
        let column = self.trail.get(index)?;
        let row = (y - content.top - self.px(4) + column.scroll).div_euclid(self.px(COLUMN_ROW));
        Some((index, (row >= 0 && (row as usize) < column.entries.len()).then_some(row as usize)))
    }

    /// Choose a row of a column: what is to its right goes, and a folder
    /// opens as the next column.
    unsafe fn column_select(&mut self, index: usize, row: Option<usize>) {
        if index >= self.trail.len() {
            return;
        }
        let content = self.content();
        let (height, row_height, pad) = (content.bottom - content.top, self.px(COLUMN_ROW), self.px(4));
        self.trail.truncate(index + 1);
        self.focus = index;
        let column = &mut self.trail[index];
        column.selected = row.filter(|&row| row < column.entries.len());
        let mut folder = column.path.clone();
        let mut opened = None;
        if let Some(row) = column.selected {
            // Keep the row in view.
            let top = pad + row as i32 * row_height;
            if top - pad < column.scroll {
                column.scroll = top - pad;
            } else if top + row_height + pad > column.scroll + height {
                column.scroll = top + row_height + pad - height;
            }
            if column.entries[row].folder {
                opened = Some(column.entries[row].path.clone());
            }
        }
        if let Some(path) = opened {
            self.trail.push(Column::read(path.clone()));
            folder = path;
        }
        self.path = folder;
        let name = match self.path.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => self.path.to_string_lossy().trim_end_matches('\\').to_owned(),
        };
        SetWindowTextW(self.hwnd, wide(&name).as_ptr());
        // Show the newest column, and the preview when there is one.
        self.slide = self.slide_limit();
        InvalidateRect(self.hwnd, null(), 0);
    }

    unsafe fn column_key(&mut self, code: usize) {
        let focus = self.focus.min(self.trail.len().saturating_sub(1));
        let Some(column) = self.trail.get(focus) else { return };
        let (count, selected) = (column.entries.len(), column.selected);
        match code {
            VK_UP | VK_DOWN if count > 0 => {
                let row = match selected {
                    None => 0,
                    Some(row) if code == VK_UP => row.saturating_sub(1),
                    Some(row) => (row + 1).min(count - 1),
                };
                self.column_select(focus, Some(row));
            }
            // Into the folder that is open to the right.
            VK_RIGHT if self.trail.get(focus + 1).is_some_and(|next| !next.entries.is_empty()) => {
                self.column_select(focus + 1, Some(0));
            }
            // Back to the folder this column came from.
            VK_LEFT if focus > 0 => {
                let row = self.trail[focus - 1].selected;
                self.column_select(focus - 1, row);
            }
            _ => {}
        }
    }

    unsafe fn column_wheel(&mut self, x: i32, y: i32, turn: i32, sideways: bool) {
        let step = turn * self.px(60) / 120;
        if sideways {
            self.slide = (self.slide - step).clamp(0, self.slide_limit());
            return;
        }
        let content = self.content();
        let (height, row_height) = (content.bottom - content.top, self.px(COLUMN_ROW));
        let pad = self.px(8);
        if let Some((index, _)) = self.column_at(x, y.clamp(content.top, content.bottom - 1)) {
            let column = &mut self.trail[index];
            let limit = (column.entries.len() as i32 * row_height + pad - height).max(0);
            column.scroll = (column.scroll - step).clamp(0, limit);
        }
    }

    unsafe fn draw_columns(&self, hdc: HDC) {
        let content = self.content();
        let line = (self.dpi / 96).max(1);
        let (width, row_height, icon) = (self.px(COLUMN_WIDTH), self.px(COLUMN_ROW), self.px(16));
        let old = SelectObject(hdc, self.font);
        for (index, column) in self.trail.iter().enumerate() {
            let left = content.left + index as i32 * width - self.slide;
            if left + width < content.left || left > content.right {
                continue;
            }
            let saved = SaveDC(hdc);
            IntersectClipRect(hdc, left.max(content.left), content.top, (left + width).min(content.right), content.bottom);
            for (row, entry) in column.entries.iter().enumerate() {
                let top = content.top + self.px(4) + row as i32 * row_height - column.scroll;
                if top + row_height < content.top || top > content.bottom {
                    continue;
                }
                let r = RECT { left: left + self.px(6), top, right: left + width - self.px(7), bottom: top + row_height };
                let chosen = column.selected == Some(row);
                // Blue where the keys work, grey on the way there.
                let strong = chosen && index == self.focus;
                if strong {
                    rounded(hdc, &r, self.px(8), BLUE);
                } else if chosen {
                    rounded(hdc, &r, self.px(8), PILL);
                }
                ImageList_Draw(self.small_icons, entry_icon(entry), hdc, r.left + self.px(6), (r.top + r.bottom - icon) / 2, 1);
                SetTextColor(hdc, if strong { PAPER } else { INK });
                let name = RECT { left: r.left + self.px(6) + icon + self.px(7), right: r.right - self.px(16), ..r };
                text(hdc, &entry.name, &name, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                if entry.folder {
                    let (x, y, a) = (r.right - self.px(9), (r.top + r.bottom) / 2, self.px(4));
                    stroke(hdc, &[(x - a / 2, y - a), (x + a / 2, y), (x - a / 2, y + a + 1)], self.px(1).max(1), if strong { PAPER } else { FAINT });
                }
            }
            RestoreDC(hdc, saved);
            fill(hdc, &RECT { left: left + width - line, top: content.top, right: left + width, bottom: content.bottom }, EDGE);
        }

        // Beside the last column, the chosen file: its picture and what is known of it.
        let chosen = self.trail.get(self.focus).and_then(|column| column.entries.get(column.selected?)).filter(|entry| !entry.folder);
        if let Some(entry) = chosen {
            let left = content.left + self.trail.len() as i32 * width - self.slide;
            let pane = RECT { left: left + self.px(14), top: content.top, right: left + self.px(PREVIEW_WIDTH) - self.px(14), bottom: content.bottom };
            let saved = SaveDC(hdc);
            IntersectClipRect(hdc, left.max(content.left), content.top, content.right, content.bottom);
            let middle = (pane.left + pane.right) / 2;
            let room = self.px(PREVIEW_PICTURE);
            let mut below = pane.top + self.px(22);
            if let Some(preview) = self.preview.as_ref().filter(|preview| preview.path == entry.path && !preview.bitmap.is_null()) {
                let memory = CreateCompatibleDC(hdc);
                let before = SelectObject(memory, preview.bitmap);
                let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
                AlphaBlend(hdc, middle - preview.width / 2, below, preview.width, preview.height, memory, 0, 0, preview.width, preview.height, blend);
                SelectObject(memory, before);
                DeleteDC(memory);
                below += preview.height.min(room);
            } else {
                below += self.px(48);
            }
            below += self.px(16);
            SelectObject(hdc, self.bold);
            SetTextColor(hdc, INK);
            let words: Vec<u16> = entry.name.encode_utf16().collect();
            let format = DT_CENTER | DT_WORDBREAK | DT_EDITCONTROL | DT_NOPREFIX;
            let mut measured = RECT { top: below, bottom: below, ..pane };
            DrawTextW(hdc, words.as_ptr(), words.len() as i32, &mut measured, format | DT_CALCRECT);
            let mut title = RECT { top: below, bottom: measured.bottom, ..pane };
            DrawTextW(hdc, words.as_ptr(), words.len() as i32, &mut title, format);
            below = measured.bottom + self.px(12);
            SelectObject(hdc, self.font);
            let kind = match entry.path.extension() {
                Some(extension) => format!("{} file", extension.to_string_lossy().to_uppercase()),
                None => "File".to_owned(),
            };
            let split = pane.left + self.px(84);
            for (label, value) in [("Kind", kind), ("Size", size_text(entry.size)), ("Modified", date_text(entry.changed))] {
                let row = RECT { top: below, bottom: below + self.px(20), ..pane };
                SetTextColor(hdc, FAINT);
                text(hdc, label, &RECT { right: split - self.px(5), ..row }, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
                SetTextColor(hdc, INK);
                text(hdc, &value, &RECT { left: split + self.px(5), ..row }, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                below += self.px(20);
            }
            RestoreDC(hdc, saved);
        }
        SelectObject(hdc, old);
    }

    unsafe fn draw(&self, hdc: HDC) {
        let client = self.client();
        let line = (self.dpi / 96).max(1);
        fill(hdc, &client, PAPER);
        SetBkMode(hdc, TRANSPARENT as _);
        self.draw_contents(hdc);

        // The toolbar, over whatever of the contents scrolled under it.
        let toolbar = RECT { left: self.px(SIDEBAR), top: 0, right: client.right, bottom: self.px(TOOLBAR) };
        fill(hdc, &toolbar, PAPER);
        fill(hdc, &RECT { top: toolbar.bottom - line, ..toolbar }, EDGE);
        for (tool, r) in self.tools() {
            let (usable, chosen) = match tool {
                Tool::Back => (!self.back.is_empty(), false),
                Tool::Forward => (!self.forward.is_empty(), false),
                Tool::Up => (self.path.parent().is_some(), false),
                Tool::Icons => (true, !self.list && !self.columns),
                Tool::List => (true, self.list && !self.columns),
                Tool::Columns => (true, self.columns),
            };
            if chosen {
                rounded(hdc, &r, self.px(10), PILL);
            }
            let ink = if usable { rgb(70, 70, 80) } else { rgb(190, 190, 198) };
            let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            let (a, b) = (self.px(5), self.px(3));
            let pen = self.px(2).max(1);
            match tool {
                Tool::Back => stroke(hdc, &[(x + b, y - a), (x - b, y), (x + b, y + a + 1)], pen, ink),
                Tool::Forward => stroke(hdc, &[(x - b, y - a), (x + b, y), (x - b, y + a + 1)], pen, ink),
                Tool::Up => stroke(hdc, &[(x - a, y + b), (x, y - b), (x + a + 1, y + b + 1)], pen, ink),
                Tool::Icons => {
                    for (dx, dy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
                        let (cx, cy) = (x + dx * self.px(4), y + dy * self.px(4));
                        rounded(hdc, &RECT { left: cx - b, top: cy - b, right: cx + b, bottom: cy + b }, self.px(2), ink);
                    }
                }
                Tool::List => {
                    for dy in [-1, 0, 1] {
                        let cy = y + dy * self.px(5);
                        fill(hdc, &RECT { left: x - self.px(7), top: cy - line, right: x + self.px(7), bottom: cy + line }, ink);
                    }
                }
                Tool::Columns => {
                    for dx in [-1, 0, 1] {
                        let cx = x + dx * self.px(5);
                        rounded(hdc, &RECT { left: cx - self.px(2), top: y - self.px(6), right: cx + self.px(1), bottom: y + self.px(6) }, self.px(2), ink);
                    }
                }
            }
        }
        // The folder's name, beside the buttons.
        let tools = self.tools();
        let title = RECT { left: tools[2].1.right + self.px(12), top: 0, right: tools[3].1.left - self.px(12), bottom: self.px(TOOLBAR) - line };
        let old = SelectObject(hdc, self.bold);
        SetTextColor(hdc, INK);
        let name = match self.path.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => self.path.to_string_lossy().trim_end_matches('\\').to_owned(),
        };
        text(hdc, &name, &title, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

        // The path, along the bottom.
        let bar = RECT { left: self.px(SIDEBAR), top: client.bottom - self.px(PATH_BAR), right: client.right, bottom: client.bottom };
        fill(hdc, &bar, rgb(248, 248, 250));
        fill(hdc, &RECT { bottom: bar.top + line, ..bar }, EDGE);
        SelectObject(hdc, self.font);
        SetTextColor(hdc, FAINT);
        let trail: Vec<String> = self.path.iter().map(|part| part.to_string_lossy().trim_end_matches('\\').to_owned()).filter(|part| !part.is_empty()).collect();
        let count = match if self.columns { self.trail.last().map_or(0, |column| column.entries.len()) } else { self.entries.len() } {
            1 => "1 item".to_owned(),
            n => format!("{n} items"),
        };
        let shown = RECT { left: bar.left + self.px(12), right: bar.right - self.px(12), ..bar };
        text(hdc, &count, &shown, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
        let trail_rect = RECT { right: shown.right - self.px(90), ..shown };
        text(hdc, &trail.join("  \u{203A}  "), &trail_rect, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

        // The sidebar.
        let side = RECT { left: 0, top: 0, right: self.px(SIDEBAR), bottom: client.bottom };
        fill(hdc, &side, PANEL);
        fill(hdc, &RECT { left: side.right - line, ..side }, EDGE);
        for (index, place) in self.places.iter().enumerate() {
            let r = self.place_rect(index);
            let Some(path) = &place.path else {
                SelectObject(hdc, self.small);
                SetTextColor(hdc, FAINT);
                text(hdc, &place.name, &RECT { left: r.left + self.px(8), top: r.top + self.px(6), ..r }, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                continue;
            };
            if *path == self.path {
                rounded(hdc, &r, self.px(10), PILL);
            }
            let icon = place.icon.get().unwrap_or_else(|| {
                let found = icon_index(path);
                place.icon.set(Some(found));
                found
            });
            let size = self.px(16);
            ImageList_Draw(self.small_icons, icon, hdc, r.left + self.px(8), (r.top + r.bottom - size) / 2, 1);
            SelectObject(hdc, self.font);
            SetTextColor(hdc, INK);
            let label = RECT { left: r.left + self.px(8) + size + self.px(8), right: r.right - self.px(6), ..r };
            text(hdc, &place.name, &label, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        }
        SelectObject(hdc, old);
    }

    unsafe fn draw_contents(&self, hdc: HDC) {
        if self.columns {
            return self.draw_columns(hdc);
        }
        let content = self.content();
        let old = SelectObject(hdc, self.font);
        if self.entries.is_empty() {
            SetTextColor(hdc, FAINT);
            let words = if self.readable { "This folder is empty" } else { "This folder can't be opened" };
            text(hdc, words, &content, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(hdc, old);
            return;
        }
        let icon_of = |entry: &Entry| {
            entry.icon.get().unwrap_or_else(|| {
                let found = icon_index(&entry.path);
                entry.icon.set(Some(found));
                found
            })
        };
        if self.list {
            let (date_width, size_width) = (self.px(170), self.px(90));
            for (index, entry) in self.entries.iter().enumerate() {
                let r = self.entry_rect(index);
                if r.bottom < content.top || r.top > content.bottom {
                    continue;
                }
                let chosen = self.selected == Some(index);
                if chosen {
                    rounded(hdc, &r, self.px(8), BLUE);
                } else if index % 2 == 1 {
                    rounded(hdc, &r, self.px(8), rgb(246, 246, 249));
                }
                let size = self.px(16);
                ImageList_Draw(self.small_icons, icon_of(entry), hdc, r.left + self.px(8), (r.top + r.bottom - size) / 2, 1);
                SetTextColor(hdc, if chosen { PAPER } else { INK });
                let name = RECT { left: r.left + self.px(8) + size + self.px(8), right: r.right - date_width - size_width - self.px(8), ..r };
                text(hdc, &entry.name, &name, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                SetTextColor(hdc, if chosen { PAPER } else { FAINT });
                let date = RECT { left: name.right + self.px(8), right: r.right - size_width, ..r };
                text(hdc, &date_text(entry.changed), &date, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                let amount = if entry.folder { "--".to_owned() } else { size_text(entry.size) };
                text(hdc, &amount, &RECT { left: date.right, right: r.right - self.px(10), ..r }, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
            }
            // The headings stay put while the rows scroll.
            let line = (self.dpi / 96).max(1);
            let head = RECT { bottom: content.top + self.px(LIST_HEAD), ..content };
            fill(hdc, &head, PAPER);
            fill(hdc, &RECT { top: head.bottom - line, ..head }, EDGE);
            SelectObject(hdc, self.small);
            SetTextColor(hdc, FAINT);
            let row = RECT { left: content.left + self.px(8), right: content.right - self.px(8), ..head };
            text(hdc, "Name", &RECT { left: row.left + self.px(32), ..row }, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
            text(hdc, "Date Modified", &RECT { left: row.right - date_width - size_width, ..row }, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
            text(hdc, "Size", &RECT { right: row.right - self.px(10), ..row }, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
            SelectObject(hdc, old);
            return;
        }
        let (mut icon_width, mut icon_height) = (self.px(48), self.px(48));
        ImageList_GetIconSize(self.large_icons, &mut icon_width, &mut icon_height);
        for (index, entry) in self.entries.iter().enumerate() {
            let r = self.entry_rect(index);
            if r.bottom < content.top || r.top > content.bottom {
                continue;
            }
            let chosen = self.selected == Some(index);
            let middle = (r.left + r.right) / 2;
            let icon_top = r.top + self.px(6);
            if chosen {
                let plate = RECT { left: middle - icon_width / 2 - self.px(5), top: icon_top - self.px(4), right: middle + icon_width / 2 + self.px(5), bottom: icon_top + icon_height + self.px(4) };
                rounded(hdc, &plate, self.px(10), rgb(226, 226, 234));
            }
            ImageList_Draw(self.large_icons, icon_of(entry), hdc, middle - icon_width / 2, icon_top, 1);
            // The name, on up to two lines, with a blue plate when chosen.
            let room = RECT { left: r.left + self.px(4), top: icon_top + icon_height + self.px(6), right: r.right - self.px(4), bottom: r.bottom };
            let format = DT_CENTER | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS | DT_NOPREFIX;
            let words: Vec<u16> = entry.name.encode_utf16().collect();
            if chosen {
                let mut measured = room;
                DrawTextW(hdc, words.as_ptr(), words.len() as i32, &mut measured, format | DT_CALCRECT);
                let width = (measured.right - measured.left).min(room.right - room.left);
                let height = (measured.bottom - measured.top).min(room.bottom - room.top);
                let plate = RECT { left: middle - width / 2 - self.px(5), top: room.top - self.px(1), right: middle + width / 2 + self.px(5), bottom: room.top + height + self.px(1) };
                rounded(hdc, &plate, self.px(8), BLUE);
            }
            SetTextColor(hdc, if chosen { PAPER } else { INK });
            let mut label = room;
            DrawTextW(hdc, words.as_ptr(), words.len() as i32, &mut label, format);
        }
        SelectObject(hdc, old);
    }
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let buffer = CreateCompatibleDC(hdc);
    let bitmap = CreateCompatibleBitmap(hdc, client.right.max(1), client.bottom.max(1));
    let old = SelectObject(buffer, bitmap);
    with_browser(|browser| browser.draw(buffer));
    BitBlt(hdc, 0, 0, client.right, client.bottom, buffer, 0, 0, SRCCOPY);
    SelectObject(buffer, old);
    DeleteObject(bitmap);
    DeleteDC(buffer);
    EndPaint(hwnd, &ps);
}

/// Open what is selected: a folder in this window, a file with its program.
unsafe fn open_selected() {
    let chosen = with_browser(|browser| browser.chosen());
    match chosen.flatten() {
        Some((path, true)) => {
            with_browser(|browser| browser.go(path, true));
        }
        // Starting a program can take a while and must not hold the browser.
        Some((path, false)) => {
            ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(&path.to_string_lossy()).as_ptr(), null(), null(), SW_SHOWNORMAL);
        }
        None => {}
    }
}

/// The menu of a right click: on an entry, or on the folder itself.
unsafe fn context_menu(hwnd: HWND, x: i32, y: i32) {
    let Some((target, folder)) = with_browser(|browser| {
        let over = browser.entry_at(x, y);
        if over.is_some() {
            browser.selected = over;
        }
        match over.and_then(|index| browser.entries.get(index)) {
            Some(entry) => (entry.path.clone(), false),
            None => (browser.path.clone(), true),
        }
    }) else {
        return;
    };
    InvalidateRect(hwnd, null(), 0);
    let menu = CreatePopupMenu();
    if !folder {
        AppendMenuW(menu, MF_STRING, 1, wide("Open").as_ptr());
    }
    AppendMenuW(menu, MF_STRING, 2, wide("Show in Windows Explorer").as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, 3, wide("Refresh").as_ptr());
    let mut at: POINT = zeroed();
    GetCursorPos(&mut at);
    let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, 0, hwnd, null());
    DestroyMenu(menu);
    match picked {
        1 => open_selected(),
        2 => {
            let argument = if folder { format!("\"{}\"", target.display()) } else { format!("/select,\"{}\"", target.display()) };
            ShellExecuteW(null_mut(), wide("open").as_ptr(), wide("explorer.exe").as_ptr(), wide(&argument).as_ptr(), null(), SW_SHOWNORMAL);
        }
        3 => {
            with_browser(|browser| browser.reload());
        }
        _ => {}
    }
}

unsafe fn key(code: usize, alt: bool) {
    let moved = with_browser(|browser| {
        if browser.columns && !alt && matches!(code, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) {
            browser.column_key(code);
            return false;
        }
        let count = browser.entries.len();
        let step = if browser.list { 1 } else { browser.columns() };
        let to = |from: Option<usize>, by: isize| -> Option<usize> {
            if count == 0 {
                return None;
            }
            let Some(from) = from else { return Some(0) };
            let next = from as isize + by;
            Some(if next < 0 || next >= count as isize { from } else { next as usize })
        };
        let target = match (code, alt) {
            (VK_LEFT, true) => {
                browser.step_back();
                return false;
            }
            (VK_RIGHT, true) => {
                browser.step_forward();
                return false;
            }
            (VK_UP, true) | (VK_BACK, _) => {
                browser.step_up();
                return false;
            }
            (VK_F5, _) => {
                browser.reload();
                return false;
            }
            (VK_RETURN, _) => return true,
            (VK_LEFT, _) if !browser.list => to(browser.selected, -1),
            (VK_RIGHT, _) if !browser.list => to(browser.selected, 1),
            (VK_UP, _) => to(browser.selected, -(step as isize)),
            (VK_DOWN, _) => to(browser.selected, step as isize),
            _ => None,
        };
        if let Some(index) = target {
            browser.select(index);
        }
        false
    });
    if moved == Some(true) {
        open_selected();
    }
    refresh_preview();
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let point = || ((lparam & 0xFFFF) as i16 as i32, ((lparam >> 16) & 0xFFFF) as i16 as i32);
    match msg {
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            with_browser(|browser| {
                browser.scroll = browser.scroll.clamp(0, browser.scroll_limit());
                browser.slide = browser.slide.clamp(0, browser.slide_limit());
            });
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_DPICHANGED => {
            with_browser(|browser| {
                browser.dpi = (wparam & 0xFFFF) as i32;
                browser.make_fonts();
            });
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEWHEEL => {
            let turn = ((wparam >> 16) & 0xFFFF) as i16 as i32;
            // The wheel's place is told in screen coordinates.
            let (x, y) = point();
            let mut at = POINT { x, y };
            ScreenToClient(hwnd, &mut at);
            with_browser(|browser| {
                if browser.columns {
                    browser.column_wheel(at.x, at.y, turn, wparam & 0x4 != 0);
                } else {
                    browser.scroll = (browser.scroll - turn * browser.px(60) / 120).clamp(0, browser.scroll_limit());
                }
            });
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point();
            with_browser(|browser| {
                if let Some((tool, _)) = browser.tools().into_iter().find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom) {
                    match tool {
                        Tool::Back => browser.step_back(),
                        Tool::Forward => browser.step_forward(),
                        Tool::Up => browser.step_up(),
                        Tool::Icons | Tool::List | Tool::Columns => browser.set_view(tool == Tool::List, tool == Tool::Columns),
                    }
                } else if x < browser.px(SIDEBAR) {
                    let place = (0..browser.places.len()).find(|&index| {
                        let r = browser.place_rect(index);
                        y >= r.top && y < r.bottom
                    });
                    if let Some(path) = place.and_then(|index| browser.places[index].path.clone()) {
                        browser.go(path, true);
                    }
                } else if browser.columns {
                    if let Some((index, row)) = browser.column_at(x, y) {
                        browser.column_select(index, row);
                    }
                } else {
                    browser.selected = browser.entry_at(x, y);
                }
            });
            refresh_preview();
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = point();
            let on_entry = with_browser(|browser| {
                if browser.columns {
                    matches!(browser.column_at(x, y), Some((_, Some(_))))
                } else {
                    browser.entry_at(x, y).is_some()
                }
            });
            if on_entry == Some(true) {
                open_selected();
            }
            0
        }
        WM_RBUTTONUP => {
            let (x, y) = point();
            if with_browser(|browser| x >= browser.px(SIDEBAR) && y >= browser.px(TOOLBAR)) == Some(true) {
                context_menu(hwnd, x, y);
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let alt = GetKeyState(VK_MENU) < 0;
            if msg == WM_SYSKEYDOWN && !matches!(wparam, VK_LEFT | VK_RIGHT | VK_UP) {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            key(wparam, alt);
            0
        }
        // Typing a letter jumps to the first name that starts with it.
        WM_CHAR => {
            if let Some(typed) = char::from_u32(wparam as u32).filter(|c| c.is_alphanumeric()) {
                with_browser(|browser| {
                    if browser.columns {
                        return;
                    }
                    let typed = typed.to_lowercase().next();
                    if let Some(index) = browser.entries.iter().position(|entry| entry.name.chars().next().and_then(|c| c.to_lowercase().next()) == typed) {
                        browser.select(index);
                    }
                });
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

/// Run the file browser until its window is closed. It starts in `folder`,
/// or in the user's own folder when none is given or it is not a folder.
pub fn run(folder: Option<String>) {
    unsafe {
        // Sharp at any display scaling.
        SetProcessDpiAwarenessContext(-4isize as _);
        // Windows makes the previews through COM, one thread at a time.
        CoInitializeEx(null(), 2);
        let start = folder
            .map(PathBuf::from)
            .filter(|path| path.is_dir())
            .or_else(|| known_folder(0x28))
            .unwrap_or_else(|| PathBuf::from("C:\\"));

        let instance = GetModuleHandleW(null());
        let class_name = wide(CLASS_NAME);
        let mut stock: SHSTOCKICONINFO = zeroed();
        stock.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
        SHGetStockIconInfo(SIID_FOLDER, SHGSI_ICON, &mut stock);
        let mut class: WNDCLASSEXW = zeroed();
        class.cbSize = size_of::<WNDCLASSEXW>() as u32;
        class.style = CS_DBLCLKS;
        class.lpfnWndProc = Some(wnd_proc);
        class.hInstance = instance;
        class.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        // Its own icon, or else the picture of a folder.
        let (large, small) = (crate::theme::files_icon(32), crate::theme::files_icon(16));
        class.hIcon = if large.is_null() { stock.hIcon } else { large };
        class.hIconSm = if small.is_null() { stock.hIcon } else { small };
        class.lpszClassName = class_name.as_ptr();
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            wide("Files").as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            960,
            620,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let mut browser = Browser {
            hwnd,
            dpi,
            font: null_mut(),
            bold: null_mut(),
            small: null_mut(),
            large_icons: image_list(SHIL_EXTRALARGE),
            small_icons: image_list(SHIL_SMALL),
            path: start,
            entries: Vec::new(),
            readable: true,
            selected: None,
            scroll: 0,
            back: Vec::new(),
            forward: Vec::new(),
            list: false,
            columns: false,
            trail: Vec::new(),
            focus: 0,
            slide: 0,
            preview: None,
            places: places(),
        };
        browser.make_fonts();
        browser.reload();
        BROWSER.with(|cell| *cell.borrow_mut() = Some(browser));
        ShowWindow(hwnd, SW_SHOWNORMAL);

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
