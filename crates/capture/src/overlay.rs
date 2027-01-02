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
    /// Areas inside the window: a browser's page, a list of files.
    parts: Vec<RECT>,
}

struct Picked {
    rect: RECT,
    /// Where the mouse was when it was chosen.
    spot: POINT,
    /// Taken with a click and not changed since: a window or a screen, not a part of it.
    whole: bool,
    held: Option<Held>,
}
struct Held {
    what: Hold,
    /// Where the button was. The bar may move while it is pressed, when a typed size takes effect.
    zone: RECT,
    from: POINT,
    rect: RECT,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Hold {
    /// The sides that follow the mouse: left, top, right, bottom. All four move the area.
    Sides([bool; 4]),
    Bar(Offer),
}
/// What the bar has for a chosen area.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Offer {
    Take(Mode),
    /// The size, to be typed.
    Width,
    Height,
    Again,
    Cancel,
    /// The room between the buttons.
    Nothing,
}
/// Each button's icon, name and key, from left to right.
fn offers() -> [(Offer, &'static str, &'static str, &'static str); 5] {
    [
        (Offer::Take(Mode::Picture), "\u{E722}", tr("Image", "ภาพ"), "Enter"),
        (Offer::Take(Mode::LongPage), "\u{EC8F}", tr("Long page", "หน้ายาว"), "L"),
        (Offer::Take(Mode::Video), "\u{E714}", tr("Video", "วิดีโอ"), "V"),
        (Offer::Again, "\u{E72C}", tr("Choose again", "เลือกใหม่"), ""),
        (Offer::Cancel, "\u{E711}", tr("Cancel", "ยกเลิก"), "Esc"),
    ]
}
/// Height of the bar.
const BAR: i32 = 68;
/// How near to a side counts as taking hold of it.
const REACH: i32 = 9;
/// An area is never pulled smaller than this.
const SMALLEST: i32 = 8;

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
    /// Turned with the wheel: 0 takes the window under the mouse, less the screen, more a part inside the window.
    depth: usize,
    mode: Mode,
    /// Where each mode was drawn, so it can be clicked.
    tabs: Cell<[RECT; 3]>,
    hint: RECT,
    font: HFONT,
    bold: HFONT,
    shown: Vec<RECT>,
    /// Ask what to do with the area, instead of taking a picture of it at once.
    ask: bool,
    /// The chosen area. It can still be changed until something in the bar is chosen.
    picked: Option<Picked>,
    /// The size being typed: the width or the height, and its digits so far.
    typing: Option<(Offer, String)>,
    icons: HFONT,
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

/// Shown to Windows, but not to people: some programs keep a window over the whole screen that is fully see-through.
unsafe fn unseen(h: HWND) -> bool {
    let (mut alpha, mut how) = (255u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS::default());
    GetLayeredWindowAttributes(h, None, Some(&mut alpha), Some(&mut how)).is_ok() && how.contains(LWA_ALPHA) && alpha == 0
}
/// The desktop spans all monitors. Pointing at it means the one monitor.
unsafe fn desktop(h: HWND) -> bool {
    let mut name = [0u16; 16];
    let n = GetClassNameW(h, &mut name) as usize;
    ["Progman", "WorkerW"].contains(&String::from_utf16_lossy(&name[..n]).as_str())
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
    if IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && cloaked == 0 && ex & WS_EX_TRANSPARENT.0 == 0 && !unseen(h) && !desktop(h) {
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
    /// What can be taken where the mouse is, from large to small: the screen, the window, then parts inside it.
    fn layers(&self) -> Vec<RECT> {
        let mut v = vec![self.monitor()];
        if let Some(w) = self.windows.iter().find(|w| has(&w.frame, self.mouse)) {
            v.push(w.frame);
            let size = |r: &RECT| (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
            let mut parts: Vec<RECT> = w.parts.iter().map(|r| clip(*r, w.frame)).filter(|r| has(r, self.mouse)).collect();
            parts.sort_by_key(|r| -size(r));
            for r in parts {
                // Windows are built of many layers of nearly the same size. Each turn of the wheel should show.
                if size(&r) * 100 < size(&v[v.len() - 1]) * 97 {
                    v.push(r);
                }
            }
        }
        v
    }
    fn layer(&self) -> usize {
        self.depth.min(self.layers().len() - 1)
    }
    fn turn(&mut self, smaller: bool) {
        let n = self.layer();
        self.depth = if smaller { (n + 1).min(self.layers().len() - 1) } else { n.saturating_sub(1) };
    }
    fn held(&self) -> Option<Hold> {
        self.picked.as_ref()?.held.as_ref().map(|h| h.what)
    }
    /// The area is chosen and the bar is there to say what to do with it.
    fn asking(&self) -> bool {
        self.picked.is_some() && !matches!(self.held(), Some(Hold::Sides(_)))
    }
    /// The bar for a chosen area, and what is in it: below the area, else above it, else inside it.
    fn bar(&self) -> (RECT, Vec<(Offer, RECT)>) {
        let t = clip(self.target(), self.bounds());
        let m = self.monitors.iter().find(|r| self.picked.as_ref().is_some_and(|p| has(r, p.spot))).copied().unwrap_or(self.monitor());
        let mut x = 6;
        let mut v = vec![];
        for (offer, _, name, key) in offers() {
            if offer == Offer::Again {
                x += 8;
                for field in [Offer::Width, Offer::Height] {
                    v.push((field, RECT { left: x, top: 18, right: x + 62, bottom: BAR - 18 }));
                    x += 62 + 20;
                }
                x -= 6;
            }
            let wide = unsafe { win::text_width(self.dim.dc, self.bold, name) + if key.is_empty() { 0 } else { win::text_width(self.dim.dc, self.font, key) + 7 } };
            let wide = (wide + 26).max(68);
            v.push((offer, RECT { left: x, top: 6, right: x + wide, bottom: BAR - 6 }));
            x += wide + 6;
        }
        let top = if t.bottom + BAR + 16 <= m.bottom {
            t.bottom + 12
        } else if t.top - BAR - 16 >= m.top {
            t.top - BAR - 12
        } else {
            t.bottom.min(m.bottom) - BAR - 16
        };
        let left = ((t.left + t.right - x) / 2).min(m.right - x - 8).max(m.left + 8);
        v.iter_mut().for_each(|b| b.1 = shift(b.1, left, top));
        (RECT { left, top, right: left + x, bottom: top + BAR }, v)
    }
    /// What a press at the mouse would take hold of in the chosen area. `None` starts a new area.
    fn reach(&self) -> Option<Hold> {
        let (r, p) = (self.picked.as_ref()?.rect, self.mouse);
        let (bar, inside) = self.bar();
        if has(&bar, p) {
            return Some(Hold::Bar(inside.iter().find(|b| has(&b.1, p)).map_or(Offer::Nothing, |b| b.0)));
        }
        if !has(&grow(r, REACH), p) {
            return None;
        }
        // In a narrow area the middle is still for moving it.
        let near = |inward: i32, size: i32| inward <= REACH.min(size / 4);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let sides = [near(p.x - r.left, w), near(p.y - r.top, h), near(r.right - p.x, w), near(r.bottom - p.y, h)];
        Some(Hold::Sides(if sides.contains(&true) { sides } else { [true; 4] }))
    }
    /// The held sides, or the whole area, go where the mouse is.
    fn pull(&mut self) {
        let (b, p) = (self.bounds(), self.mouse);
        let Some(k) = self.picked.as_mut() else { return };
        let Some(Held { what: Hold::Sides(s), from, rect: r, .. }) = k.held else { return };
        let (mut dx, mut dy) = (p.x - from.x, p.y - from.y);
        let mut new = r;
        if s == [true; 4] {
            dx = dx.clamp(b.left - r.left, (b.right - r.right).max(b.left - r.left));
            dy = dy.clamp(b.top - r.top, (b.bottom - r.bottom).max(b.top - r.top));
            new = shift(r, dx, dy);
        } else {
            if s[0] {
                new.left = (r.left + dx).clamp(b.left, r.right - SMALLEST);
            }
            if s[1] {
                new.top = (r.top + dy).clamp(b.top, r.bottom - SMALLEST);
            }
            if s[2] {
                new.right = (r.right + dx).clamp(r.left + SMALLEST, b.right);
            }
            if s[3] {
                new.bottom = (r.bottom + dy).clamp(r.top + SMALLEST, b.bottom);
            }
        }
        k.whole &= new == r;
        k.rect = new;
    }
    /// The area is chosen: ask what to do with it, or take the picture.
    fn pick(&mut self) {
        let r = clip(self.target(), self.bounds());
        if !self.ask || self.mode != Mode::Picture {
            return self.finish(r);
        }
        let whole = !self.dragging && self.layer() <= 1;
        (self.start, self.dragging) = (None, false);
        if r.right - r.left >= SMALLEST && r.bottom - r.top >= SMALLEST {
            self.picked = Some(Picked { rect: r, spot: self.mouse, whole, held: None });
        }
    }
    /// Type the width or the height, or stop typing. What was typed takes effect.
    fn type_in(&mut self, field: Option<Offer>) {
        if let (Some((f, t)), Some(k)) = (self.typing.take(), self.picked.as_mut()) {
            if let Ok(n) = t.parse::<i32>() {
                let (r, b) = (k.rect, RECT { left: 0, top: 0, right: self.size.0, bottom: self.size.1 });
                // From the upper left corner. Where there is no room, the area moves back.
                if f == Offer::Width {
                    let n = n.clamp(SMALLEST, b.right);
                    k.rect.left = r.left.min(b.right - n);
                    k.rect.right = k.rect.left + n;
                } else {
                    let n = n.clamp(SMALLEST, b.bottom);
                    k.rect.top = r.top.min(b.bottom - n);
                    k.rect.bottom = k.rect.top + n;
                }
                k.whole &= k.rect == r;
            }
        }
        self.typing = field.map(|f| (f, String::new()));
        hook::TYPING.store(field.is_some(), Relaxed);
    }
    /// Something in the bar was chosen.
    fn take(&mut self, offer: Offer) {
        match offer {
            Offer::Take(mode) => self.go(mode),
            Offer::Width | Offer::Height => self.type_in(Some(offer)),
            Offer::Again => self.picked = None,
            Offer::Cancel => self.done = true,
            Offer::Nothing => {}
        }
    }
    fn go(&mut self, mode: Mode) {
        let Some(k) = self.picked.take() else { return };
        self.mouse = k.spot;
        self.mode = mode;
        // Of a whole window, a long page is only the part that scrolls.
        let rect = if mode == Mode::LongPage && k.whole { self.target() } else { k.rect };
        if mode == Mode::Video {
            (self.on_video)();
        }
        self.finish(rect);
    }
    fn target(&self) -> RECT {
        if let Some(k) = &self.picked {
            return k.rect;
        }
        match self.start {
            Some(s) if self.dragging => norm(s, self.mouse),
            _ if self.mode != Mode::LongPage => self.layers()[self.layer()],
            _ => match self.windows.iter().find(|w| has(&w.frame, self.mouse)) {
                // For a long page, only the part that scrolls: a browser's page without its toolbar.
                Some(w) => {
                    let parts = w.parts.iter().filter(|r| has(r, self.mouse));
                    let r = parts.min_by_key(|r| (r.right - r.left) as i64 * (r.bottom - r.top) as i64).map_or(w.frame, |r| clip(*r, w.frame));
                    clip(r, self.monitor())
                }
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
    /// What the outline is around, for the size label.
    fn name(&self) -> &'static str {
        match self.layer() {
            _ if self.dragging || self.picked.is_some() || self.mode == Mode::LongPage => "",
            0 => tr("Screen", "เต็มจอ"),
            1 => tr("Window", "หน้าต่าง"),
            _ => tr("Part of window", "ส่วนในหน้าต่าง"),
        }
    }
    fn label(&self) -> String {
        let t = clip(self.target(), self.bounds());
        let gap = if self.name().is_empty() { "" } else { "   " };
        format!("{}{gap}{} × {}", self.name(), t.right - t.left, t.bottom - t.top)
    }
    /// Size label: under the selection, or inside it when there is no room below.
    fn tag(&self) -> RECT {
        let (t, m) = (clip(self.target(), self.bounds()), self.monitor());
        let top = if t.bottom + 38 <= m.bottom { t.bottom + 10 } else { t.bottom - 38 };
        let wide = if self.name().is_empty() { 130 } else { 230 };
        let left = t.left.min(m.right - wide - 4).max(m.left);
        RECT { left, top, right: left + wide, bottom: top + 28 }
    }
    /// Repaint only what changed since the last frame.
    unsafe fn refresh(&mut self, h: HWND) {
        let mut now = vec![grow(self.target(), EDGE)];
        if self.asking() {
            now.push(self.bar().0);
        } else {
            now.extend([grow(self.lens(), 2), self.tag()]);
        }
        if !self.dragging && self.picked.is_none() {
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

        if self.asking() {
            return self.draw_bar(dc);
        }
        let g = self.tag();
        win::tile(dc, g, 7, win::BLACK);
        let mut words = g;
        if self.mode == Mode::Video {
            let y = (g.top + g.bottom) / 2;
            win::tile(dc, RECT { left: g.left + 11, top: y - 5, right: g.left + 21, bottom: y + 5 }, 5, win::LIVE);
            words.left += 16;
        }
        win::text(dc, self.bold, &self.label(), words, win::WHITE, DT_CENTER);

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

        if !self.dragging && self.picked.is_none() {
            self.draw_hint(dc);
        }
    }

    /// What can be done with the chosen area, and its size.
    unsafe fn draw_bar(&self, dc: HDC) {
        let (r, inside) = self.bar();
        win::tile(dc, r, 12, win::BLACK);
        let t = self.target();
        let mut buttons = offers().into_iter();
        for (offer, b) in inside {
            let over = has(&b, self.mouse);
            if matches!(offer, Offer::Width | Offer::Height) {
                let n = if offer == Offer::Width { t.right - t.left } else { t.bottom - t.top };
                let typed = self.typing.as_ref().filter(|k| k.0 == offer).map(|k| k.1.as_str());
                let (back, ink) = if typed.is_some() { (win::WHITE, win::BLACK) } else { (win::BLACK, win::WHITE) };
                win::tile(dc, b, 6, if over || typed.is_some() { win::WHITE } else { 0x5A5A5A });
                win::tile(dc, grow(b, -1), 5, back);
                // The old number stays until a digit replaces it.
                let shown = typed.filter(|t| !t.is_empty()).map_or(n.to_string(), str::to_string);
                win::text(dc, self.bold, &shown, b, ink, DT_CENTER);
                if typed.is_some() {
                    let x = (b.left + b.right + win::text_width(dc, self.bold, &shown)) / 2 + 2;
                    win::fill(dc, RECT { left: x, top: b.top + 7, right: x + 1, bottom: b.bottom - 7 }, win::BLACK);
                }
                if offer == Offer::Width {
                    win::text(dc, self.font, "×", RECT { left: b.right, right: b.right + 20, ..b }, win::SOFT, DT_CENTER);
                }
                continue;
            }
            let Some((_, icon, name, key)) = buttons.next() else { continue };
            let (ink, soft) = if over { (win::BLACK, 0x5A5A5A) } else { (win::WHITE, win::SOFT) };
            win::tile(dc, b, 8, if over { win::WHITE } else { win::RAISED });
            win::text(dc, self.icons, icon, RECT { top: b.top + 7, bottom: b.top + 31, ..b }, ink, DT_CENTER);
            let line = RECT { top: b.top + 32, bottom: b.top + 52, ..b };
            if key.is_empty() {
                win::text(dc, self.bold, name, line, ink, DT_CENTER);
            } else {
                let wide = win::text_width(dc, self.bold, name) + 7 + win::text_width(dc, self.font, key);
                let x = (b.left + b.right - wide) / 2;
                win::text(dc, self.bold, name, RECT { left: x, ..line }, ink, DT_LEFT);
                win::text(dc, self.font, key, RECT { right: x + wide, ..line }, soft, DT_RIGHT);
            }
        }
    }

    /// Picture or video, then what each key does.
    unsafe fn draw_hint(&self, dc: HDC) {
        let modes = [(tr("Image", "ภาพ"), "", Mode::Picture), (tr("Long page", "หน้ายาว"), "L", Mode::LongPage), (tr("Video", "วิดีโอ"), "V", Mode::Video)];
        let keys = [
            (tr("Drag", "ลาก"), tr("area", "พื้นที่")),
            (tr("Click", "คลิก"), if self.mode == Mode::LongPage { tr("page", "หน้าเว็บ") } else { tr("outlined", "ส่วนที่ครอบ") }),
            (tr("Wheel", "ล้อเมาส์"), tr("resize", "ขยายหรือย่อ")),
            ("Enter", tr("screen", "เต็มจอ")),
            ("C", tr("copy colour", "คัดลอกสี")),
            ("Esc", tr("cancel", "ยกเลิก")),
        ];
        // A long page is one window; a whole screen does not scroll.
        let keys = keys.iter().filter(|k| self.mode != Mode::LongPage || !["Enter", tr("Wheel", "ล้อเมาส์")].contains(&k.0));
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
            if s.picked.is_some() {
                s.pull();
                // Gets the recorder ready while the button is being pressed.
                if s.held().is_none() && s.reach() == Some(Hold::Bar(Offer::Take(Mode::Video))) {
                    (s.on_video)();
                }
            }
            if let Some(a) = s.start {
                s.dragging |= (a.x - s.mouse.x).abs() > 4 || (a.y - s.mouse.y).abs() > 4;
            }
            s.refresh(h);
        }
        WM_SETCURSOR if s.picked.is_some() => {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let _ = ScreenToClient(h, &mut p);
            let was = std::mem::replace(&mut s.mouse, p);
            let shape = match s.held().or_else(|| s.reach()) {
                Some(Hold::Bar(Offer::Nothing)) => IDC_ARROW,
                Some(Hold::Bar(Offer::Width | Offer::Height)) => IDC_IBEAM,
                Some(Hold::Bar(_)) => IDC_HAND,
                Some(Hold::Sides([true, true, true, true])) => IDC_SIZEALL,
                Some(Hold::Sides([true, true, ..] | [_, _, true, true])) => IDC_SIZENWSE,
                Some(Hold::Sides([_, true, true, _] | [true, _, _, true])) => IDC_SIZENESW,
                Some(Hold::Sides([_, true, ..] | [.., true])) => IDC_SIZENS,
                Some(Hold::Sides(_)) => IDC_SIZEWE,
                None => IDC_CROSS,
            };
            s.mouse = was;
            if let Ok(c) = LoadCursorW(None, shape) {
                SetCursor(Some(c));
            }
            return LRESULT(1);
        }
        WM_MOUSEWHEEL if s.picked.is_none() && !s.dragging && s.mode != Mode::LongPage => {
            s.turn(((w.0 >> 16) as i16) < 0);
            s.refresh(h);
        }
        WM_LBUTTONDOWN => {
            s.mouse = point(l);
            if let Some(what) = s.reach() {
                let from = s.mouse;
                let zone = s.bar().1.into_iter().find(|b| has(&b.1, from)).map_or(RECT::default(), |b| b.1);
                s.type_in(None);
                if let Some(k) = s.picked.as_mut() {
                    k.held = Some(Held { what, zone, from, rect: k.rect });
                }
                SetCapture(h);
                s.refresh(h);
                return LRESULT(0);
            }
            // Away from the chosen area: choose another one.
            s.type_in(None);
            let again = s.picked.take().is_some();
            if let Some(n) = s.tabs.get().iter().position(|r| !again && has(r, s.mouse)) {
                s.switch(h, [Mode::Picture, Mode::LongPage, Mode::Video][n]);
                return LRESULT(0);
            }
            s.start = Some(s.mouse);
            SetCapture(h);
            s.refresh(h);
        }
        WM_LBUTTONUP if s.held().is_some() => {
            s.mouse = point(l);
            s.pull();
            let _ = ReleaseCapture();
            let held = s.picked.as_mut().and_then(|k| k.held.take());
            if let Some(Held { what: Hold::Bar(offer), zone, .. }) = held {
                if has(&zone, s.mouse) {
                    s.take(offer);
                }
            }
            s.refresh(h);
        }
        WM_LBUTTONUP if s.start.is_some() => {
            s.mouse = point(l);
            // Shaky or returned to where it began: that is a click.
            s.dragging &= s.start.is_some_and(|a| (a.x - s.mouse.x).abs() > 4 && (a.y - s.mouse.y).abs() > 4);
            s.pick();
            let _ = ReleaseCapture();
            s.refresh(h);
        }
        WM_RBUTTONUP | WM_CLOSE => s.done = true,
        WM_KEYDOWN => {
            let step = |dx, dy| {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let _ = SetCursorPos(p.x + dx, p.y + dy);
            };
            let key = VIRTUAL_KEY(w.0 as u16);
            if let Some((field, digits)) = s.typing.as_mut() {
                let other = if *field == Offer::Width { Offer::Height } else { Offer::Width };
                match key {
                    VK_BACK => drop(digits.pop()),
                    VK_RETURN => s.type_in(None),
                    VK_TAB => s.type_in(Some(other)),
                    VK_ESCAPE => {
                        digits.clear();
                        s.type_in(None);
                    }
                    _ => {
                        if let Some(n) = hook::digit(key).filter(|_| digits.len() < 5) {
                            digits.push((b'0' + n as u8) as char);
                        }
                    }
                }
                s.refresh(h);
                return LRESULT(0);
            }
            match key {
                VK_ESCAPE => s.done = true,
                _ if s.copied.is_some() => {}
                VK_RETURN if s.picked.is_some() => s.go(Mode::Picture),
                VK_L if s.picked.is_some() => s.go(Mode::LongPage),
                VK_V if s.picked.is_some() => s.go(Mode::Video),
                VK_C if s.picked.is_some() => {}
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
pub fn select(img: &Image, origin: POINT, mode: Mode, ask: bool, on_video: fn()) -> Result<Option<Choice>> {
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
        let (hw, cx) = (1100.min(m.right - m.left - 20), (m.left + m.right) / 2);
        let mut s = Box::new(State {
            bright: Mem::new(img, false)?,
            dim: Mem::new(img, true)?,
            size: (img.w as i32, img.h as i32),
            windows: windows.into_iter().map(|w| Pane { frame: local(w.frame), parts: w.parts.into_iter().map(local).collect() }).collect(),
            monitors: monitors().into_iter().map(local).collect(),
            mouse: POINT { x: mouse.x - origin.x, y: mouse.y - origin.y },
            start: None,
            dragging: false,
            depth: 1,
            mode,
            tabs: Cell::default(),
            hint: RECT { left: cx - hw / 2, top: m.top + 24, right: cx + hw / 2, bottom: m.top + 68 },
            font: win::ui_font(14, false),
            bold: win::ui_font(14, true),
            shown: vec![],
            ask,
            picked: None,
            typing: None,
            icons: win::icon_font(20),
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
        hook::TYPING.store(false, Relaxed);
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
        let _ = DeleteObject(s.icons.into());
        if msg.message == WM_QUIT {
            PostQuitMessage(0);
        }
        Ok(s.result.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wheel_goes_from_the_screen_to_the_parts_of_a_window() {
        let area = |l, t, r, b| RECT { left: l, top: t, right: r, bottom: b };
        let (window, page, list) = (area(200, 140, 900, 560), area(200, 220, 900, 560), area(400, 230, 890, 550));
        let desk = Image::new(8, 8);
        let mut s = unsafe {
            State {
                bright: Mem::new(&desk, false).unwrap(), dim: Mem::new(&desk, true).unwrap(), size: (3000, 720),
                // The same area again, and nearly so: not worth a turn of the wheel.
                windows: vec![Pane { frame: window, parts: vec![list, window, page, area(201, 221, 899, 559)] }],
                monitors: vec![area(0, 0, 1280, 720), area(1280, 0, 3000, 720)],
                mouse: POINT { x: 760, y: 430 }, start: None, dragging: false, depth: 1, mode: Mode::Picture, tabs: Cell::default(), hint: RECT::default(),
                font: HFONT::default(), bold: HFONT::default(), shown: vec![], ask: true, picked: None, typing: None, icons: HFONT::default(), result: None, done: false, copied: None, on_video: || {},
            }
        };
        assert_eq!(s.target(), window, "the window under the mouse, without turning anything");
        for want in [page, list, list] {
            s.turn(true);
            assert_eq!(s.target(), want);
        }
        for want in [page, window, area(0, 0, 1280, 720), area(0, 0, 1280, 720)] {
            s.turn(false);
            assert_eq!(s.target(), want);
        }
        s.turn(true);
        // Chosen: it stays, whatever the mouse does, until a side is pulled.
        s.pick();
        s.mouse = POINT { x: 20, y: 20 };
        assert_eq!((s.target(), s.done, s.reach()), (window, false, None));
        let mut drag = |from: (i32, i32), to: (i32, i32)| {
            s.mouse = POINT { x: from.0, y: from.1 };
            let what = s.reach().unwrap();
            let (from, zone, k) = (s.mouse, RECT::default(), s.picked.as_mut().unwrap());
            k.held = Some(Held { what, zone, from, rect: k.rect });
            s.mouse = POINT { x: to.0, y: to.1 };
            s.pull();
            s.picked.as_mut().unwrap().held = None;
            (what, s.target(), s.picked.as_ref().unwrap().whole)
        };
        assert_eq!(drag((500, 300), (500, 300)), (Hold::Sides([true; 4]), window, true), "a press without moving changes nothing");
        assert_eq!(drag((901, 561), (950, 600)), (Hold::Sides([false, false, true, true]), area(200, 140, 949, 599), false));
        assert_eq!(drag((198, 300), (100, 10)).1, area(102, 140, 949, 599), "one side");
        assert_eq!(drag((500, 141), (500, 5000)).1, area(102, 591, 949, 599), "never turned inside out");
        assert_eq!(drag((500, 591), (500, 140)).1, area(102, 140, 949, 599));
        assert_eq!(drag((500, 300), (-900, -900)).1, area(0, 0, 847, 459), "moved, but not off the screen");
        // The bar: each button does its own thing, on the area as it is now or on the part that scrolls.
        for (mode, whole, want) in [(Mode::Picture, true, window), (Mode::LongPage, true, list), (Mode::LongPage, false, window), (Mode::Video, true, window)] {
            (s.done, s.mode) = (false, Mode::Picture);
            s.picked = Some(Picked { rect: window, spot: POINT { x: 760, y: 430 }, whole, held: None });
            let b = s.bar().1.into_iter().find(|b| b.0 == Offer::Take(mode)).unwrap().1;
            s.mouse = POINT { x: b.left + 3, y: b.top + 3 };
            assert_eq!(s.reach(), Some(Hold::Bar(Offer::Take(mode))));
            s.take(Offer::Take(mode));
            assert_eq!((s.done, s.result.take().map(|c| (c.mode, c.rect))), (true, Some((mode, want))));
        }
        // A typed size counts from the upper left corner, and moves the area where there is no room.
        s.picked = Some(Picked { rect: window, spot: POINT { x: 760, y: 430 }, whole: true, held: None });
        for (field, digits, want) in [(Offer::Width, "640", area(200, 140, 840, 560)), (Offer::Height, "", area(200, 140, 840, 560)), (Offer::Height, "600", area(200, 120, 840, 720)), (Offer::Width, "99999", area(0, 120, 3000, 720)), (Offer::Height, "0", area(0, 120, 3000, 128))] {
            s.take(field);
            s.typing.as_mut().unwrap().1.push_str(digits);
            s.type_in(None);
            assert_eq!(s.target(), want, "{field:?} {digits}");
        }
        assert!(!s.picked.as_ref().unwrap().whole);
        s.take(Offer::Again);
        assert!(s.picked.is_none() && s.result.is_none());
        s.take(Offer::Cancel);
        assert!(s.done && s.result.is_none());
        (s.done, s.mode) = (false, Mode::Picture);
        s.mouse = POINT { x: 2000, y: 100 };
        assert_eq!(s.target(), area(1280, 0, 3000, 720), "beside the windows: the one monitor");
        s.mouse = POINT { x: 760, y: 430 };
        assert_eq!(s.target(), window, "and back on the window it is the window");
    }

    /// Draws the overlay on a made-up desktop, off screen. Set JAB_LOOK to a folder to keep the pictures.
    #[test]
    fn overlay_marks_the_selection_and_dims_the_rest() {
        let (w, h) = (1280, 720);
        let mut desk = Image::new(w, h);
        for (n, p) in desk.px.chunks_exact_mut(4).enumerate() {
            let (x, y) = (n as u32 % w, n as u32 / w);
            p.copy_from_slice(&if x / 80 % 2 == y / 80 % 2 { [240, 240, 240, 255] } else { [200, 120, 40, 255] });
        }
        for (name, dragging, mode) in [("window", false, Mode::Picture), ("page", false, Mode::LongPage), ("video", false, Mode::Video), ("drag", true, Mode::Picture), ("colour", false, Mode::Picture), ("chosen", false, Mode::Picture)] {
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
                    depth: 1,
                    mode,
                    tabs: Cell::default(),
                    hint: RECT { left: 90, top: 24, right: 1190, bottom: 68 },
                    font: win::ui_font(14, false),
                    bold: win::ui_font(14, true),
                    shown: vec![],
                    ask: true,
                    picked: (name == "chosen").then_some(Picked { rect: RECT { left: 200, top: 140, right: 900, bottom: 560 }, spot: POINT { x: 760, y: 430 }, whole: true, held: None }),
                    typing: (name == "chosen").then_some((Offer::Height, "42".into())),
                    icons: win::icon_font(20),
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
