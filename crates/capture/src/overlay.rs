//! Full-desktop selection over a frozen picture of the screen.
use crate::{hook, scroll::MIN_SIZE};
use jab_core::{image::Image, lang::tr, win};
use std::{cell::Cell, sync::atomic::Ordering::Relaxed};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

/// Room around the selection for its outline and corner marks.
const EDGE: i32 = 6;
const LENS: i32 = 132;
const LENS_PX: i32 = 11;
/// How long "Copied" is shown before the overlay closes.
const COPIED_MS: u32 = 700;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Picture,
    LongPage,
    Video,
}

pub struct Choice {
    /// Relative to the frozen picture.
    pub rect: RECT,
    pub mouse: POINT,
    pub mode: Mode,
}

struct Pane {
    frame: RECT,
    /// Areas inside the window that may scroll by themselves.
    parts: Vec<RECT>,
}

struct Mem {
    dc: HDC,
    bmp: HBITMAP,
}
impl Mem {
    unsafe fn new(img: &Image, dim: bool) -> Result<Mem> {
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &win::dib_info(img.w as i32, img.h as i32), DIB_RGB_COLORS, &mut bits, None, 0)?;
        let to = std::slice::from_raw_parts_mut(bits as *mut u8, img.px.len());
        if dim {
            to.iter_mut().zip(&img.px).for_each(|(d, s)| *d = (*s as u16 * 115 >> 8) as u8);
        } else {
            to.copy_from_slice(&img.px);
        }
        SelectObject(dc, bmp.into());
        Ok(Mem { dc, bmp })
    }
}
impl Drop for Mem {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bmp.into());
        }
    }
}

struct State {
    bright: Mem,
    dim: Mem,
    size: (i32, i32),
    windows: Vec<Pane>,
    monitors: Vec<RECT>,
    mouse: POINT,
    start: Option<POINT>,
    dragging: bool,
    mode: Mode,
    /// Where each mode was drawn, so it can be clicked.
    tabs: Cell<[RECT; 3]>,
    hint: RECT,
    font: HFONT,
    bold: HFONT,
    shown: Vec<RECT>,
    result: Option<Choice>,
    done: bool,
    /// The colour was taken: whether it reached the clipboard.
    copied: Option<bool>,
    /// Called when video is chosen, so the recorder can get ready meanwhile.
    on_video: fn(),
}

fn norm(a: POINT, b: POINT) -> RECT {
    RECT { left: a.x.min(b.x), top: a.y.min(b.y), right: a.x.max(b.x), bottom: a.y.max(b.y) }
}
fn has(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
fn clip(r: RECT, b: RECT) -> RECT {
    RECT { left: r.left.max(b.left), top: r.top.max(b.top), right: r.right.min(b.right), bottom: r.bottom.min(b.bottom) }
}
fn shift(r: RECT, dx: i32, dy: i32) -> RECT {
    RECT { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy }
}
fn grow(r: RECT, d: i32) -> RECT {
    RECT { left: r.left - d, top: r.top - d, right: r.right + d, bottom: r.bottom + d }
}

/// Visible frame of a window, without the invisible resize border and shadow.
pub fn frame(h: HWND) -> Option<RECT> {
    unsafe {
        let mut r = RECT::default();
        DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, size_of::<RECT>() as u32).ok()?;
        (r.right - r.left > 8 && r.bottom - r.top > 8).then_some(r)
    }
}

unsafe extern "system" fn add_part(h: HWND, l: LPARAM) -> BOOL {
    let mut r = RECT::default();
    if IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut r).is_ok() && r.right - r.left >= MIN_SIZE.0 && r.bottom - r.top >= MIN_SIZE.1 {
        (*(l.0 as *mut Vec<RECT>)).push(r);
    }
    true.into()
}

