//! The Start menu, drawn by SnazzyShell itself in the style of a mid-90s
//! desktop: a side banner, large icons at the top level, and cascading
//! submenus that wrap into columns when they are taller than the screen.
//!
//! Each open level is a small window. While the menu is open `show` runs its
//! own message loop and keeps the mouse captured on the bar, so every mouse
//! and key message for the menu passes through that loop.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant, SystemTime};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
    CreatePen, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, GetDC,
    GetTextExtentPoint32W, InvalidateRect, Polygon, ReleaseDC, SelectObject, SetBkMode,
    SetTextColor, ExtTextOutW, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, ETO_CLIPPED, HDC,
    HFONT, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture,
};
use windows_sys::Win32::UI::Shell::{
    ExtractIconExW, SHGetFileInfoW, SHGetStockIconInfo, SHFILEINFOW, SHSTOCKICONINFO,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, DrawIconEx, GetClientRect,
    GetCursorPos, GetMessageW, GetSystemMetrics, KillTimer, PostQuitMessage, RegisterClassExW,
    SetForegroundWindow, SetTimer, ShowWindow, TranslateMessage, DI_NORMAL, HICON, MSG,
    SM_CXSCREEN, SW_SHOWNOACTIVATE, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYFIRST, WM_KEYLAST,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEFIRST, WM_MOUSELAST,
    WM_MOUSEMOVE, WM_PAINT, WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_TIMER, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::settings::Style;
use windows_sys::Win32::Graphics::Gdi::{CreateRoundRectRgn, GetStockObject, RoundRect, SetWindowRgn, NULL_BRUSH, NULL_PEN};
use crate::theme;
use crate::util::wide;

const CLASS_NAME: &str = "SnazzyShell.Menu";
const POLL_TIMER: usize = 2;
const POLL_MS: u32 = 50;
/// How long the pointer rests on an item before its submenu opens or closes.
const HOVER_DELAY: Duration = Duration::from_millis(300);
const MA_NOACTIVATE: LRESULT = 3;
const MAX_DEPTH: usize = 6;
const RECENT_COUNT: usize = 15;

// Sizes in pixels at 100% scaling.
const BORDER: i32 = 3;
const BANNER_WIDTH: i32 = 21;
const LARGE_ROW: i32 = 38;
const LARGE_ICON: i32 = 32;
const SMALL_ROW: i32 = 20;
/// How round the corners of the Dock style's menu are.
const PANEL_CORNER: i32 = 14;
const SMALL_ICON: i32 = 16;
const SEPARATOR: i32 = 9;
const ARROW_ROOM: i32 = 26;

const SHGFI_ICON: u32 = 0x100;
const SHGFI_SMALLICON: u32 = 0x1;
const SHGSI_ICON: u32 = 0x100;
const SHGSI_SMALLICON: u32 = 0x1;
const SIID_FOLDER: i32 = 3;

// The pictures Windows itself keeps for these Start menu entries.
const SHELL_PROGRAMS: i32 = 19;
const SHELL_DOCUMENTS: i32 = 20;
const SHELL_SETTINGS: i32 = 21;
const SHELL_FIND: i32 = 22;
const SHELL_RUN: i32 = 24;
const SHELL_SHUT_DOWN: i32 = 27;
const SHELL_HELP: i32 = 23;
const SHELL_WEB: i32 = 13;
const SHELL_FAVORITES: i32 = 43;
const SHELL_LOG_OFF: i32 = 44;

const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const VK_LEFT: usize = 0x25;
const VK_UP: usize = 0x26;
const VK_RIGHT: usize = 0x27;
const VK_DOWN: usize = 0x28;
const VK_LWIN: u16 = 0x5B;
const VK_S: u16 = 0x53;
const MOUSE_BUTTONS: [i32; 3] = [0x01, 0x02, 0x04];

/// What the user picked.
#[derive(Clone)]
pub enum Choice {
    Nothing,
    /// Open a shortcut or document.
    Launch(PathBuf),
    /// Open a fixed target, with optional parameters.
    Open(&'static str, Option<&'static str>),
    /// Press a key combination.
    Keys(&'static [u16]),
    ShutDown,
    LogOff,
    /// Open SnazzyShell's own settings window.
    ShellSettings,
    /// Start one of SnazzyShell's own games, by its name.
    Game(&'static str),
    /// Say what SnazzyShell is.
    About,
    /// Open SnazzyShell's own file browser.
    Files,
    /// Lock the computer.
    Lock,
    Exit,
}

/// Where the picture next to an entry comes from.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Art {
    None,
    /// SnazzyShell's own mark, drawn rather than loaded.
    Logo,
    /// A picture from the Windows shell library, by index and size.
    Shell(i32, bool),
    Folder,
    /// The file browser's own icon.
    Files,
    /// The icon of a file or shortcut.
    File(PathBuf),
}

enum Kind {
    Action(Choice),
    Menu(Vec<Item>),
    Separator,
    /// Greyed out and not selectable.
    Note,
}

struct Item {
    label: String,
    /// True when `&` in the label marks an underlined letter.
    mnemonic: bool,
    art: Art,
    kind: Kind,
}

impl Item {
    fn selectable(&self) -> bool {
        matches!(self.kind, Kind::Action(_) | Kind::Menu(_))
    }
}

/// One open menu window.
struct Level {
    hwnd: HWND,
    /// The submenu entries that lead here from the top level.
    path: Vec<usize>,
    /// Screen position.
    rect: RECT,
    hot: Option<usize>,
    icons: Vec<HICON>,
    /// Rows per column; a tall submenu wraps into several columns.
    rows: usize,
    column_width: i32,
}

struct Menu {
    owner: HWND,
    root: Vec<Item>,
    levels: Vec<Level>,
    dpi: i32,
    font: HFONT,
    banner_font: HFONT,
    banner_text: String,
    style: Style,
    /// Menus stay above this line: the top of the bar, or the bottom of the
    /// screen when the bar is at the top.
    floor: i32,
    /// Menus stay below this line: the bottom of a bar at the top.
    ceiling: i32,
    /// True when the menu hangs down from a bar at the top.
    down: bool,
    /// The level whose submenu must follow its highlighted entry, and since when.
    pending: Option<(usize, Instant)>,
    choice: Option<Choice>,
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
    /// Icons are kept for as long as SnazzyShell runs: loading one is slow.
    static ICONS: RefCell<HashMap<Art, HICON>> = RefCell::new(HashMap::new());
}

// ---------------------------------------------------------------- contents

/// One folder of the Programs tree. Keys are lower-cased names, so the
/// per-user and all-users folders merge and sort without regard to case.
#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, (String, Folder)>,
    programs: BTreeMap<String, (String, PathBuf)>,
}

impl Folder {
    fn is_empty(&self) -> bool {
        self.programs.is_empty() && self.folders.values().all(|(_, f)| f.is_empty())
    }
}

fn is_shortcut(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["lnk", "url", "appref-ms"].contains(&e.to_lowercase().as_str()))
}

