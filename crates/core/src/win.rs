//! Small Win32 helpers used by more than one program.
use crate::image::Image;
use std::{ffi::OsStr, os::windows::ffi::OsStrExt, path::PathBuf};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::CoTaskMemFree, DataExchange::*, LibraryLoader::*, Memory::*, Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT}, Registry::*},
        UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
    },
};

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

pub fn pictures_dir() -> PathBuf {
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None) {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            if !s.is_empty() {
                return s.into();
            }
        }
    }
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Pictures")
}

/// All coordinates in the app are physical pixels.
pub fn use_physical_pixels() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn virtual_screen() -> RECT {
    unsafe {
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        RECT {
            left: x,
            top: y,
            right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

pub fn dib_info(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Copy a rectangle of the desktop, optionally with the mouse pointer drawn in.
pub fn grab_screen(r: RECT, cursor: bool) -> Result<Image> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 {
        return Err(Error::from(E_INVALIDARG));
    }
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &dib_info(w, h), DIB_RGB_COLORS, &mut bits, None, 0);
        let result = bmp.and_then(|bmp| {
            let old = SelectObject(dc, bmp.into());
            let ok = BitBlt(dc, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY);
            if ok.is_ok() && cursor {
                draw_cursor(dc, r.left, r.top);
            }
            let _ = GdiFlush();
            let mut px = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
            px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
            ok.map(|_| Image { w: w as u32, h: h as u32, px })
        });
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        result
    }
}

unsafe fn draw_cursor(dc: HDC, ox: i32, oy: i32) {
    let mut ci = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    if GetCursorInfo(&mut ci).is_err() || ci.flags != CURSOR_SHOWING {
        return;
    }
    let mut ii = ICONINFO::default();
    if GetIconInfo(ci.hCursor.into(), &mut ii).is_ok() {
        let (x, y) = (ci.ptScreenPos.x - ii.xHotspot as i32 - ox, ci.ptScreenPos.y - ii.yHotspot as i32 - oy);
        let _ = DrawIconEx(dc, x, y, ci.hCursor.into(), 0, 0, 0, None, DI_NORMAL);
        let _ = DeleteObject(ii.hbmMask.into());
        let _ = DeleteObject(ii.hbmColor.into());
    }
}

unsafe fn put(format: u32, parts: &[&[u8]]) -> Result<()> {
    let len = parts.iter().map(|p| p.len()).sum();
    let mem = GlobalAlloc(GMEM_MOVEABLE, len)?;
    let mut to = GlobalLock(mem) as *mut u8;
    for p in parts {
        std::ptr::copy_nonoverlapping(p.as_ptr(), to, p.len());
        to = to.add(p.len());
    }
    let _ = GlobalUnlock(mem);
    // The clipboard owns the memory only when this succeeds.
    if let Err(e) = SetClipboardData(format, Some(HANDLE(mem.0))) {
        let _ = GlobalFree(Some(mem));
        return Err(e);
    }
    Ok(())
}

/// Take the clipboard, waiting at most half a second for a program that holds it.
unsafe fn clipboard(fill: impl FnOnce() -> Result<()>) -> Result<()> {
    let mut open = OpenClipboard(None);
    for _ in 0..25 {
        if open.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        open = OpenClipboard(None);
    }
    open?;
    let result = EmptyClipboard().and_then(|_| fill());
    let _ = CloseClipboard();
    result
}

/// Put a picture on the clipboard as a bitmap (every app) and as PNG (browsers, chat apps).
pub fn copy_image(img: &Image, png: Option<&[u8]>) -> Result<()> {
    unsafe {
        clipboard(|| {
            let mut hdr = dib_info(img.w as i32, img.h as i32).bmiHeader;
            hdr.biHeight = img.h as i32;
            hdr.biSizeImage = img.px.len() as u32;
            let hdr = std::slice::from_raw_parts(&hdr as *const _ as *const u8, size_of::<BITMAPINFOHEADER>());
            let mut parts = vec![hdr];
            parts.extend(img.px.chunks_exact(img.w as usize * 4).rev());
            put(CF_DIB.0 as u32, &parts)?;
            if let Some(p) = png {
                put(RegisterClipboardFormatW(w!("PNG")), &[p])?;
            }
            Ok(())
        })
    }
}
fn bytes(t: &[u16]) -> Vec<u8> {
    t.iter().flat_map(|c| c.to_le_bytes()).collect()
}
pub fn copy_text(t: &str) -> Result<()> {
    unsafe { clipboard(|| put(CF_UNICODETEXT.0 as u32, &[&bytes(&wide(t))])) }
}
/// Copy a file the way Explorer does, ready to paste into a folder or a chat.
pub fn copy_file(p: &std::path::Path) -> Result<()> {
    let head = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, fWide: true.into(), ..Default::default() };
    let mut list = wide(p);
    list.push(0);
    unsafe {
        let head = std::slice::from_raw_parts(&head as *const _ as *const u8, size_of::<DROPFILES>());
        clipboard(|| put(CF_HDROP.0 as u32, &[head, &bytes(&list)]))
    }
}