unsafe extern "system" fn add_window(h: HWND, l: LPARAM) -> BOOL {
    let v = &mut *(l.0 as *mut Vec<Pane>);
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    if IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && cloaked == 0 && ex & WS_EX_TRANSPARENT.0 == 0 {
        if let Some(frame) = frame(h) {
            let mut parts: Vec<RECT> = vec![];
            let _ = EnumChildWindows(Some(h), Some(add_part), LPARAM(&mut parts as *mut _ as isize));
            v.push(Pane { frame, parts });
        }
    }
    true.into()
}

unsafe extern "system" fn add_monitor(_: HMONITOR, _: HDC, r: *mut RECT, l: LPARAM) -> BOOL {
    (*(l.0 as *mut Vec<RECT>)).push(*r);
    true.into()
}

pub fn monitors() -> Vec<RECT> {
    let mut v: Vec<RECT> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add_monitor), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

pub fn monitor_at(p: POINT) -> RECT {
    let m = monitors();
    m.iter().find(|r| has(r, p)).or(m.first()).copied().unwrap_or_else(win::virtual_screen)
}

impl State {
    fn bounds(&self) -> RECT {
        RECT { left: 0, top: 0, right: self.size.0, bottom: self.size.1 }
    }
    fn monitor(&self) -> RECT {
        self.monitors.iter().find(|r| has(r, self.mouse)).copied().unwrap_or(self.bounds())
    }
    fn target(&self) -> RECT {
        match self.start {
            Some(s) if self.dragging => norm(s, self.mouse),
            _ => match self.windows.iter().find(|w| has(&w.frame, self.mouse)) {
                // For a long page, only the part that scrolls: a browser's page without its toolbar.
                Some(w) if self.mode == Mode::LongPage => {
                    let parts = w.parts.iter().filter(|r| has(r, self.mouse));
                    let r = parts.min_by_key(|r| (r.right - r.left) as i64 * (r.bottom - r.top) as i64).map_or(w.frame, |r| clip(*r, w.frame));
                    clip(r, self.monitor())
                }
                Some(w) => w.frame,
                None => self.monitor(),
            },
        }
    }
    fn lens(&self) -> RECT {
        let (m, p) = (self.monitor(), self.mouse);
        let h = LENS + 46;
        let x = if p.x + 24 + LENS > m.right { p.x - 24 - LENS } else { p.x + 24 };
        let y = if p.y + 24 + h > m.bottom { p.y - 24 - h } else { p.y + 24 };
        RECT { left: x, top: y, right: x + LENS, bottom: y + h }
    }
    /// Size label: under the selection, or inside it when there is no room below.
    fn tag(&self) -> RECT {
        let (t, m) = (clip(self.target(), self.bounds()), self.monitor());
        let top = if t.bottom + 38 <= m.bottom { t.bottom + 10 } else { t.bottom - 38 };
        let left = t.left.min(m.right - 134).max(m.left);
        RECT { left, top, right: left + 130, bottom: top + 28 }
    }
    /// Repaint only what changed since the last frame.
    unsafe fn refresh(&mut self, h: HWND) {
        let mut now = vec![grow(self.target(), EDGE), grow(self.lens(), 2), self.tag()];
        if !self.dragging {
            now.push(self.hint);
        }
        for r in self.shown.iter().chain(&now) {
            let _ = InvalidateRect(Some(h), Some(r), false);
        }
        self.shown = now;
    }
    unsafe fn switch(&mut self, h: HWND, mode: Mode) {
        self.mode = mode;
        if mode == Mode::Video {
            (self.on_video)();
        }
        self.refresh(h);
    }
    /// Colour code of the pixel under the mouse.
    fn hex(&self) -> String {
        let px = unsafe { GetPixel(self.bright.dc, self.mouse.x, self.mouse.y) }.0;
        format!("#{:02X}{:02X}{:02X}", px & 255, px >> 8 & 255, px >> 16 & 255)
    }
    fn finish(&mut self, rect: RECT) {
        let rect = clip(rect, self.bounds());
        if rect.right - rect.left > 1 && rect.bottom - rect.top > 1 {
            self.result = Some(Choice { rect, mouse: self.mouse, mode: self.mode });
        }
        self.done = true;
    }