fn scan(dir: &Path, into: &mut Folder, depth: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth < MAX_DEPTH {
                let name = entry.file_name().to_string_lossy().into_owned();
                let slot = into.folders.entry(name.to_lowercase()).or_insert_with(|| (name, Folder::default()));
                scan(&path, &mut slot.1, depth + 1);
            }
        } else if is_shortcut(&path) {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) {
                into.programs.entry(stem.to_lowercase()).or_insert((stem, path));
            }
        }
    }
}

fn note(label: &str) -> Vec<Item> {
    vec![Item { label: label.to_owned(), mnemonic: false, art: Art::None, kind: Kind::Note }]
}

fn program_items(folder: &Folder) -> Vec<Item> {
    let mut items = Vec::new();
    for (name, sub) in folder.folders.values().filter(|(_, sub)| !sub.is_empty()) {
        items.push(Item {
            label: name.clone(),
            mnemonic: false,
            art: Art::Folder,
            kind: Kind::Menu(program_items(sub)),
        });
    }
    for (name, path) in folder.programs.values() {
        items.push(Item {
            label: name.clone(),
            mnemonic: false,
            art: Art::File(path.clone()),
            kind: Kind::Action(Choice::Launch(path.clone())),
        });
    }
    if items.is_empty() {
        return note("(Empty)");
    }
    items
}

/// The shortcuts in the user's Favorites folder.
fn favorites() -> Vec<Item> {
    let mut root = Folder::default();
    if let Some(home) = std::env::var_os("USERPROFILE") {
        scan(&Path::new(&home).join("Favorites"), &mut root, 0);
    }
    program_items(&root)
}

fn programs() -> Vec<Item> {
    let mut root = Folder::default();
    for var in ["APPDATA", "ProgramData"] {
        if let Some(base) = std::env::var_os(var) {
            scan(&Path::new(&base).join(r"Microsoft\Windows\Start Menu\Programs"), &mut root, 0);
        }
    }
    let mut items = program_items(&root);
    items.retain(|item| !matches!(item.kind, Kind::Note));
    // SnazzyShell's own games come first.
    let games = crate::games::LIST
        .iter()
        .map(|&(name, title)| Item {
            label: title.to_owned(),
            mnemonic: false,
            art: Art::Logo,
            kind: Kind::Action(Choice::Game(name)),
        })
        .collect();
    items.insert(0, Item { label: "Games".to_owned(), mnemonic: false, art: Art::Folder, kind: Kind::Menu(games) });
    items
}