/// A sibling program in the same folder as this one.
pub fn sibling(exe: &str) -> PathBuf {
    std::env::current_exe().unwrap_or_default().with_file_name(exe)
}

/// Ask a running editor to open a picture. False when there is none or it does not answer in time,
/// so the caller can start a fresh one instead of waiting on a stuck window.
pub fn send_path_to_editor(path: &std::path::Path) -> bool {
    unsafe {
        let class = wide(crate::CLASS_EDITOR);
        let Ok(hwnd) = FindWindowW(PCWSTR(class.as_ptr()), None) else { return false };
        let p = wide(path);
        let cds = COPYDATASTRUCT {
            dwData: crate::COPYDATA_OPEN,
            cbData: (p.len() * 2) as u32,
            lpData: p.as_ptr() as _,
        };
        let mut answer = 0usize;
        let sent = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&cds as *const _ as isize),
            SMTO_ABORTIFHUNG,
            1500,
            Some(&mut answer),
        );
        if sent.0 == 0 || answer != 1 {
            return false;
        }
        let _ = SetForegroundWindow(hwnd);
        true
    }
}

// ---- look: black, white and neutral greys. State is shown by inverting, never by a hue. ------

/// LINE Seed where it is installed, otherwise a font every Windows has, with Latin and Thai letters.
pub fn ui_face() -> PCWSTR {
    static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let want = w!("LINE Seed Sans TH");
    let has = *HAS.get_or_init(|| unsafe {
        let dc = CreateCompatibleDC(None);
        let f = CreateFontW(-14, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, want);
        let old = SelectObject(dc, f.into());
        let mut b = [0u16; 64];
        let n = GetTextFaceW(dc, Some(&mut b)) as usize;
        SelectObject(dc, old);
        let _ = DeleteObject(f.into());
        let _ = DeleteDC(dc);
        b[..n.saturating_sub(1)] == *want.as_wide()
    });
    if has { want } else { w!("Leelawadee UI") }
}
pub const BLACK: u32 = 0x000000;
pub const WHITE: u32 = 0xFFFFFF;
pub const RAISED: u32 = 0x2B2B2B;
pub const SOFT: u32 = 0xA6A6A6;
/// The one colour in the app, only ever shown while recording.
pub const LIVE: u32 = 0xFF3B30;

fn bgr(rgb: u32) -> COLORREF {
    COLORREF((rgb & 0xFF) << 16 | (rgb & 0xFF00) | rgb >> 16)
}
/// Grey-smoothed so letters carry no colour fringes.
pub unsafe fn ui_font(px: i32, bold: bool) -> HFONT {
    let w = if bold { 700 } else { 400 };
    CreateFontW(-px, 0, 0, 0, w, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, ui_face())
}
/// Line icons every Windows 10 and 11 has.
pub unsafe fn icon_font(px: i32) -> HFONT {
    CreateFontW(-px, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, w!("Segoe MDL2 Assets"))
}
pub unsafe fn fill(dc: HDC, r: RECT, rgb: u32) {
    let b = CreateSolidBrush(bgr(rgb));
    FillRect(dc, &r, b);
    let _ = DeleteObject(b.into());
}
/// Filled rectangle with smooth round corners. GDI has none of its own.
pub unsafe fn tile(dc: HDC, r: RECT, k: i32, rgb: u32) {
    let k = k.min((r.right - r.left) / 2).min((r.bottom - r.top) / 2);
    fill(dc, RECT { left: r.left + k, right: r.right - k, ..r }, rgb);
    fill(dc, RECT { top: r.top + k, bottom: r.bottom - k, right: r.left + k, ..r }, rgb);
    fill(dc, RECT { top: r.top + k, bottom: r.bottom - k, left: r.right - k, ..r }, rgb);
    let ink = bgr(rgb).0;
    for y in 0..k {
        for x in 0..k {
            let d = |v: i32| (k - v) as f32 - 0.5;
            let a = (k as f32 - d(x).hypot(d(y)) + 0.5).clamp(0.0, 1.0);
            if a == 0.0 {
                continue;
            }
            for (px, py) in [(r.left + x, r.top + y), (r.right - 1 - x, r.top + y), (r.left + x, r.bottom - 1 - y), (r.right - 1 - x, r.bottom - 1 - y)] {
                let old = GetPixel(dc, px, py).0;
                if old != u32::MAX {
                    let mix = |s: u32| (((ink >> s & 255) as f32 * a + (old >> s & 255) as f32 * (1.0 - a)) as u32) << s;
                    SetPixel(dc, px, py, COLORREF(mix(0) | mix(8) | mix(16)));
                }
            }
        }
    }
}
/// An on/off switch. Returns where it is.
pub unsafe fn switch(dc: HDC, x: i32, y: i32, on: bool) -> RECT {
    let r = RECT { left: x, top: y, right: x + 38, bottom: y + 22 };
    tile(dc, r, 11, if on { WHITE } else { 0x3A3A3A });
    let k = if on { r.right - 19 } else { r.left + 3 };
    tile(dc, RECT { left: k, top: y + 3, right: k + 16, bottom: y + 19 }, 8, if on { BLACK } else { SOFT });
    r
}
/// Answer WM_PAINT without flicker: draw aside, then copy.
pub unsafe fn paint(h: HWND, draw: impl FnOnce(HDC)) {
    let mut ps = PAINTSTRUCT::default();
    let screen = BeginPaint(h, &mut ps);
    let mut r = RECT::default();
    let _ = GetClientRect(h, &mut r);
    let dc = CreateCompatibleDC(Some(screen));
    let bmp = CreateCompatibleBitmap(screen, r.right, r.bottom);
    let old = SelectObject(dc, bmp.into());
    draw(dc);
    let _ = BitBlt(screen, 0, 0, r.right, r.bottom, Some(dc), 0, 0, SRCCOPY);
    SelectObject(dc, old);
    let _ = DeleteObject(bmp.into());
    let _ = DeleteDC(dc);
    let _ = EndPaint(h, &ps);
}
pub unsafe fn text(dc: HDC, font: HFONT, t: &str, mut r: RECT, rgb: u32, how: DRAW_TEXT_FORMAT) {
    let old = SelectObject(dc, font.into());
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, bgr(rgb));
    let mut t = wide(t);
    t.pop();
    DrawTextW(dc, &mut t, &mut r, how | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(dc, old);
}
pub unsafe fn text_width(dc: HDC, font: HFONT, t: &str) -> i32 {
    let old = SelectObject(dc, font.into());
    let mut t = wide(t);
    t.pop();
    let mut z = SIZE::default();
    let _ = GetTextExtentPoint32W(dc, &t, &mut z);
    SelectObject(dc, old);
    z.cx
}
/// Windows 11 rounds and shadows the window itself; older versions ignore this.
pub unsafe fn round_window(h: HWND) {
    let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND as *const _ as _, 4);
}
/// Whether Windows is set to dark, for apps or for the taskbar.
pub fn windows_dark(taskbar: bool) -> bool {
    let (mut v, mut n) = (1u32, 4u32);
    let name = if taskbar { w!("SystemUsesLightTheme") } else { w!("AppsUseLightTheme") };
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n));
    }
    v == 0
}
/// Popup menus in the same shade as the app. Windows offers this only by number, so if a future
/// version drops it the menus simply stay light.
pub fn menus(dark: bool) {
    unsafe {
        let Ok(lib) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        if let (Some(set), Some(flush)) = (GetProcAddress(lib, PCSTR(135 as _)), GetProcAddress(lib, PCSTR(136 as _))) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            set(if dark { 2 } else { 3 });
            flush();
        }
    }
}

