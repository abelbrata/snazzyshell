//! The look of the bar: colours and the bevelled edges of a mid-90s desktop.
//! Everything is drawn with our own palette, never the system colours, so the
//! bar looks the same whatever theme Windows is set to.

use windows_sys::Win32::Foundation::{COLORREF, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    CreatePen, CreateSolidBrush, DeleteObject, FillRect, Polygon, SelectObject, HDC, PS_SOLID,
};

pub const fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    r | (g << 8) | (b << 16)
}

pub const FACE: COLORREF = rgb(192, 192, 192);
pub const HIGHLIGHT: COLORREF = rgb(255, 255, 255);
pub const LIGHT: COLORREF = rgb(223, 223, 223);
pub const SHADOW: COLORREF = rgb(128, 128, 128);
pub const DARK: COLORREF = rgb(0, 0, 0);
pub const TEXT: COLORREF = rgb(0, 0, 0);
pub const LOGO: COLORREF = rgb(255, 212, 0);
/// The highlighted entry of a menu.
pub const SELECTION: COLORREF = rgb(0, 0, 128);

pub fn inset(r: &RECT, by: i32) -> RECT {
    RECT { left: r.left + by, top: r.top + by, right: r.right - by, bottom: r.bottom - by }
}

pub unsafe fn fill(hdc: HDC, r: &RECT, color: COLORREF) {
    let brush = CreateSolidBrush(color);
    FillRect(hdc, r, brush);
    DeleteObject(brush);
}

/// A one-step bevel, `t` pixels thick: top and left in one colour, bottom and
/// right in another. The bottom-right colour owns the two shared corners.
unsafe fn bevel(hdc: HDC, r: &RECT, t: i32, top_left: COLORREF, bottom_right: COLORREF) {
    fill(hdc, &RECT { left: r.left, top: r.top, right: r.right, bottom: r.top + t }, top_left);
    fill(hdc, &RECT { left: r.left, top: r.top, right: r.left + t, bottom: r.bottom }, top_left);
    fill(hdc, &RECT { left: r.left, top: r.bottom - t, right: r.right, bottom: r.bottom }, bottom_right);
    fill(hdc, &RECT { left: r.right - t, top: r.top, right: r.right, bottom: r.bottom }, bottom_right);
}

/// A button that stands out of the surface.
pub unsafe fn raised(hdc: HDC, r: &RECT, t: i32) {
    bevel(hdc, r, t, HIGHLIGHT, DARK);
    bevel(hdc, &inset(r, t), t, LIGHT, SHADOW);
}

/// A button that is pushed in.
pub unsafe fn sunken(hdc: HDC, r: &RECT, t: i32) {
    bevel(hdc, r, t, DARK, HIGHLIGHT);
    bevel(hdc, &inset(r, t), t, SHADOW, LIGHT);
}

/// The shallow well around the clock.
pub unsafe fn well(hdc: HDC, r: &RECT, t: i32) {
    bevel(hdc, r, t, SHADOW, HIGHLIGHT);
}

/// SnazzyShell's own icon, from the exe, `size` pixels across.
pub unsafe fn app_icon(size: i32) -> windows_sys::Win32::UI::WindowsAndMessaging::HICON {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{LoadImageW, IMAGE_ICON, LR_SHARED};
    LoadImageW(GetModuleHandleW(std::ptr::null()), 1 as _, IMAGE_ICON, size, size, LR_SHARED) as _
}

/// The icon of the file browser, about `size` pixels across. The caller
/// owns it. The pictures are made by tools/make_files_icon.py.
pub unsafe fn files_icon(size: i32) -> windows_sys::Win32::UI::WindowsAndMessaging::HICON {
    use windows_sys::Win32::UI::WindowsAndMessaging::CreateIconFromResourceEx;
    let (picture, side): (&[u8], i32) = if size <= 20 {
        (include_bytes!("../assets/files-16.png"), 16)
    } else if size <= 40 {
        (include_bytes!("../assets/files-32.png"), 32)
    } else {
        (include_bytes!("../assets/files-256.png"), 256)
    };
    // Windows reads a PNG as an icon when told it is version 3 icon data.
    CreateIconFromResourceEx(picture.as_ptr(), picture.len() as u32, 1, 0x0003_0000, side, side, 0)
}

/// The mark of the Dock style: a pear, `size` pixels across, in one colour.
/// Its shape is a grid of 96 x 96 bytes made by tools/make_pear.py.
pub unsafe fn pear(hdc: HDC, left: i32, top: i32, size: i32, color: COLORREF) {
    use windows_sys::Win32::Graphics::Gdi::{
        AlphaBlend, CreateCompatibleDC, CreateDIBSection, DeleteDC, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    };
    const SHAPE: &[u8; 96 * 96] = include_bytes!("../assets/pear.mask");
    if size <= 0 {
        return;
    }
    let dc = CreateCompatibleDC(std::ptr::null_mut());
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = size;
    info.bmiHeader.biHeight = -size;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let bitmap = CreateDIBSection(dc, &info, 0, &mut bits, std::ptr::null_mut(), 0);
    if bitmap.is_null() || bits.is_null() {
        DeleteDC(dc);
        return;
    }
    let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
    let (r, g, b) = (color & 0xFF, (color >> 8) & 0xFF, (color >> 16) & 0xFF);
    for y in 0..size {
        for x in 0..size {
            // The average of the part of the shape this pixel covers.
            let (x0, x1) = ((x * 96 / size) as usize, (((x + 1) * 96 + size - 1) / size).min(96) as usize);
            let (y0, y1) = ((y * 96 / size) as usize, (((y + 1) * 96 + size - 1) / size).min(96) as usize);
            let mut sum = 0u32;
            for row in y0..y1 {
                sum += SHAPE[row * 96 + x0..row * 96 + x1].iter().map(|&v| v as u32).sum::<u32>();
            }
            let alpha = sum / (((x1 - x0) * (y1 - y0)).max(1) as u32);
            // Colours multiplied by the alpha, blue first.
            pixels[(y * size + x) as usize] = (alpha << 24) | ((r * alpha / 255) << 16) | ((g * alpha / 255) << 8) | (b * alpha / 255);
        }
    }
    let old = SelectObject(dc, bitmap);
    let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
    AlphaBlend(hdc, left, top, size, size, dc, 0, 0, size, size, blend);
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
}

/// SnazzyShell's own mark: a four-pointed sparkle, `size` pixels across.
pub unsafe fn logo(hdc: HDC, left: i32, top: i32, size: i32) {
    const SHAPE: [(i32, i32); 8] =
        [(8, 0), (10, 6), (16, 8), (10, 10), (8, 16), (6, 10), (0, 8), (6, 6)];
    let points: Vec<POINT> =
        SHAPE.iter().map(|&(x, y)| POINT { x: left + x * size / 16, y: top + y * size / 16 }).collect();
    let brush = CreateSolidBrush(LOGO);
    let pen = CreatePen(PS_SOLID as _, 1, DARK);
    let old_brush = SelectObject(hdc, brush);
    let old_pen = SelectObject(hdc, pen);
    Polygon(hdc, points.as_ptr(), points.len() as i32);
    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    DeleteObject(brush);
    DeleteObject(pen);
}