/// The documents opened most recently, newest first.
fn recent_documents() -> Vec<Item> {
    let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
    if let Some(base) = std::env::var_os("APPDATA") {
        let folder = Path::new(&base).join(r"Microsoft\Windows\Recent");
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let modified = entry.metadata().and_then(|m| m.modified());
            if let (true, Ok(modified)) = (path.is_file() && is_shortcut(&path), modified) {
                found.push((modified, path));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let items: Vec<Item> = found
        .into_iter()
        .take(RECENT_COUNT)
        .filter_map(|(_, path)| {
            Some(Item {
                label: path.file_stem()?.to_str()?.to_owned(),
                mnemonic: false,
                art: Art::File(path.clone()),
                kind: Kind::Action(Choice::Launch(path)),
            })
        })
        .collect();
    if items.is_empty() {
        return note("(Empty)");
    }
    items
}

fn entry(label: &str, art: Art, kind: Kind) -> Item {
    Item { label: label.to_owned(), mnemonic: true, art, kind }
}

/// The menu under the logo in the Dock style: one short list.
fn panel_items() -> Vec<Item> {
    let small = |index| Art::Shell(index, false);
    let separator = || Item { label: String::new(), mnemonic: false, art: Art::None, kind: Kind::Separator };
    let run = Choice::Open("explorer.exe", Some("shell:::{2559a1f1-21d7-11d4-bdaf-00c04f60b9f0}"));
    vec![
        entry("About SnazzyShell", Art::Logo, Kind::Action(Choice::About)),
        separator(),
        entry("SnazzyShell Settings...", Art::Logo, Kind::Action(Choice::ShellSettings)),
        entry("System Settings...", small(SHELL_SETTINGS), Kind::Action(Choice::Open("ms-settings:", None))),
        separator(),
        entry("Files", Art::Files, Kind::Action(Choice::Files)),
        entry("Programs", small(SHELL_PROGRAMS), Kind::Menu(programs())),
        entry("Recent Items", small(SHELL_DOCUMENTS), Kind::Menu(recent_documents())),
        entry("Favorites", small(SHELL_FAVORITES), Kind::Menu(favorites())),
        separator(),
        entry("Find...", small(SHELL_FIND), Kind::Action(Choice::Keys(&[VK_LWIN, VK_S]))),
        entry("Run...", small(SHELL_RUN), Kind::Action(run)),
        entry("Force Quit...", small(SHELL_HELP), Kind::Action(Choice::Open("taskmgr.exe", None))),
        separator(),
        entry("Sleep, Restart, Shut Down...", small(SHELL_SHUT_DOWN), Kind::Action(Choice::ShutDown)),
        separator(),
        entry("Lock Screen", small(SHELL_LOG_OFF), Kind::Action(Choice::Lock)),
        entry("Log Out...", small(SHELL_LOG_OFF), Kind::Action(Choice::LogOff)),
        separator(),
        entry("Quit SnazzyShell", Art::Logo, Kind::Action(Choice::Exit)),
    ]
}

fn root_items(style: Style) -> Vec<Item> {
    if style == Style::Dock {
        return panel_items();
    }
    let large = |index| Art::Shell(index, true);
    let small = |index| Art::Shell(index, false);
    let settings = vec![
        entry("&SnazzyShell Settings...", Art::Logo, Kind::Action(Choice::ShellSettings)),
        entry("&Control Panel", small(SHELL_SETTINGS), Kind::Action(Choice::Open("control.exe", None))),
        entry("&Windows Settings", small(SHELL_SETTINGS), Kind::Action(Choice::Open("ms-settings:", None))),
        entry("&Printers", small(SHELL_SETTINGS), Kind::Action(Choice::Open("ms-settings:printers", None))),
    ];
    // The shell's own Run dialog.
    let run = Choice::Open("explorer.exe", Some("shell:::{2559a1f1-21d7-11d4-bdaf-00c04f60b9f0}"));
    let separator = || Item { label: String::new(), mnemonic: false, art: Art::None, kind: Kind::Separator };
    let later = style != Style::Classic95;
    let mut items = Vec::new();
    if later {
        let update = Choice::Open("ms-settings:windowsupdate", None);
        items.push(entry("Windows &Update", large(SHELL_WEB), Kind::Action(update)));
        items.push(separator());
    }
    items.push(entry("&Programs", large(SHELL_PROGRAMS), Kind::Menu(programs())));
    if later {
        items.push(entry("F&avorites", large(SHELL_FAVORITES), Kind::Menu(favorites())));
    }
    items.push(entry("&Documents", large(SHELL_DOCUMENTS), Kind::Menu(recent_documents())));
    items.push(entry("&Settings", large(SHELL_SETTINGS), Kind::Menu(settings)));
    items.push(entry("&Find", large(SHELL_FIND), Kind::Action(Choice::Keys(&[VK_LWIN, VK_S]))));
    if later {
        let help = Choice::Open("ms-contact-support:", None);
        items.push(entry("&Help", large(SHELL_HELP), Kind::Action(help)));
    }
    items.push(entry("&Run...", large(SHELL_RUN), Kind::Action(run)));
    items.push(separator());
    items.push(entry("E&xit SnazzyShell", Art::Logo, Kind::Action(Choice::Exit)));
    if later {
        items.push(entry("&Log Off...", large(SHELL_LOG_OFF), Kind::Action(Choice::LogOff)));
    }
    items.push(entry("Sh&ut Down...", large(SHELL_SHUT_DOWN), Kind::Action(Choice::ShutDown)));
    items
}

/// The entries of the level that `path` leads to.
fn items_at<'a>(root: &'a [Item], path: &[usize]) -> &'a [Item] {
    let mut current = root;
    for &index in path {
        match current.get(index).map(|item| &item.kind) {
            Some(Kind::Menu(items)) => current = items,
            _ => return &[],
        }
    }
    current
}

// ------------------------------------------------------------------- icons