/// The mark: two letters j, one turned upside down, that together frame a selection.
/// Strokes as x, y, x, y in a unit square, then the two dots.
pub const MARK: [[f32; 4]; 4] = [[0.68, 0.44, 0.68, 0.74], [0.68, 0.74, 0.47, 0.74], [0.32, 0.56, 0.32, 0.26], [0.32, 0.26, 0.53, 0.26]];
pub const MARK_DOTS: [[f32; 2]; 2] = [[0.68, 0.265], [0.32, 0.735]];
pub const MARK_STROKE: f32 = 0.105;

/// App icon pixels, BGRA with alpha.
pub fn icon_pixels(n: i32, black_tile: bool) -> Vec<u8> {
    const SS: i32 = 4;
    let half = if n < 24 { 0.062 } else { MARK_STROKE / 2.0 };
    let inside = |x: f32, y: f32| -> (bool, bool) {
        let r = 0.23;
        let q = |v: f32| (v - v.clamp(r, 1.0 - r)).abs();
        let stroke = |s: &[f32; 4]| {
            let (dx, dy) = (s[2] - s[0], s[3] - s[1]);
            let t = (((x - s[0]) * dx + (y - s[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (x - s[0] - t * dx).hypot(y - s[1] - t * dy) <= half
        };
        let dot = MARK_DOTS.iter().any(|d| (x - d[0]).hypot(y - d[1]) <= half * 1.25);
        (q(x).hypot(q(y)) <= r, dot || MARK.iter().any(stroke))
    };
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (mut tile, mut mark) = (0, 0);
            for s in 0..SS * SS {
                let f = |p: i32, k: i32| (p as f32 + (k as f32 + 0.5) / SS as f32) / n as f32;
                let (t, m) = inside(f(x, s % SS), f(y, s / SS));
                tile += t as i32;
                mark += (t && m) as i32;
            }
            let white = if black_tile { mark } else { tile - mark };
            let g = if tile == 0 { 0 } else { (255 * white / tile) as u8 };
            out.extend([g, g, g, (tile * 255 / (SS * SS)) as u8]);
        }
    }
    out
}

/// Black tile on a light taskbar, white tile on a dark one.
pub fn app_icon(n: i32) -> HICON {
    unsafe {
        let mut bits = std::ptr::null_mut();
        let Ok(color) = CreateDIBSection(None, &dib_info(n, n), DIB_RGB_COLORS, &mut bits, None, 0) else {
            return HICON::default();
        };
        let px = icon_pixels(n, !windows_dark(true));
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len());
        let mask = CreateBitmap(n, n, 1, 1, None);
        let icon = CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() });
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon.unwrap_or_default()
    }
}