    unsafe fn paint(&self, h: HWND) {
        let mut ps = PAINTSTRUCT::default();
        let screen = BeginPaint(h, &mut ps);
        let d = ps.rcPaint;
        let (w, hgt) = (d.right - d.left, d.bottom - d.top);
        if w > 0 && hgt > 0 {
            let dc = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, w, hgt);
            let old = SelectObject(dc, bmp.into());
            let _ = SetViewportOrgEx(dc, -d.left, -d.top, None);
            let _ = BitBlt(dc, d.left, d.top, w, hgt, Some(self.dim.dc), d.left, d.top, SRCCOPY);
            self.draw(dc);
            let _ = BitBlt(screen, d.left, d.top, w, hgt, Some(dc), d.left, d.top, SRCCOPY);
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
        }
        let _ = EndPaint(h, &ps);
    }

    unsafe fn draw(&self, dc: HDC) {
        let t = clip(self.target(), self.bounds());
        let (tw, th) = (t.right - t.left, t.bottom - t.top);
        // White line inside a black one, with heavier corners: visible on any picture.
        let corners = |out: i32, rgb: u32| {
            let (g, len, w) = (grow(t, out), (tw.min(th) / 3).clamp(4, 18), out);
            for (x, right) in [(g.left, false), (g.right, true)] {
                for (y, low) in [(g.top, false), (g.bottom, true)] {
                    let across = if right { (x - len, x) } else { (x, x + len) };
                    let down = if low { (y - len, y) } else { (y, y + len) };
                    let (x0, y0) = (if right { x - w } else { x }, if low { y - w } else { y });
                    win::fill(dc, RECT { left: across.0, right: across.1, top: y0, bottom: y0 + w }, rgb);
                    win::fill(dc, RECT { left: x0, right: x0 + w, top: down.0, bottom: down.1 }, rgb);
                }
            }
        };
        win::fill(dc, grow(t, 2), win::BLACK);
        corners(5, win::BLACK);
        corners(4, win::WHITE);
        win::fill(dc, grow(t, 1), win::WHITE);
        let _ = BitBlt(dc, t.left, t.top, tw, th, Some(self.bright.dc), t.left, t.top, SRCCOPY);

        let g = self.tag();
        win::tile(dc, g, 7, win::BLACK);
        let mut words = g;
        if self.mode == Mode::Video {
            let y = (g.top + g.bottom) / 2;
            win::tile(dc, RECT { left: g.left + 11, top: y - 5, right: g.left + 21, bottom: y + 5 }, 5, win::LIVE);
            words.left += 16;
        }
        win::text(dc, self.bold, &format!("{tw} × {th}"), words, win::WHITE, DT_CENTER);

        // Magnifier, with the position and colour of the pixel under the mouse.
        let l = self.lens();
        win::fill(dc, grow(l, 1), win::WHITE);
        win::fill(dc, l, win::BLACK);
        SetStretchBltMode(dc, COLORONCOLOR);
        let half = LENS_PX / 2;
        let (mx, my) = (self.mouse.x, self.mouse.y);
        let _ = StretchBlt(dc, l.left, l.top, LENS, LENS, Some(self.bright.dc), mx - half, my - half, LENS_PX, LENS_PX, SRCCOPY);
        let cell = LENS / LENS_PX;
        let c = RECT {
            left: l.left + half * cell,
            top: l.top + half * cell,
            right: l.left + (half + 1) * cell,
            bottom: l.top + (half + 1) * cell,
        };
        for (out, stock) in [(1, BLACK_BRUSH), (0, WHITE_BRUSH)] {
            FrameRect(dc, &grow(c, out), HBRUSH(GetStockObject(stock).0));
        }
        let line = |n: i32| RECT { top: l.top + LENS + 3 + n * 20, bottom: l.top + LENS + 23 + n * 20, ..l };
        win::text(dc, self.bold, &self.hex(), line(0), win::WHITE, DT_CENTER);
        match self.copied {
            Some(true) => win::text(dc, self.bold, tr("Copied", "คัดลอกแล้ว"), line(1), win::WHITE, DT_CENTER),
            Some(false) => win::text(dc, self.bold, tr("Not copied", "คัดลอกไม่ได้"), line(1), win::WHITE, DT_CENTER),
            None => win::text(dc, self.font, &format!("{mx}, {my}"), line(1), win::SOFT, DT_CENTER),
        }

        if !self.dragging {
            self.draw_hint(dc);
        }
    }

    /// Picture or video, then what each key does.
    unsafe fn draw_hint(&self, dc: HDC) {
        let modes = [(tr("Image", "ภาพ"), "", Mode::Picture), (tr("Long page", "หน้ายาว"), "L", Mode::LongPage), (tr("Video", "วิดีโอ"), "V", Mode::Video)];
        let keys = [
            (tr("Drag", "ลาก"), tr("area", "พื้นที่")),
            (tr("Click", "คลิก"), if self.mode == Mode::LongPage { tr("page", "หน้าเว็บ") } else { tr("window", "หน้าต่าง") }),
            ("Enter", tr("screen", "เต็มจอ")),
            ("C", tr("copy colour", "คัดลอกสี")),
            ("Esc", tr("cancel", "ยกเลิก")),
        ];
        // A long page is one window; a whole screen does not scroll.
        let keys = keys.iter().filter(|k| k.0 != "Enter" || self.mode != Mode::LongPage);
        let (bold, font) = (|t: &str| win::text_width(dc, self.bold, t), |t: &str| win::text_width(dc, self.font, t));
        let tab = |m: &(&str, &str, Mode)| bold(m.0) + 26 + if m.1.is_empty() { 0 } else { font(m.1) + 8 };
        let wide: i32 = modes.iter().map(tab).sum::<i32>() + 14 + keys.clone().map(|k| bold(k.0) + font(k.1) + 38).sum::<i32>();
        let h = self.hint;
        let left = ((h.left + h.right - wide) / 2).max(h.left);
        let r = RECT { left, right: left + wide, ..h };
        win::tile(dc, r, 11, win::BLACK);
        let mut x = r.left + 6;
        let mut tabs = [RECT::default(); 3];
        for (n, m) in modes.iter().enumerate() {
            let on = m.2 == self.mode;
            let b = RECT { left: x, right: x + tab(m), top: r.top + 6, bottom: r.bottom - 6 };
            tabs[n] = b;
            if on {
                win::tile(dc, b, 6, win::WHITE);
            }
            win::text(dc, self.bold, m.0, RECT { left: b.left + 13, ..b }, if on { win::BLACK } else { win::WHITE }, DT_LEFT);
            win::text(dc, self.font, m.1, RECT { left: b.left + 21 + bold(m.0), ..b }, if on { 0x5A5A5A } else { win::SOFT }, DT_LEFT);
            x = b.right;
        }
        self.tabs.set(tabs);
        x += 12;
        for (key, what) in keys {
            let b = RECT { left: x, right: x + bold(key) + 14, top: r.top + 9, bottom: r.bottom - 9 };
            win::tile(dc, b, 5, win::RAISED);
            win::text(dc, self.bold, key, b, win::WHITE, DT_CENTER);
            win::text(dc, self.font, what, RECT { left: b.right + 7, right: r.right, ..r }, win::SOFT, DT_LEFT);
            x = b.right + 7 + font(what) + 17;
        }
    }
}