/// Load the icon for an entry. Slow for files, and it may run other window
/// messages while it works: never call it while `MENU` is borrowed.
unsafe fn load_icon(art: &Art) -> HICON {
    match art {
        Art::None | Art::Logo => null_mut(),
        Art::Shell(index, large) => {
            let (mut big, mut small): (HICON, HICON) = (null_mut(), null_mut());
            ExtractIconExW(wide("shell32.dll").as_ptr(), *index, &mut big, &mut small, 1);
            if *large {
                big
            } else {
                small
            }
        }
        Art::Files => theme::files_icon(16),
        Art::Folder => {
            let mut info: SHSTOCKICONINFO = zeroed();
            info.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
            SHGetStockIconInfo(SIID_FOLDER, SHGSI_ICON | SHGSI_SMALLICON, &mut info);
            info.hIcon
        }
        Art::File(path) => {
            let mut info: SHFILEINFOW = zeroed();
            let flags = SHGFI_ICON | SHGFI_SMALLICON;
            SHGetFileInfoW(wide(&path.to_string_lossy()).as_ptr(), 0, &mut info, size_of::<SHFILEINFOW>() as u32, flags);
            info.hIcon
        }
    }
}

/// The small icon of a file or shortcut. Slow the first time, see `load_icon`.
pub fn file_icon(path: &Path) -> HICON {
    unsafe { icon_for(&Art::File(path.to_owned())) }
}

unsafe fn icon_for(art: &Art) -> HICON {
    if let Some(icon) = ICONS.with_borrow(|icons| icons.get(art).copied()) {
        return icon;
    }
    let icon = load_icon(art);
    ICONS.with_borrow_mut(|icons| icons.insert(art.clone(), icon));
    icon
}

// ---------------------------------------------------------------- geometry

impl Menu {
    fn px(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }

    fn line(&self) -> i32 {
        ((self.dpi + 48) / 96).max(1)
    }

    /// True in the Dock style: a light panel with round corners, one list
    /// of small rows and no banner.
    fn panel(&self) -> bool {
        self.style == Style::Dock
    }

    fn border(&self) -> i32 {
        self.px(if self.panel() { 6 } else { BORDER })
    }

    fn banner(&self) -> i32 {
        if self.panel() {
            0
        } else {
            self.px(BANNER_WIDTH)
        }
    }

    fn small_row(&self) -> i32 {
        self.px(if self.panel() { 25 } else { SMALL_ROW })
    }

    fn row_height(&self, item: &Item, large: bool) -> i32 {
        match (&item.kind, large && !self.panel()) {
            (Kind::Separator, _) => self.px(if self.panel() { 11 } else { SEPARATOR }),
            (_, true) => self.px(LARGE_ROW),
            (_, false) => self.small_row(),
        }
    }

    /// Where an entry is inside its window.
    fn item_rect(&self, level: &Level, index: usize) -> RECT {
        let border = self.border();
        let items = items_at(&self.root, &level.path);
        if level.path.is_empty() {
            // The top level: one column of large rows beside the banner.
            let top = border + items[..index].iter().map(|item| self.row_height(item, true)).sum::<i32>();
            RECT {
                left: border + self.banner(),
                top,
                right: level.rect.right - level.rect.left - border,
                bottom: top + self.row_height(&items[index], true),
            }
        } else {
            let left = border + (index / level.rows) as i32 * level.column_width;
            let top = border + (index % level.rows) as i32 * self.small_row();
            RECT { left, top, right: left + level.column_width, bottom: top + self.small_row() }
        }
    }

    /// The level and entry at a screen position, front-most level first.
    fn hit(&self, at: POINT) -> Option<(usize, Option<usize>)> {
        for (depth, level) in self.levels.iter().enumerate().rev() {
            let r = &level.rect;
            if at.x < r.left || at.x >= r.right || at.y < r.top || at.y >= r.bottom {
                continue;
            }
            let (x, y) = (at.x - r.left, at.y - r.top);
            let count = items_at(&self.root, &level.path).len();
            let item = (0..count).find(|&i| {
                let r = self.item_rect(level, i);
                x >= r.left && x < r.right && y >= r.top && y < r.bottom
            });
            return Some((depth, item));
        }
        None
    }
}

unsafe fn text_width(hdc: HDC, text: &str) -> i32 {
    let text: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE { cx: 0, cy: 0 };
    GetTextExtentPoint32W(hdc, text.as_ptr(), text.len() as i32, &mut size);
    size.cx
}

// ----------------------------------------------------------------- drawing

