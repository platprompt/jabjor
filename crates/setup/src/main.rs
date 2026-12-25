#![windows_subsystem = "windows"]
//! Installs jabjor for the current user, or removes it. One window; `/quiet` works without any.
//!
//! Installing: `/quiet /dir=<folder> /startup=0|1 /desktop=0|1`. Removing: `/quiet /settings=1`.
mod steps;

use jab_core::{lang::{self, tr}, log, win};
use std::{cell::RefCell, path::PathBuf};
use steps::{Fault, Plan, FILES, VERSION};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::*, LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};

const CLASS: PCWSTR = w!("jabjor.Setup");
const MSG_END: u32 = WM_APP + 1;
const TIMER: usize = 1;
/// Size inside the frame, before display scaling.
const SIZE: (i32, i32) = (460, 372);
const SIDE: i32 = 32;

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Go,
    Close,
    Folder,
    Startup,
    Desktop,
    Settings,
    Language,
}
#[derive(Clone, Copy, PartialEq)]
enum Page {
    Ask,
    Work,
    Done,
    Failed(Fault),
}
struct State {
    page: Page,
    plan: Plan,
    /// Version found before starting.
    old: Option<String>,
    hot: Option<Act>,
    down: Option<Act>,
    focus: Option<Act>,
    tick: i32,
}
thread_local!(static STATE: RefCell<Option<State>> = const { RefCell::new(None) });
/// None while the state is already in use, such as when a folder window sends messages here.
fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

fn removing() -> bool {
    FILES.is_empty()
}

struct Look {
    ground: u32,
    ink: u32,
    soft: u32,
    raised: u32,
    over: u32,
}
fn look(dark: bool) -> Look {
    if dark {
        Look { ground: win::BLACK, ink: win::WHITE, soft: win::SOFT, raised: win::RAISED, over: 0x3D3D3D }
    } else {
        Look { ground: win::WHITE, ink: win::BLACK, soft: 0x595959, raised: 0xE9E9E9, over: 0xDADADA }
    }
}

fn go_name(s: &State) -> &'static str {
    match (removing(), s.page, &s.old) {
        (_, Page::Failed(_), _) => tr("Try again", "ลองอีกครั้ง"),
        (true, ..) => tr("Remove", "ถอนออก"),
        (_, _, None) => tr("Install", "ติดตั้ง"),
        (_, _, Some(v)) if v == VERSION => tr("Reinstall", "ติดตั้งซ้ำ"),
        _ => tr("Update", "อัปเดต"),
    }
}
fn switches() -> &'static [Act] {
    if removing() { &[Act::Settings] } else { &[Act::Startup, Act::Desktop] }
}
/// Everything that can be pressed on this page, in Tab order, before display scaling.
fn places(s: &State) -> Vec<(Act, RECT)> {
    let r = |x: i32, y: i32, w: i32, h: i32| RECT { left: x, top: y, right: x + w, bottom: y + h };
    let (right, foot) = (SIZE.0 - SIDE, SIZE.1 - 60);
    let mut v = vec![];
    if s.page == Page::Ask || matches!(s.page, Page::Failed(Fault::Folder)) {
        let mut y = 134;
        if !removing() {
            v.push((Act::Folder, r(right - 88, y + 2, 88, 34)));
            y += 58;
        }
        if s.page == Page::Ask {
            for a in switches() {
                v.push((*a, r(SIDE, y, right - SIDE, 36)));
                y += 40;
            }
        }
    }
    match s.page {
        Page::Ask | Page::Failed(_) => {
            v.push((Act::Close, r(right - 236, foot, 104, 38)));
            v.push((Act::Go, r(right - 124, foot, 124, 38)));
        }
        Page::Done => v.push((Act::Close, r(right - 124, foot, 124, 38))),
        Page::Work => {}
    }
    v.push((Act::Language, r(SIDE - 10, foot + 2, 44, 34)));
    v
}