fn point(l: LPARAM) -> POINT {
    POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut State;
    if p.is_null() {
        return DefWindowProcW(h, m, w, l);
    }
    let s = &mut *p;
    // The colour was taken; nothing more to choose.
    if s.copied.is_some() && matches!(m, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP) {
        return LRESULT(0);
    }
    match m {
        WM_TIMER => s.done = true,
        WM_PAINT => s.paint(h),
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEMOVE => {
            s.mouse = point(l);
            if let Some(a) = s.start {
                s.dragging |= (a.x - s.mouse.x).abs() > 4 || (a.y - s.mouse.y).abs() > 4;
            }
            s.refresh(h);
        }
        WM_LBUTTONDOWN => {
            s.mouse = point(l);
            if let Some(n) = s.tabs.get().iter().position(|r| has(r, s.mouse)) {
                s.switch(h, [Mode::Picture, Mode::LongPage, Mode::Video][n]);
                return LRESULT(0);
            }
            s.start = Some(s.mouse);
            SetCapture(h);
        }
        WM_LBUTTONUP if s.start.is_some() => {
            s.mouse = point(l);
            // Shaky or returned to where it began: that is a click.
            s.dragging &= s.start.is_some_and(|a| (a.x - s.mouse.x).abs() > 4 && (a.y - s.mouse.y).abs() > 4);
            let t = s.target();
            s.finish(t);
            let _ = ReleaseCapture();
        }
        WM_RBUTTONUP | WM_CLOSE => s.done = true,
        WM_KEYDOWN => {
            let step = |dx, dy| {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let _ = SetCursorPos(p.x + dx, p.y + dy);
            };
            match VIRTUAL_KEY(w.0 as u16) {
                VK_ESCAPE => s.done = true,
                _ if s.copied.is_some() => {}
                VK_C => {
                    let r = win::copy_text(&s.hex());
                    if let Err(e) = &r {
                        jab_core::log::write(&format!("colour not copied: {e}"));
                    }
                    s.copied = Some(r.is_ok());
                    s.refresh(h);
                    SetTimer(Some(h), 1, COPIED_MS, None);
                }
                VK_RETURN => {
                    let r = if s.mode == Mode::LongPage { s.target() } else { s.monitor() };
                    s.finish(r);
                }
                VK_V => s.switch(h, if s.mode == Mode::Video { Mode::Picture } else { Mode::Video }),
                VK_L => s.switch(h, if s.mode == Mode::LongPage { Mode::Picture } else { Mode::LongPage }),
                VK_LEFT => step(-1, 0),
                VK_RIGHT => step(1, 0),
                VK_UP => step(0, -1),
                VK_DOWN => step(0, 1),
                _ => {}
            }
        }
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

/// Show the overlay and wait for a choice. `None` when cancelled.
pub fn select(img: &Image, origin: POINT, mode: Mode, on_video: fn()) -> Result<Option<Choice>> {
    unsafe {
        let class = w!("jabjor.Overlay");
        // Registering twice fails harmlessly.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_CROSS)?,
            ..Default::default()
        });
        let local = |r: RECT| shift(r, -origin.x, -origin.y);
        let mut windows: Vec<Pane> = vec![];
        let _ = EnumWindows(Some(add_window), LPARAM(&mut windows as *mut _ as isize));
        let mut mouse = POINT::default();
        let _ = GetCursorPos(&mut mouse);
        let m = local(monitor_at(mouse));
        let (hw, cx) = (920.min(m.right - m.left - 20), (m.left + m.right) / 2);
        let mut s = Box::new(State {
            bright: Mem::new(img, false)?,
            dim: Mem::new(img, true)?,
            size: (img.w as i32, img.h as i32),
            windows: windows.into_iter().map(|w| Pane { frame: local(w.frame), parts: w.parts.into_iter().map(local).collect() }).collect(),
            monitors: monitors().into_iter().map(local).collect(),
            mouse: POINT { x: mouse.x - origin.x, y: mouse.y - origin.y },
            start: None,
            dragging: false,
            mode,
            tabs: Cell::default(),
            hint: RECT { left: cx - hw / 2, top: m.top + 24, right: cx + hw / 2, bottom: m.top + 68 },
            font: win::ui_font(14, false),
            bold: win::ui_font(14, true),
            shown: vec![],
            result: None,
            done: false,
            copied: None,
            on_video,
        });
        let h = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class, w!("JabJor"), WS_POPUP,
            origin.x, origin.y, s.size.0, s.size.1,
            None, None, None, None,
        )?;
        SetWindowLongPtrW(h, GWLP_USERDATA, &mut *s as *mut State as isize);
        hook::OVERLAY.store(h.0 as isize, Relaxed);
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
        s.refresh(h);
        let mut msg = MSG::default();
        while !s.done && GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        hook::OVERLAY.store(0, Relaxed);
        SetWindowLongPtrW(h, GWLP_USERDATA, 0);
        let _ = DestroyWindow(h);
        let _ = DeleteObject(s.font.into());
        let _ = DeleteObject(s.bold.into());
        if msg.message == WM_QUIT {
            PostQuitMessage(0);
        }
        Ok(s.result.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws the overlay on a made-up desktop, off screen. Set JAB_LOOK to a folder to keep the pictures.
    #[test]
    fn overlay_marks_the_selection_and_dims_the_rest() {
        let (w, h) = (1280, 720);
        let mut desk = Image::new(w, h);
        for (n, p) in desk.px.chunks_exact_mut(4).enumerate() {
            let (x, y) = (n as u32 % w, n as u32 / w);
            p.copy_from_slice(&if x / 80 % 2 == y / 80 % 2 { [240, 240, 240, 255] } else { [200, 120, 40, 255] });
        }
        for (name, dragging, mode) in [("window", false, Mode::Picture), ("page", false, Mode::LongPage), ("video", false, Mode::Video), ("drag", true, Mode::Picture), ("colour", false, Mode::Picture)] {
            unsafe {
                let s = State {
                    bright: Mem::new(&desk, false).unwrap(),
                    dim: Mem::new(&desk, true).unwrap(),
                    size: (w as i32, h as i32),
                    windows: vec![Pane {
                        frame: RECT { left: 200, top: 140, right: 900, bottom: 560 },
                        parts: vec![RECT { left: 200, top: 220, right: 900, bottom: 560 }],
                    }],
                    monitors: vec![RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 }],
                    mouse: POINT { x: 760, y: 430 },
                    start: dragging.then_some(POINT { x: 330, y: 190 }),
                    dragging,
                    mode,
                    tabs: Cell::default(),
                    hint: RECT { left: 180, top: 24, right: 1100, bottom: 68 },
                    font: win::ui_font(14, false),
                    bold: win::ui_font(14, true),
                    shown: vec![],
                    result: None,
                    done: false,
                    copied: (name == "colour").then_some(true),
                    on_video: || {},
                };
                s.draw(s.dim.dc);
                let _ = GdiFlush();
                let at = |x, y| GetPixel(s.dim.dc, x, y).0;
                assert!(["#F0F0F0", "#2878C8"].contains(&s.hex().as_str()), "{}", s.hex());
                let t = s.target();
                assert_eq!(t.top == 220, mode == Mode::LongPage, "{name}: only a long page picks the inner part");
                assert_eq!(at(t.left + 5, t.top + 5), GetPixel(s.bright.dc, t.left + 5, t.top + 5).0, "{name}: selection is not dimmed");
                assert_eq!(at(t.left - 1, t.top + 60), 0xFFFFFF, "{name}: outline");
                assert_ne!(at(20, 700), GetPixel(s.bright.dc, 20, 700).0, "{name}: the rest is dimmed");
                if let Some(dir) = std::env::var_os("JAB_LOOK") {
                    let mut out = Image::new(w, h);
                    for (n, p) in out.px.chunks_exact_mut(4).enumerate() {
                        let c = at((n as u32 % w) as i32, (n as u32 / w) as i32);
                        p.copy_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]);
                    }
                    out.save_png(&std::path::Path::new(&dir).join(format!("overlay-{name}.png"))).unwrap();
                }
            }
        }
    }
}