unsafe fn draw(menu: &Menu, level: &Level, hdc: HDC, client: &RECT) {
    let line = menu.line();
    let panel = menu.panel();
    let large = level.path.is_empty() && !panel;
    if panel {
        theme::fill(hdc, client, theme::rgb(244, 244, 248));
        let outline = CreatePen(PS_SOLID as _, 1, theme::rgb(176, 176, 188));
        let old_pen = SelectObject(hdc, outline);
        let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        let corner = menu.px(PANEL_CORNER);
        RoundRect(hdc, 0, 0, client.right - 1, client.bottom - 1, corner, corner);
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        DeleteObject(outline);
    } else {
        theme::fill(hdc, client, theme::FACE);
    }
    theme::raised(hdc, client, line);
    SetBkMode(hdc, TRANSPARENT as _);

    if large {
        let border = menu.border();
        let banner = RECT {
            left: border,
            top: border,
            right: border + menu.px(BANNER_WIDTH),
            bottom: client.bottom - border,
        };
        match menu.style {
            Style::Classic95 => theme::fill(hdc, &banner, theme::SHADOW),
            Style::Dock => theme::fill(hdc, &banner, theme::rgb(66, 70, 80)),
            // Dark blue at the bottom, brightening towards the top.
            Style::Classic98 => {
                let height = (banner.bottom - banner.top).max(1);
                let blend = |from: i32, to: i32, at: i32| (from + (to - from) * at / height) as u32;
                let mut y = banner.top;
                while y < banner.bottom {
                    let at = banner.bottom - y;
                    let color = theme::rgb(blend(0, 16, at), blend(0, 132, at), blend(128, 208, at));
                    let strip = RECT { left: banner.left, top: y, right: banner.right, bottom: (y + line * 2).min(banner.bottom) };
                    theme::fill(hdc, &strip, color);
                    y += line * 2;
                }
            }
        }
        // The banner font is turned a quarter: the name reads bottom to top.
        let old = SelectObject(hdc, menu.banner_font);
        SetTextColor(hdc, theme::HIGHLIGHT);
        let name: Vec<u16> = menu.banner_text.encode_utf16().collect();
        let (x, y) = (banner.left + menu.px(1), banner.bottom - menu.px(5));
        // A long text is cut off at the top of the banner.
        ExtTextOutW(hdc, x, y, ETO_CLIPPED, &banner, name.as_ptr(), name.len() as u32, null());
        SelectObject(hdc, old);
    }

    let old_font = SelectObject(hdc, menu.font);
    let icon_size = menu.px(if large { LARGE_ICON } else { SMALL_ICON });
    let items = items_at(&menu.root, &level.path);
    for (index, item) in items.iter().enumerate() {
        let rect = menu.item_rect(level, index);
        if panel && matches!(item.kind, Kind::Separator) {
            let y = (rect.top + rect.bottom) / 2;
            let strip = RECT { left: rect.left + menu.px(8), top: y, right: rect.right - menu.px(8), bottom: y + line };
            theme::fill(hdc, &strip, theme::rgb(210, 210, 218));
            continue;
        }
        if matches!(item.kind, Kind::Separator) {
            let y = (rect.top + rect.bottom) / 2 - line;
            let (left, right) = (rect.left + line, rect.right - line);
            theme::fill(hdc, &RECT { left, top: y, right, bottom: y + line }, theme::SHADOW);
            theme::fill(hdc, &RECT { left, top: y + line, right, bottom: y + line * 2 }, theme::HIGHLIGHT);
            continue;
        }
        let hot = level.hot == Some(index) && item.selectable();
        if hot && panel {
            // A rounded blue bar under the pointer.
            let bar = CreateSolidBrush(theme::rgb(52, 120, 246));
            let old_brush = SelectObject(hdc, bar);
            let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
            RoundRect(hdc, rect.left, rect.top, rect.right + 1, rect.bottom + 1, menu.px(9), menu.px(9));
            SelectObject(hdc, old_pen);
            SelectObject(hdc, old_brush);
            DeleteObject(bar);
        } else if hot {
            theme::fill(hdc, &rect, theme::SELECTION);
        }
        let ink = if hot {
            theme::HIGHLIGHT
        } else if panel {
            theme::rgb(24, 24, 30)
        } else {
            theme::TEXT
        };

        let icon_left = rect.left + menu.px(if large { 4 } else if panel { 8 } else { 3 });
        let icon_top = (rect.top + rect.bottom - icon_size) / 2;
        match item.art {
            Art::Logo if panel => theme::pear(hdc, icon_left, icon_top, icon_size, ink),
            Art::Logo => theme::logo(hdc, icon_left + icon_size / 8, icon_top + icon_size / 8, icon_size * 3 / 4),
            _ => {
                if let Some(&icon) = level.icons.get(index).filter(|icon| !icon.is_null()) {
                    DrawIconEx(hdc, icon_left, icon_top, icon, icon_size, icon_size, 0, null_mut(), DI_NORMAL);
                }
            }
        }

        let mut text = RECT {
            left: icon_left + icon_size + menu.px(if large || panel { 8 } else { 6 }),
            top: rect.top,
            right: rect.right - menu.px(ARROW_ROOM - 8),
            bottom: rect.bottom,
        };
        let label = wide(&item.label);
        let format = DT_LEFT | DT_VCENTER | DT_SINGLELINE | if item.mnemonic { 0 } else { DT_NOPREFIX };
        if panel && matches!(item.kind, Kind::Note) {
            SetTextColor(hdc, theme::rgb(140, 140, 150));
        } else if matches!(item.kind, Kind::Note) {
            // Greyed out: grey text with a white shadow.
            let mut shadow = RECT { left: text.left + line, top: text.top + line, right: text.right + line, bottom: text.bottom + line };
            SetTextColor(hdc, theme::HIGHLIGHT);
            DrawTextW(hdc, label.as_ptr(), -1, &mut shadow, format);
            SetTextColor(hdc, theme::SHADOW);
        } else {
            SetTextColor(hdc, ink);
        }
        DrawTextW(hdc, label.as_ptr(), -1, &mut text, format);

        if matches!(item.kind, Kind::Menu(_)) {
            let half = menu.px(4);
            let x = rect.right - menu.px(if panel { 16 } else { 12 });
            let y = (rect.top + rect.bottom) / 2;
            let points = [POINT { x, y: y - half }, POINT { x, y: y + half }, POINT { x: x + half, y }];
            let brush = CreateSolidBrush(ink);
            let pen = CreatePen(PS_SOLID as _, 1, ink);
            let old_brush = SelectObject(hdc, brush);
            let old_pen = SelectObject(hdc, pen);
            Polygon(hdc, points.as_ptr(), points.len() as i32);
            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            DeleteObject(brush);
            DeleteObject(pen);
        }
    }
    SelectObject(hdc, old_font);
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let buffer_dc = CreateCompatibleDC(hdc);
    let bitmap = CreateCompatibleBitmap(hdc, client.right, client.bottom);
    let old = SelectObject(buffer_dc, bitmap);
    MENU.with_borrow(|menu| {
        if let Some(menu) = menu {
            if let Some(level) = menu.levels.iter().find(|level| level.hwnd == hwnd) {
                draw(menu, level, buffer_dc, &client);
            }
        }
    });
    BitBlt(hdc, 0, 0, client.right, client.bottom, buffer_dc, 0, 0, SRCCOPY);
    SelectObject(buffer_dc, old);
    DeleteObject(bitmap);
    DeleteDC(buffer_dc);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            // Painting waits its turn if the menu is being changed right now.
            if MENU.with(|menu| menu.try_borrow().is_ok()) {
                paint(hwnd);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => MA_NOACTIVATE,
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ------------------------------------------------------- opening, closing

/// Open the level that `path` leads to, next to the entry it belongs to.
/// The top level (empty path) opens with its bottom-left corner at `corner`.
unsafe fn open_level(path: Vec<usize>, corner: POINT) {
    // Icons first, and outside any borrow of the menu: see `load_icon`.
    let Some(arts) = MENU.with_borrow(|menu| {
        let menu = menu.as_ref()?;
        Some(items_at(&menu.root, &path).iter().map(|item| item.art.clone()).collect::<Vec<_>>())
    }) else {
        return;
    };
    let icons: Vec<HICON> = arts.iter().map(|art| icon_for(art)).collect();

    MENU.with_borrow_mut(|menu| {
        let Some(menu) = menu.as_mut() else { return };
        let items = items_at(&menu.root, &path);
        if items.is_empty() {
            return;
        }
        let large = path.is_empty();
        let border = menu.border();
        let screen = GetDC(null_mut());
        let old = SelectObject(screen, menu.font);
        let widest = items.iter().map(|item| text_width(screen, &item.label.replace('&', ""))).max().unwrap_or(0);
        SelectObject(screen, old);
        ReleaseDC(null_mut(), screen);

        let (rows, column_width, width, height);
        if large {
            rows = items.len();
            let icon = if menu.panel() { 8 + SMALL_ICON } else { 4 + LARGE_ICON };
            column_width = menu.px(icon + 8 + ARROW_ROOM + if menu.panel() { 24 } else { 0 }) + widest;
            width = border * 2 + menu.banner() + column_width;
            height = border * 2 + items.iter().map(|item| menu.row_height(item, true)).sum::<i32>();
        } else {
            let fit = ((menu.floor - menu.ceiling - border * 2) / menu.small_row()).max(1) as usize;
            rows = items.len().min(fit);
            column_width = menu.px(3 + SMALL_ICON + 6 + ARROW_ROOM + if menu.panel() { 16 } else { 0 }) + widest;
            width = border * 2 + items.len().div_ceil(rows) as i32 * column_width;
            height = border * 2 + rows as i32 * menu.small_row();
        }

        let right_edge = GetSystemMetrics(SM_CXSCREEN);
        let (mut left, mut top);
        match (menu.levels.last(), path.last()) {
            (Some(parent), Some(&index)) => {
                let item = menu.item_rect(parent, index);
                left = parent.rect.right - border;
                top = parent.rect.top + item.top - border;
                if left + width > right_edge {
                    left = parent.rect.left - width + border;
                }
            }
            _ => {
                left = corner.x;
                top = if menu.down { corner.y + menu.px(if menu.panel() { 4 } else { 0 }) } else { corner.y - height };
            }
        }
        top = top.min(menu.floor - height).max(menu.ceiling);
        left = left.max(0);

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            wide(CLASS_NAME).as_ptr(),
            null(),
            WS_POPUP,
            left,
            top,
            width,
            height,
            menu.owner,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        if menu.panel() {
            // The window owns the region from here on.
            let corner = menu.px(PANEL_CORNER);
            SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, width, height, corner, corner), 0);
        }
        menu.levels.push(Level {
            hwnd,
            path,
            rect: RECT { left, top, right: left + width, bottom: top + height },
            hot: None,
            icons,
            rows,
            column_width,
        });
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    });
}