/// Shorten a path in the middle so its start and end stay readable.
unsafe fn fit(dc: HDC, f: HFONT, t: &str, w: i32) -> String {
    if win::text_width(dc, f, t) <= w {
        return t.into();
    }
    let c: Vec<char> = t.chars().collect();
    (4..c.len()).rev().step_by(2).map(|keep| {
        let (a, b) = (keep / 3, keep - keep / 3);
        format!("{}…{}", c[..a].iter().collect::<String>(), c[c.len() - b..].iter().collect::<String>())
    }).find(|t| win::text_width(dc, f, t) <= w).unwrap_or_else(|| "…".into())
}

unsafe fn mark(dc: HDC, x: i32, y: i32, n: i32, ground: u32) {
    let mut px = win::icon_pixels(n, ground == win::WHITE);
    for p in px.chunks_exact_mut(4) {
        let g = (p[0] as u32 * p[3] as u32 + (ground & 255) * (255 - p[3] as u32)) / 255;
        p[..3].fill(g as u8);
    }
    SetDIBitsToDevice(dc, x, y, n as u32, n as u32, 0, 0, 0, n as u32, px.as_ptr() as _, &win::dib_info(n, n), DIB_RGB_COLORS);
}

unsafe fn draw(dc: HDC, s: &State, l: Look, dpi: i32) {
    let z = |v: i32| v * dpi / 96;
    let zr = |r: RECT| RECT { left: z(r.left), top: z(r.top), right: z(r.right), bottom: z(r.bottom) };
    let line = |y: i32, h: i32| zr(RECT { left: SIDE, top: y, right: SIZE.0 - SIDE, bottom: y + h });
    let (big, bold, font, small) = (win::ui_font(z(26), true), win::ui_font(z(14), true), win::ui_font(z(14), false), win::ui_font(z(13), false));
    win::fill(dc, zr(RECT { left: 0, top: 0, right: SIZE.0 + 1, bottom: SIZE.1 + 1 }), l.ground);
    mark(dc, z(SIDE), z(34), z(60), l.ground);

    let (title, sub) = match s.page {
        Page::Ask if removing() => (tr("Remove jabjor?", "ถอน jabjor ออกไหม"), format!("{} {VERSION}", tr("Version", "เวอร์ชัน"))),
        Page::Ask => ("jabjor", match &s.old {
            Some(v) if v != VERSION => format!("{} {v}, {} {VERSION}", tr("Installed", "ที่มีอยู่"), tr("new", "ใหม่")),
            _ => format!("{} {VERSION}", tr("Version", "เวอร์ชัน")),
        }),
        Page::Work if removing() => (tr("Removing", "กำลังถอน"), String::new()),
        Page::Work => (tr("Installing", "กำลังติดตั้ง"), String::new()),
        Page::Done if removing() => (tr("jabjor is removed", "ถอน jabjor แล้ว"), String::new()),
        Page::Done => (tr("jabjor is ready", "jabjor พร้อมใช้แล้ว"), format!("{} {VERSION}", tr("Version", "เวอร์ชัน"))),
        Page::Failed(_) if removing() => (tr("Not removed", "ถอนไม่สำเร็จ"), String::new()),
        Page::Failed(_) => (tr("Not installed", "ติดตั้งไม่สำเร็จ"), String::new()),
    };
    let head = |top: i32, h: i32| zr(RECT { left: SIDE + 78, top, right: SIZE.0 - 16, bottom: top + h });
    if sub.is_empty() {
        win::text(dc, big, title, head(34, 60), l.ink, DT_LEFT);
    } else {
        win::text(dc, big, title, head(32, 38), l.ink, DT_LEFT);
        win::text(dc, small, &sub, head(70, 22), l.soft, DT_LEFT);
    }

    let say = |y: i32, lines: &[&str]| {
        for (n, t) in lines.iter().enumerate() {
            win::text(dc, font, t, line(y + n as i32 * 26, 24), if n == 0 { l.ink } else { l.soft }, DT_LEFT);
        }
    };
    match s.page {
        Page::Ask if removing() => say(214, &[tr("Your pictures and videos stay where they are.", "ภาพและวิดีโอของคุณยังอยู่ที่เดิม")]),
        Page::Ask => {}
        Page::Work => {
            let track = line(150, 4);
            win::fill(dc, track, l.raised);
            let w = track.right - track.left;
            let at = track.left + (w + w / 3) * (s.tick % 60) / 60 - w / 3;
            win::fill(dc, RECT { left: at.max(track.left), right: (at + w / 3).min(track.right), ..track }, l.ink);
            say(168, &["", tr("Finishing anything jabjor has open", "กำลังปิดงานที่ jabjor เปิดค้างอยู่")]);
        }
        Page::Done if removing() => say(136, &[tr("Your pictures and videos are still in the picture folder.", "ภาพและวิดีโอยังอยู่ในโฟลเดอร์ภาพเหมือนเดิม")]),
        Page::Done => say(136, &[
            tr("Press PrintScreen to capture.", "กด PrintScreen เพื่อแคปได้เลย"),
            tr("Right-click its icon beside the clock for the menu.", "ไอคอนอยู่ข้างนาฬิกา คลิกขวาเพื่อเปิดเมนู"),
        ]),
        Page::Failed(Fault::Folder) => say(204, &[
            tr("Windows does not allow writing to this folder.", "Windows ไม่อนุญาตให้เขียนลงโฟลเดอร์นี้"),
            tr("Choose another one, then try again.", "เลือกโฟลเดอร์อื่น แล้วลองอีกครั้ง"),
        ]),
        Page::Failed(Fault::Running) => say(136, &[
            tr("A jabjor program is still running.", "ยังมีโปรแกรมของ jabjor เปิดอยู่"),
            tr("Quit it from the icon beside the clock, then try again.", "ปิดจากไอคอนข้างนาฬิกา แล้วลองอีกครั้ง"),
        ]),
        Page::Failed(Fault::Other) => say(136, &[
            tr("Windows could not finish the last step.", "Windows ทำขั้นตอนสุดท้ายไม่สำเร็จ"),
            tr("Check the free space on the drive, then try again.", "เช็คพื้นที่ว่างของไดรฟ์ แล้วลองอีกครั้ง"),
        ]),
    }

    for (a, r) in places(s) {
        let over = s.hot == Some(a) && s.down.is_none_or(|d| d == a);
        if s.focus == Some(a) {
            let (g, k) = (3, 2);
            let ring = |g: i32| zr(RECT { left: r.left - g, top: r.top - g, right: r.right + g, bottom: r.bottom + g });
            win::tile(dc, ring(g + k), z(12), l.ink);
            win::tile(dc, ring(g), z(10), l.ground);
        }
        let b = zr(r);
        match a {
            Act::Go | Act::Close => {
                let main = a == Act::Go || s.page == Page::Done;
                let (back, ink) = if main { (if over { l.soft } else { l.ink }, l.ground) } else { (if over { l.over } else { l.raised }, l.ink) };
                win::tile(dc, b, z(8), back);
                let t = match a {
                    Act::Go => go_name(s),
                    _ if s.page == Page::Done => tr("Close", "ปิด"),
                    _ => tr("Cancel", "ยกเลิก"),
                };
                win::text(dc, bold, t, b, ink, DT_CENTER);
            }
            Act::Folder => {
                let text = |y: i32, h: i32| zr(RECT { left: SIDE, top: r.top - 2 + y, right: r.left - 14, bottom: r.top - 2 + y + h });
                win::text(dc, font, tr("Folder", "โฟลเดอร์"), text(0, 19), l.ink, DT_LEFT);
                let t = text(20, 18);
                win::text(dc, small, &fit(dc, small, &s.plan.dir.display().to_string(), t.right - t.left), t, l.soft, DT_LEFT);
                win::tile(dc, b, z(8), if over { l.over } else { l.raised });
                win::text(dc, bold, tr("Change", "เปลี่ยน"), b, l.ink, DT_CENTER);
            }
            Act::Startup | Act::Desktop | Act::Settings => {
                let (name, on) = match a {
                    Act::Startup => (tr("Start with Windows", "เปิดพร้อม Windows"), s.plan.startup),
                    Act::Desktop => (tr("Shortcut on the desktop", "ทางลัดบนเดสก์ท็อป"), s.plan.desktop),
                    _ => (tr("Forget my settings too", "ลบการตั้งค่าของฉันด้วย"), s.plan.settings),
                };
                win::text(dc, font, name, b, l.ink, DT_LEFT);
                let t = zr(RECT { left: r.right - 40, top: r.top + 7, right: r.right, bottom: r.top + 29 });
                win::tile(dc, t, z(11), if on { l.ink } else if over { l.over } else { l.raised });
                let x = if on { r.right - 19 } else { r.right - 37 };
                win::tile(dc, zr(RECT { left: x, top: r.top + 10, right: x + 16, bottom: r.top + 26 }), z(8), if on { l.ground } else { l.soft });
            }
            Act::Language => win::text(dc, bold, if lang::thai_on() { "TH" } else { "EN" }, b, if over { l.ink } else { l.soft }, DT_CENTER),
        }
    }
    for f in [big, bold, font, small] {
        let _ = DeleteObject(f.into());
    }
}