/// Close every level deeper than `depth`.
unsafe fn close_after(depth: usize) {
    let closed: Vec<HWND> = MENU.with_borrow_mut(|menu| match menu.as_mut() {
        Some(menu) if menu.levels.len() > depth + 1 => {
            menu.levels.drain(depth + 1..).map(|level| level.hwnd).collect()
        }
        _ => Vec::new(),
    });
    for hwnd in closed {
        DestroyWindow(hwnd);
    }
}

/// Make the submenu shown beside level `depth` the one of its highlighted
/// entry: open it, replace another one, or close it.
unsafe fn follow_highlight(depth: usize) {
    let Some((wanted, open)) = MENU.with_borrow(|menu| {
        let menu = menu.as_ref()?;
        let level = menu.levels.get(depth)?;
        let items = items_at(&menu.root, &level.path);
        let wanted = level.hot.filter(|&hot| matches!(items[hot].kind, Kind::Menu(_))).map(|hot| {
            let mut path = level.path.clone();
            path.push(hot);
            path
        });
        Some((wanted, menu.levels.get(depth + 1).map(|next| next.path.clone())))
    }) else {
        return;
    };
    if wanted == open {
        return;
    }
    close_after(depth);
    if let Some(path) = wanted {
        open_level(path, POINT { x: 0, y: 0 });
    }
}

// ------------------------------------------------------------------- input

unsafe fn pointer_moved(at: POINT) {
    MENU.with_borrow_mut(|menu| {
        let Some(menu) = menu.as_mut() else { return };
        let Some((depth, Some(index))) = menu.hit(at) else { return };
        if !items_at(&menu.root, &menu.levels[depth].path)[index].selectable() {
            return;
        }
        // Entries in deeper levels lose their highlight.
        for level in &mut menu.levels[depth + 1..] {
            if level.hot.take().is_some() {
                InvalidateRect(level.hwnd, null(), 0);
            }
        }
        let level = &mut menu.levels[depth];
        if level.hot != Some(index) {
            level.hot = Some(index);
            InvalidateRect(level.hwnd, null(), 0);
            menu.pending = Some((depth, Instant::now()));
        }
    });
}

unsafe fn clicked(at: POINT) {
    pointer_moved(at);
    let picked = MENU.with_borrow_mut(|menu| {
        let menu = menu.as_mut()?;
        let (depth, index) = menu.hit(at)?;
        let item = &items_at(&menu.root, &menu.levels[depth].path)[index?];
        match &item.kind {
            Kind::Action(choice) => menu.choice = Some(choice.clone()),
            Kind::Menu(_) => menu.pending = None,
            _ => return None,
        }
        Some(depth)
    });
    if let Some(depth) = picked {
        follow_highlight(depth);
    }
}

/// A mouse button went down: outside the menu that closes it.
unsafe fn pressed(at: POINT) {
    MENU.with_borrow_mut(|menu| {
        if let Some(menu) = menu.as_mut() {
            if menu.hit(at).is_none() {
                menu.choice = Some(Choice::Nothing);
            }
        }
    });
}

unsafe fn key_pressed(key: usize) {
    let Some(top) = MENU.with_borrow(|menu| menu.as_ref().map(|menu| menu.levels.len().saturating_sub(1))) else {
        return;
    };
    match key {
        VK_ESCAPE | VK_LEFT if top > 0 => close_after(top - 1),
        VK_ESCAPE => {
            MENU.with_borrow_mut(|menu| {
                if let Some(menu) = menu.as_mut() {
                    menu.choice = Some(Choice::Nothing);
                }
            });
        }
        VK_UP | VK_DOWN => {
            MENU.with_borrow_mut(|menu| {
                let Some(menu) = menu.as_mut() else { return };
                menu.pending = None;
                let Some(level) = menu.levels.last() else { return };
                let items = items_at(&menu.root, &level.path);
                let count = items.len();
                let step = if key == VK_DOWN { 1 } else { count - 1 };
                let mut index = level.hot.unwrap_or(if key == VK_DOWN { count - 1 } else { 0 });
                for _ in 0..count {
                    index = (index + step) % count;
                    if items[index].selectable() {
                        break;
                    }
                }
                let selectable = items[index].selectable();
                if let (true, Some(level)) = (selectable, menu.levels.last_mut()) {
                    level.hot = Some(index);
                    InvalidateRect(level.hwnd, null(), 0);
                }
            });
        }
        VK_RIGHT | VK_RETURN => {
            let opens = MENU.with_borrow_mut(|menu| {
                let menu = menu.as_mut()?;
                let level = menu.levels.last()?;
                let item = &items_at(&menu.root, &level.path)[level.hot?];
                match &item.kind {
                    Kind::Menu(_) => Some(true),
                    Kind::Action(choice) if key == VK_RETURN => {
                        menu.choice = Some(choice.clone());
                        Some(false)
                    }
                    _ => None,
                }
            });
            if opens == Some(true) {
                follow_highlight(top);
                // Start on the first entry of the submenu that just opened.
                MENU.with_borrow_mut(|menu| {
                    let Some(menu) = menu.as_mut() else { return };
                    if menu.levels.len() != top + 2 {
                        return;
                    }
                    let first = items_at(&menu.root, &menu.levels[top + 1].path).iter().position(Item::selectable);
                    menu.levels[top + 1].hot = first;
                    InvalidateRect(menu.levels[top + 1].hwnd, null(), 0);
                });
            }
        }
        _ => {}
    }
}