unsafe fn paint(h: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let screen = BeginPaint(h, &mut ps);
    let mut r = RECT::default();
    let _ = GetClientRect(h, &mut r);
    let dc = CreateCompatibleDC(Some(screen));
    let bmp = CreateCompatibleBitmap(screen, r.right, r.bottom);
    let old = SelectObject(dc, bmp.into());
    with(|s| draw(dc, s, look(win::windows_dark(false)), GetDpiForWindow(h) as i32));
    let _ = BitBlt(screen, 0, 0, r.right, r.bottom, Some(dc), 0, 0, SRCCOPY);
    SelectObject(dc, old);
    let _ = DeleteObject(bmp.into());
    let _ = DeleteDC(dc);
    let _ = EndPaint(h, &ps);
}

unsafe fn dress(h: HWND) {
    let l = look(win::windows_dark(false));
    let bgr = |c: u32| (c & 0xFF) << 16 | c & 0xFF00 | c >> 16;
    for (what, v) in [(DWMWA_USE_IMMERSIVE_DARK_MODE, (l.ground == win::BLACK) as u32), (DWMWA_CAPTION_COLOR, bgr(l.ground)), (DWMWA_TEXT_COLOR, bgr(l.soft))] {
        let _ = DwmSetWindowAttribute(h, what, &v as *const _ as _, 4);
    }
}