/// Several times a second: open or close submenus once the pointer has
/// rested, and close the menu when the user turned to something else.
unsafe fn poll(owner: HWND) {
    let due = MENU.with_borrow_mut(|menu| {
        let menu = menu.as_mut()?;
        let (depth, since) = menu.pending?;
        (since.elapsed() >= HOVER_DELAY).then(|| menu.pending.take()).map(|_| depth)
    });
    if let Some(depth) = due {
        follow_highlight(depth);
    }
    // A click on another program's window never reaches us; notice it here.
    let mut at: POINT = zeroed();
    GetCursorPos(&mut at);
    let button_down = MOUSE_BUTTONS.iter().any(|&button| GetAsyncKeyState(button) < 0);
    MENU.with_borrow_mut(|menu| {
        if let Some(menu) = menu.as_mut() {
            if GetCapture() != owner || (button_down && menu.hit(at).is_none()) {
                menu.choice.get_or_insert(Choice::Nothing);
            }
        }
    });
}

fn make_font(dpi: i32, points: i32, weight: i32, quarter_turn: bool, face: &str) -> HFONT {
    let height = -((points * dpi + 36) / 72);
    let angle = if quarter_turn { 900 } else { 0 };
    // Default character set; the small menu font is not anti-aliased.
    let quality = if quarter_turn { 0 } else { 3 };
    unsafe { CreateFontW(height, 0, angle, angle, weight, 0, 0, 0, 1, 0, 0, quality, 0, wide(face).as_ptr()) }
}

/// Show the Start menu with its bottom-left corner at `corner` (a screen
/// point on the top edge of the bar) and wait until the user picks an entry
/// or dismisses the menu.
///
/// With `down` the bar is at the top of the screen: `corner` is then the
/// menu's top-left corner, on the bottom edge of the bar.
pub fn show(owner: HWND, corner: POINT, dpi: i32, down: bool) -> Choice {
    unsafe {
        let mut class: WNDCLASSEXW = zeroed();
        class.cbSize = size_of::<WNDCLASSEXW>() as u32;
        class.lpfnWndProc = Some(wnd_proc);
        class.hInstance = GetModuleHandleW(null());
        let class_name = wide(CLASS_NAME);
        class.lpszClassName = class_name.as_ptr();
        // Fails harmlessly from the second time on.
        RegisterClassExW(&class);

        let settings = crate::settings::get();
        let panel = settings.style == Style::Dock;
        let face = if panel {
            "Segoe UI"
        } else if dpi == 96 {
            "MS Sans Serif"
        } else {
            "Microsoft Sans Serif"
        };
        MENU.set(Some(Menu {
            owner,
            root: root_items(settings.style),
            levels: Vec::new(),
            dpi,
            font: if panel {
                CreateFontW(-((10 * dpi + 36) / 72), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(face).as_ptr())
            } else {
                make_font(dpi, 8, 400, false, face)
            },
            banner_font: make_font(dpi, 12, 700, true, "Arial"),
            banner_text: settings.banner,
            style: settings.style,
            floor: if down { GetSystemMetrics(1) - 70 * dpi / 96 } else { corner.y },
            ceiling: if down { corner.y } else { 0 },
            down,
            pending: None,
            choice: None,
        }));
        open_level(Vec::new(), corner);

        // Keys go to the foreground window, so the bar becomes that.
        SetForegroundWindow(owner);
        SetCapture(owner);
        SetTimer(owner, POLL_TIMER, POLL_MS, None);

        let mut msg: MSG = zeroed();
        loop {
            if MENU.with_borrow(|menu| menu.as_ref().is_none_or(|menu| menu.choice.is_some())) {
                break;
            }
            if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                // The program is closing: hand the request back to the main loop.
                if msg.message == WM_QUIT {
                    PostQuitMessage(msg.wParam as i32);
                }
                break;
            }
            // While captured, mouse messages carry bar coordinates.
            let mut at = POINT {
                x: (msg.lParam & 0xFFFF) as i16 as i32,
                y: ((msg.lParam >> 16) & 0xFFFF) as i16 as i32,
            };
            match msg.message {
                WM_TIMER if msg.hwnd == owner && msg.wParam == POLL_TIMER => poll(owner),
                WM_MOUSEMOVE | WM_LBUTTONUP | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                    ClientToScreen(owner, &mut at);
                    match msg.message {
                        WM_MOUSEMOVE => pointer_moved(at),
                        WM_LBUTTONUP => clicked(at),
                        _ => pressed(at),
                    }
                }
                // Other mouse messages must not reach the bar under the menu.
                WM_MOUSEFIRST..=WM_MOUSELAST => {}
                WM_KEYDOWN => key_pressed(msg.wParam),
                WM_SYSKEYDOWN => pressed(POINT { x: i32::MIN, y: i32::MIN }),
                WM_KEYFIRST..=WM_KEYLAST => {}
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }

        KillTimer(owner, POLL_TIMER);
        if GetCapture() == owner {
            ReleaseCapture();
        }
        let Some(menu) = MENU.take() else { return Choice::Nothing };
        for level in &menu.levels {
            DestroyWindow(level.hwnd);
        }
        DeleteObject(menu.font);
        DeleteObject(menu.banner_font);
        menu.choice.unwrap_or(Choice::Nothing)
    }
}