unsafe fn pick_folder(h: HWND) -> Result<PathBuf> {
    let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    d.SetOptions(d.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
    d.Show(Some(h))?;
    let p = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as _));
    Ok(s.into())
}

fn work(p: &Plan) -> std::result::Result<(), Fault> {
    if removing() {
        steps::remove(p).map(|_| ())
    } else {
        steps::install(p).map(|_| steps::launch(&p.dir))
    }
}

unsafe fn act(h: HWND, a: Act) {
    match a {
        Act::Go => {
            let Some(p) = with(|s| {
                s.page = Page::Work;
                s.plan.clone()
            }) else { return };
            SetTimer(Some(h), TIMER, 16, None);
            let to = h.0 as isize;
            std::thread::spawn(move || {
                let code = match work(&p) {
                    Ok(()) => 0,
                    Err(Fault::Running) => 1,
                    Err(Fault::Folder) => 2,
                    Err(Fault::Other) => 3,
                };
                let _ = PostMessageW(Some(HWND(to as _)), MSG_END, WPARAM(code), LPARAM(0));
            });
        }
        Act::Close => {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        Act::Folder => {
            if let Ok(p) = pick_folder(h) {
                with(|s| {
                    s.plan.dir = steps::own_folder(p);
                    s.page = Page::Ask;
                });
            }
        }
        Act::Language => lang::show(!lang::thai_on()),
        Act::Startup | Act::Desktop | Act::Settings => {
            with(|s| {
                let v = match a {
                    Act::Startup => &mut s.plan.startup,
                    Act::Desktop => &mut s.plan.desktop,
                    _ => &mut s.plan.settings,
                };
                *v = !*v;
            });
        }
    }
    let _ = InvalidateRect(Some(h), None, false);
}

unsafe fn hit(h: HWND, l: LPARAM) -> Option<Act> {
    let dpi = GetDpiForWindow(h) as i32;
    let p = POINT { x: (l.0 as i16 as i32) * 96 / dpi, y: ((l.0 >> 16) as i16 as i32) * 96 / dpi };
    with(|s| places(s).into_iter().find(|(_, r)| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom).map(|x| x.0)).flatten()
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_PAINT => paint(h),
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEMOVE => {
            let a = hit(h, l);
            if with(|s| std::mem::replace(&mut s.hot, a) != a) == Some(true) {
                let _ = InvalidateRect(Some(h), None, false);
            }
            let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
        }
        WM_MOUSELEAVE => {
            with(|s| s.hot = None);
            let _ = InvalidateRect(Some(h), None, false);
        }
        WM_LBUTTONDOWN => {
            let a = hit(h, l);
            with(|s| (s.down, s.focus) = (a, None));
            SetCapture(h);
            let _ = InvalidateRect(Some(h), None, false);
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            let a = hit(h, l);
            if let (Some(Some(d)), Some(u)) = (with(|s| s.down.take()), a) {
                if d == u {
                    act(h, u);
                }
            }
            let _ = InvalidateRect(Some(h), None, false);
        }
        WM_KEYDOWN => {
            let key = VIRTUAL_KEY(w.0 as u16);
            let chosen = with(|s| {
                let all: Vec<Act> = places(s).iter().map(|p| p.0).collect();
                s.focus = s.focus.filter(|f| all.contains(f));
                match key {
                    VK_TAB => {
                        let step = if GetKeyState(VK_SHIFT.0 as i32) < 0 { all.len() - 1 } else { 1 };
                        let now = s.focus.and_then(|f| all.iter().position(|a| *a == f));
                        s.focus = Some(all[now.map_or(if step == 1 { 0 } else { all.len() - 1 }, |n| (n + step) % all.len())]);
                        None
                    }
                    VK_SPACE => s.focus,
                    VK_RETURN => s.focus.or(match s.page {
                        Page::Ask | Page::Failed(_) => Some(Act::Go),
                        Page::Done => Some(Act::Close),
                        Page::Work => None,
                    }),
                    VK_ESCAPE => Some(Act::Close),
                    _ => None,
                }
            });
            if let Some(Some(a)) = chosen {
                act(h, a);
            }
            let _ = InvalidateRect(Some(h), None, false);
        }
        WM_TIMER => {
            with(|s| s.tick += 1);
            let _ = InvalidateRect(Some(h), None, false);
        }
        MSG_END => {
            let _ = KillTimer(Some(h), TIMER);
            with(|s| {
                s.page = match w.0 {
                    0 => Page::Done,
                    1 => Page::Failed(Fault::Running),
                    2 => Page::Failed(Fault::Folder),
                    _ => Page::Failed(Fault::Other),
                };
                s.focus = None;
            });
            let _ = InvalidateRect(Some(h), None, false);
        }
        WM_SETTINGCHANGE => {
            dress(h);
            let _ = InvalidateRect(Some(h), None, false);
        }
        WM_DPICHANGED => {
            let r = &*(l.0 as *const RECT);
            let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        // Half-finished work is not left behind.
        WM_CLOSE if with(|s| s.page == Page::Work) == Some(true) => {}
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

unsafe fn show(plan: Plan) -> Result<()> {
    let _one = CreateMutexW(None, true, w!("Local\\jabjor.Setup"))?;
    if GetLastError() == ERROR_ALREADY_EXISTS {
        if let Ok(h) = FindWindowW(CLASS, None) {
            let _ = SetForegroundWindow(h);
            return Ok(());
        }
    }
    CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    let old = steps::installed().map(|i| i.0);
    STATE.with(|s| *s.borrow_mut() = Some(State { page: Page::Ask, plan, old, hot: None, down: None, focus: None, tick: 0 }));
    let inst: HINSTANCE = GetModuleHandleW(None)?.into();
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: CLASS, hCursor: LoadCursorW(None, IDC_ARROW)?, hIcon: win::app_icon(32), ..Default::default()
    });
    let mut p = POINT::default();
    let _ = GetCursorPos(&mut p);
    let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY);
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(monitor, &mut mi);
    let (mut dpi, mut same) = (96, 96);
    let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
    let z = |v: i32| v * dpi as i32 / 96;
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let mut r = RECT { left: 0, top: 0, right: z(SIZE.0), bottom: z(SIZE.1) };
    AdjustWindowRectExForDpi(&mut r, style, false, WINDOW_EX_STYLE(0), dpi)?;
    let (w, t, k) = (r.right - r.left, r.bottom - r.top, mi.rcWork);
    let name = win::wide(if removing() { tr("Remove jabjor", "ถอน jabjor") } else { tr("jabjor Setup", "ติดตั้ง jabjor") });
    let h = CreateWindowExW(
        WINDOW_EX_STYLE(0), CLASS, PCWSTR(name.as_ptr()), style,
        k.left + (k.right - k.left - w) / 2, k.top + (k.bottom - k.top - t) / 2, w, t, None, None, Some(inst), None,
    )?;
    dress(h);
    let _ = ShowWindow(h, SW_SHOW);
    let _ = SetForegroundWindow(h);
    let mut m = MSG::default();
    while GetMessageW(&mut m, None, 0, 0).0 > 0 {
        let _ = TranslateMessage(&m);
        DispatchMessageW(&m);
    }
    Ok(())
}

fn main() {
    log::catch_panics();
    win::use_physical_pixels();
    lang::reload();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| args.iter().find_map(|a| a.strip_prefix(name));
    let quiet = args.iter().any(|a| a == "/quiet");
    let mut plan = steps::first_plan();
    if removing() {
        // Its own folder can only be removed from outside it.
        let Some(dir) = value("/from=") else {
            std::process::exit(steps::move_out(&args).inspect_err(|e| log::write(&format!("remove: {e}"))).is_err() as i32);
        };
        plan.dir = dir.into();
        plan.settings = value("/settings=") == Some("1");
    } else {
        steps::sweep();
        if let Some(d) = value("/dir=") {
            plan.dir = d.into();
        }
        for (name, to) in [("/startup=", &mut plan.startup), ("/desktop=", &mut plan.desktop)] {
            if let Some(v) = value(name) {
                *to = v == "1";
            }
        }
    }
    if quiet {
        // As a silent update should: start jabjor again only if it was running.
        let r = if removing() { steps::remove(&plan) } else { steps::install(&plan).inspect(|was| if *was { steps::launch(&plan.dir) }) };
        std::process::exit(r.is_err() as i32);
    }
    if let Err(e) = unsafe { show(plan) } {
        log::write(&format!("setup: {e}"));
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Draws every page without a window. JAB_LOOK names a folder to keep the pictures in.
    #[test]
    fn pages_fill_the_window_at_any_scaling() {
        let keep = std::env::var_os("JAB_LOOK").map(PathBuf::from);
        for (dpi, dark, thai) in [(96, false, false), (144, false, true), (192, true, false)] {
            lang::show(thai);
            for (n, page) in [Page::Ask, Page::Work, Page::Done, Page::Failed(Fault::Folder), Page::Failed(Fault::Running)].into_iter().enumerate() {
                let plan = Plan { dir: "C:\\Users\\someone\\AppData\\Local\\Programs\\jabjor".into(), startup: true, desktop: false, settings: false };
                let s = State { page, plan, old: None, hot: None, down: None, focus: None, tick: 30 };
                let (w, h) = (SIZE.0 * dpi / 96, SIZE.1 * dpi / 96);
                for (_, r) in places(&s) {
                    assert!(r.left > 0 && r.right <= SIZE.0 - SIDE && r.bottom < SIZE.1);
                }
                unsafe {
                    let dc = CreateCompatibleDC(None);
                    let mut bits = std::ptr::null_mut();
                    let bmp = CreateDIBSection(Some(dc), &win::dib_info(w, h), DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
                    let old = SelectObject(dc, bmp.into());
                    draw(dc, &s, look(dark), dpi);
                    let _ = GdiFlush();
                    let mut px = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
                    px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
                    let ground = if dark { 0 } else { 255 };
                    // The margins stay empty: nothing runs out of the window.
                    for row in px.chunks_exact(w as usize * 4) {
                        assert!(row[(w as usize - 8) * 4..].chunks(4).all(|p| p[0] == ground));
                    }
                    if let Some(k) = &keep {
                        let _ = jab_core::image::Image { w: w as u32, h: h as u32, px }.save_png(&k.join(format!("setup-{dpi}-{n}.png")));
                    }
                    SelectObject(dc, old);
                    let _ = DeleteObject(bmp.into());
                    let _ = DeleteDC(dc);
                }
            }
        }
    }
}
