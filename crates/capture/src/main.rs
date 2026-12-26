#![windows_subsystem = "windows"]
//! The small program that stays running: tray icon, Print Screen, and capture.
mod hook;
mod overlay;
mod scroll;
mod stitch;

use overlay::Mode;
use scroll::End;
use jab_core::{image::Image, lang::{self, tr}, log, settings::Settings, store, win, APP_NAME, CLASS_CAPTURE, CLASS_RECORDER, COPYDATA_RECORD, MSG_REC_STOP, MSG_TRIGGER};
use std::{cell::RefCell, path::Path, process::{Child, Command}, sync::atomic::Ordering::Relaxed};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW, Registry::*, Threading::*},
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(usize)]
pub enum Trigger {
    Region = 1,
    Monitor,
    ActiveWindow,
    Delayed,
    Record,
    Library,
    Folder,
    Quit,
    LongPage,
}
impl Trigger {
    fn from(n: usize) -> Option<Trigger> {
        use Trigger::*;
        [Region, Monitor, ActiveWindow, Delayed, Record, Library, Folder, Quit, LongPage].into_iter().find(|t| *t as usize == n)
    }
}

const MSG_TRAY: u32 = WM_APP + 1;
const MSG_FAILED: u32 = WM_APP + 2;
const MSG_SAVED: u32 = WM_APP + 3;
const MSG_RESCUED: u32 = WM_APP + 4;
const TIMER_MENU: usize = 1;
const TIMER_COUNT: usize = 2;
const SETTING_BASE: usize = 100;
const AUTOSTART: usize = 120;
/// Followed by Thai.
const ENGLISH: usize = 130;
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

struct App {
    settings: Settings,
    icon: HICON,
    /// A capture is being chosen; further triggers are ignored until it ends.
    busy: bool,
    after_menu: Option<Trigger>,
    count: u32,
    count_window: HWND,
    taskbar_created: u32,
}
thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// A recorder that is getting ready and has not been given an area yet.
    static WARM: RefCell<Option<Child>> = const { RefCell::new(None) };
}

fn app<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|a| f(a.borrow_mut().as_mut().expect("app is set before the window exists")))
}

fn notify_data(h: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, ..Default::default() }
}
fn put_text(to: &mut [u16], s: &str) {
    let max = to.len() - 1;
    for (d, c) in to.iter_mut().zip(s.encode_utf16().take(max).chain([0])) {
        *d = c;
    }
}
fn tray(h: HWND, what: NOTIFY_ICON_MESSAGE) {
    let mut n = notify_data(h);
    n.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    n.uCallbackMessage = MSG_TRAY;
    n.hIcon = app(|a| a.icon);
    put_text(&mut n.szTip, tr("jabjor is ready", "jabjor พร้อมแคป"));
    unsafe {
        let _ = Shell_NotifyIconW(what, &n);
    }
}
fn balloon(h: HWND, title: &str, text: &str) {
    let mut n = notify_data(h);
    n.uFlags = NIF_INFO;
    put_text(&mut n.szInfoTitle, title);
    put_text(&mut n.szInfo, text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
    }
}

fn open_in_editor(path: Option<&Path>) -> std::io::Result<()> {
    if let Some(p) = path {
        if win::send_path_to_editor(p) {
            return Ok(());
        }
    }
    let mut c = Command::new(win::sibling("jabjor-editor.exe"));
    if let Some(p) = path {
        c.arg(p);
    }
    c.spawn().map(|_| ())
}

/// Save first, then clipboard, then editor. Whatever fails later, the picture is already on disk.
fn deliver(h: HWND, img: Image, s: Settings) {
    let h = h.0 as isize;
    std::thread::spawn(move || {
        let post = |m, w| unsafe {
            let _ = PostMessageW(Some(HWND(h as _)), m, WPARAM(w), LPARAM(0));
        };
        let png = img.encode_png();
        let saved = png.as_ref().map_err(|e| e.to_string()).and_then(|png| {
            let p = store::new_path(&store::root(&s), "png").map_err(|e| e.to_string())?;
            jab_core::image::write_atomic(&p, png).map_err(|e| e.to_string())?;
            Ok(p)
        });
        if s.copy_to_clipboard {
            if let Err(e) = win::copy_image(&img, png.as_deref().ok()) {
                log::write(&format!("clipboard: {e}"));
                post(MSG_FAILED, 2);
            }
        }
        match saved {
            Ok(p) if s.open_editor => {
                if let Err(e) = open_in_editor(Some(&p)) {
                    log::write(&format!("editor did not start: {e}"));
                    post(MSG_FAILED, 3);
                }
            }
            Ok(_) => post(MSG_SAVED, 0),
            Err(e) => {
                log::write(&format!("picture not saved: {e}"));
                post(MSG_FAILED, 1);
            }
        }
    });
}

fn recorder_window() -> Option<HWND> {
    let class = win::wide(CLASS_RECORDER);
    unsafe { FindWindowW(PCWSTR(class.as_ptr()), None).ok() }
}
/// Start the recorder early; it loads the encoder while the area is being chosen.
fn warm_recorder() {
    WARM.with(|w| {
        let mut w = w.borrow_mut();
        if w.is_none() {
            *w = Command::new(win::sibling("jabjor-recorder.exe"))
                .arg("--wait")
                .spawn()
                .map_err(|e| log::write(&format!("recorder did not start: {e}")))
                .ok();
        }
    });
}
/// Let the waiting recorder go. Unused, it is ended on the spot so the next one can start cleanly.
/// Used, it is watched: if it dies halfway, what it recorded is saved.
fn release_recorder(h: HWND, used: bool) {
    if let Some(mut c) = WARM.with(|w| w.borrow_mut().take()) {
        if used {
            let h = h.0 as isize;
            std::thread::spawn(move || {
                if !c.wait().is_ok_and(|s| s.success()) {
                    log::write("the recorder ended unexpectedly");
                    rescue(h);
                }
            });
        } else {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
/// Finish recordings that a crash or power cut left behind.
fn rescue(h: isize) {
    if store::unfinished(&store::root(&Settings::load())) {
        let saved = Command::new(win::sibling("jabjor-recorder.exe")).arg("--rescue").status().ok().and_then(|s| s.code()).unwrap_or(0);
        if saved > 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(h as _)), MSG_RESCUED, WPARAM(0), LPARAM(0));
            }
        }
    }
}
fn stop_recorder() {
    if let Some(r) = recorder_window() {
        unsafe {
            let _ = PostMessageW(Some(r), MSG_REC_STOP, WPARAM(0), LPARAM(0));
        }
    }
}
/// Hand the area to the waiting recorder.
fn record_area(r: RECT) -> bool {
    let c = COPYDATASTRUCT { dwData: COPYDATA_RECORD, cbData: size_of::<RECT>() as u32, lpData: &r as *const _ as _ };
    for _ in 0..150 {
        if let Some(w) = recorder_window() {
            let mut answer = 0;
            unsafe {
                // The recorder's own window should come to the front, ready for Enter.
                let mut id = 0;
                GetWindowThreadProcessId(w, Some(&mut id));
                let _ = AllowSetForegroundWindow(id);
            }
            unsafe { SendMessageTimeoutW(w, WM_COPYDATA, WPARAM(0), LPARAM(&c as *const _ as isize), SMTO_ABORTIFHUNG, 3000, Some(&mut answer)) };
            return answer == 1;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

fn long_page(h: HWND, r: RECT, mouse: POINT, s: Settings) -> Result<()> {
    if r.right - r.left < scroll::MIN_SIZE.0 || r.bottom - r.top < scroll::MIN_SIZE.1 {
        balloon(h, tr("Area too small", "พื้นที่เล็กไป"), tr("Choose a taller part of the page", "เลือกส่วนของหน้าให้สูงกว่านี้"));
        return Ok(());
    }
    let Some((page, end)) = scroll::run(r, mouse)? else { return Ok(()) };
    match end {
        End::Done => {}
        End::Fixed => balloon(h, tr("This page does not scroll", "หน้านี้เลื่อนลงไม่ได้"), tr("Only the part on screen was captured", "เก็บเฉพาะส่วนที่เห็นบนจอ")),
        End::Lost => balloon(h, tr("The page ends early", "เก็บได้ไม่ถึงท้ายหน้า"), tr("It changed too much while scrolling", "หน้าเว็บเปลี่ยนมากเกินไประหว่างเลื่อน")),
        End::Full => balloon(h, tr("Longest picture reached", "ภาพยาวถึงขีดสุดแล้ว"), tr("The page goes on below", "หน้าเว็บยังมีต่อด้านล่าง")),
    }
    deliver(h, page, s);
    Ok(())
}

fn capture(h: HWND, t: Trigger) -> Result<()> {
    // The recorder saves its choices too, so read them fresh.
    let s = app(|a| {
        a.settings = Settings::load();
        a.settings.clone()
    });
    let v = win::virtual_screen();
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    match t {
        Trigger::Monitor => deliver(h, win::grab_screen(overlay::monitor_at(p), s.include_cursor)?, s),
        Trigger::ActiveWindow => {
            let r = overlay::frame(unsafe { GetForegroundWindow() }).unwrap_or_else(|| overlay::monitor_at(p));
            let r = RECT { left: r.left.max(v.left), top: r.top.max(v.top), right: r.right.min(v.right), bottom: r.bottom.min(v.bottom) };
            deliver(h, win::grab_screen(r, s.include_cursor)?, s)
        }
        _ => {
            let mode = match t {
                Trigger::Record => Mode::Video,
                Trigger::LongPage => Mode::LongPage,
                _ => Mode::Picture,
            };
            if mode == Mode::Video {
                warm_recorder();
            }
            let img = win::grab_screen(v, s.include_cursor && mode == Mode::Picture)?;
            let choice = overlay::select(&img, POINT { x: v.left, y: v.top }, mode, warm_recorder);
            release_recorder(h, matches!(&choice, Ok(Some(c)) if c.mode == Mode::Video));
            let Some(c) = choice? else { return Ok(()) };
            let r = c.rect;
            let there = RECT { left: r.left + v.left, top: r.top + v.top, right: r.right + v.left, bottom: r.bottom + v.top };
            match c.mode {
                Mode::Video => {
                    if !record_area(there) {
                        log::write("the recorder did not answer");
                        balloon(h, tr("The recorder did not start", "เปิดตัวอัดวิดีโอไม่ได้"), tr("Try Shift+PrintScreen again", "ลองกด Shift+PrintScreen อีกครั้ง"));
                    }
                }
                Mode::Picture => {
                    if let Some(cut) = img.crop(r.left, r.top, r.right - r.left, r.bottom - r.top) {
                        deliver(h, cut, s);
                    }
                }
                Mode::LongPage => {
                    drop(img);
                    long_page(h, there, POINT { x: c.mouse.x + v.left, y: c.mouse.y + v.top }, s)?;
                }
            }
        }
    }
    Ok(())
}

fn run(h: HWND, t: Trigger) {
    lang::reload();
    match t {
        // The same key starts and stops a recording. While an area is being chosen it does nothing.
        Trigger::Record if !app(|a| a.busy) && recorder_window().is_some() => return stop_recorder(),
        Trigger::Delayed => return start_countdown(h),
        Trigger::Library => {
            if let Err(e) = open_in_editor(None) {
                log::write(&format!("editor did not start: {e}"));
                unsafe {
                    let _ = PostMessageW(Some(h), MSG_FAILED, WPARAM(3), LPARAM(0));
                }
            }
            return;
        }
        Trigger::Folder => {
            let dir = store::root(&app(|a| a.settings.clone()));
            let _ = std::fs::create_dir_all(&dir);
            let _ = Command::new("explorer.exe").arg(dir).spawn();
            return;
        }
        Trigger::Quit => unsafe {
            let _ = DestroyWindow(h);
            return;
        },
        _ => {}
    }
    if app(|a| std::mem::replace(&mut a.busy, true)) {
        return;
    }
    if let Err(e) = capture(h, t) {
        log::write(&format!("capture failed: {e}"));
        balloon(h, tr("Capture failed", "แคปภาพไม่สำเร็จ"), &e.message());
    }
    app(|a| a.busy = false);
    unsafe {
        // Hand the large picture buffers back to Windows.
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

unsafe extern "system" fn count_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m != WM_PAINT {
        return DefWindowProcW(h, m, w, l);
    }
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(h, &mut ps);
    let mut r = RECT::default();
    let _ = GetClientRect(h, &mut r);
    win::fill(dc, r, win::BLACK);
    let f = win::ui_font(52, true);
    win::text(dc, f, &app(|a| a.count).to_string(), r, win::WHITE, DT_CENTER);
    let _ = DeleteObject(f.into());
    let _ = EndPaint(h, &ps);
    LRESULT(0)
}

fn start_countdown(h: HWND) {
    if app(|a| a.busy || a.count > 0) {
        return;
    }
    unsafe {
        let class = w!("jabjor.Count");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(count_proc), lpszClassName: class, ..Default::default() });
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let m = overlay::monitor_at(p);
        app(|a| a.count = a.settings.delay_seconds.clamp(1, 60));
        let made = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            class, w!(""), WS_POPUP, m.right - 130, m.top + 30, 100, 100, None, None, None, None,
        );
        if let Ok(c) = made {
            win::round_window(c);
            let _ = ShowWindow(c, SW_SHOWNOACTIVATE);
            app(|a| a.count_window = c);
        }
        SetTimer(Some(h), TIMER_COUNT, 1000, None);
    }
}

fn autostart_on() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, w!("jabjor"), RRF_RT_REG_SZ, None, None, None).is_ok() }
}
fn toggle_autostart() {
    unsafe {
        let r = if autostart_on() {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("jabjor"))
        } else {
            let exe = win::wide(format!("\"{}\" --background", std::env::current_exe().unwrap_or_default().display()));
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("jabjor"), REG_SZ.0, Some(exe.as_ptr() as _), (exe.len() * 2) as u32)
        };
        if r.is_err() {
            log::write(&format!("autostart: {r:?}"));
        }
    }
}

/// English and Thai name, and the setting it turns on or off.
type Flag = ([&'static str; 2], fn(&mut Settings) -> &mut bool);
const FLAGS: [Flag; 8] = [
    (["Use the PrintScreen key", "ใช้ปุ่ม PrintScreen"], |s| &mut s.own_print_screen),
    (["Open the editor after a capture", "เปิด Editor หลังแคป"], |s| &mut s.open_editor),
    (["Copy every capture", "คัดลอกภาพทันทีหลังแคป"], |s| &mut s.copy_to_clipboard),
    (["Mouse pointer in pictures", "ติดเคอร์เซอร์ในภาพ"], |s| &mut s.include_cursor),
    (["Ask before each recording", "ถามก่อนอัดวิดีโอทุกครั้ง"], |s| &mut s.record_panel),
    (["Record computer sound", "อัดเสียงจากเครื่อง"], |s| &mut s.record_system_audio),
    (["Record microphone", "อัดเสียงไมโครโฟน"], |s| &mut s.record_microphone),
    (["Mouse pointer in videos", "เห็นเคอร์เซอร์ในวิดีโอ"], |s| &mut s.record_cursor),
];

fn show_menu(h: HWND) {
    win::menus(win::windows_dark(true));
    lang::reload();
    unsafe {
        let (Ok(menu), Ok(sub), Ok(talk)) = (CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu()) else { return };
        let add = |m, id: usize, text: &str, on: bool| {
            let t = win::wide(text);
            let _ = AppendMenuW(m, if on { MF_CHECKED } else { MF_STRING }, id, PCWSTR(t.as_ptr()));
        };
        let line = |m| {
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        };
        let mut s = app(|a| {
            a.settings = Settings::load();
            a.settings.clone()
        });
        add(menu, Trigger::Region as usize, tr("Capture area or window\tPrtSc", "แคปพื้นที่หรือหน้าต่าง\tPrtSc"), false);
        add(menu, Trigger::Monitor as usize, tr("Capture full screen\tCtrl+PrtSc", "แคปเต็มจอ\tCtrl+PrtSc"), false);
        add(menu, Trigger::LongPage as usize, tr("Capture long page\tCtrl+Shift+PrtSc", "แคปหน้ายาว\tCtrl+Shift+PrtSc"), false);
        add(menu, Trigger::Delayed as usize, &format!("{} {} {}", tr("Capture after", "แคปหลังนับถอยหลัง"), s.delay_seconds, tr("seconds", "วินาที")), false);
        add(menu, Trigger::Record as usize, tr("Record video / stop\tShift+PrtSc", "อัดวิดีโอ / หยุดอัด\tShift+PrtSc"), false);
        line(menu);
        add(menu, Trigger::Library as usize, tr("Open library", "เปิดคลังภาพ"), false);
        add(menu, Trigger::Folder as usize, tr("Open picture folder", "เปิดโฟลเดอร์ภาพ"), false);
        line(menu);
        for (n, (name, get)) in FLAGS.iter().enumerate() {
            let on = *get(&mut s);
            add(sub, SETTING_BASE + n, tr(name[0], name[1]), on);
        }
        line(sub);
        add(sub, AUTOSTART, tr("Start with Windows", "เปิดพร้อม Windows"), autostart_on());
        for (n, name) in ["English", "ไทย"].iter().enumerate() {
            add(talk, ENGLISH + n, name, (n == 1) == lang::thai_on());
        }
        let t = win::wide(tr("Language", "ภาษา"));
        let _ = AppendMenuW(menu, MF_POPUP, talk.0 as usize, PCWSTR(t.as_ptr()));
        let t = win::wide(tr("Settings", "ตั้งค่า"));
        let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(t.as_ptr()));
        line(menu);
        add(menu, Trigger::Quit as usize, tr("Quit", "ออกจากโปรแกรม"), false);

        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(h); // so that clicking elsewhere closes the menu
        let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, h, None).0 as usize;
        let _ = DestroyMenu(menu);
        if id == AUTOSTART {
            toggle_autostart();
        } else if id == ENGLISH || id == ENGLISH + 1 {
            lang::choose(id != ENGLISH);
            tray(h, NIM_MODIFY);
        } else if let Some((_, get)) = id.checked_sub(SETTING_BASE).and_then(|n| FLAGS.get(n)) {
            app(|a| {
                let f = get(&mut a.settings);
                *f = !*f;
                a.settings.save();
                hook::OWN_KEY.store(a.settings.own_print_screen, Relaxed);
            });
        } else if let Some(t) = Trigger::from(id) {
            // Let the menu fade out so it is not in the picture.
            app(|a| a.after_menu = Some(t));
            SetTimer(Some(h), TIMER_MENU, 250, None);
        }
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        MSG_TRIGGER => {
            if let Some(t) = Trigger::from(w.0) {
                run(h, t);
            }
        }
        WM_HOTKEY => run(h, Trigger::Region),
        MSG_TRAY => match l.0 as u32 {
            WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(h),
            WM_LBUTTONUP => {
                app(|a| a.after_menu = Some(Trigger::Region));
                SetTimer(Some(h), TIMER_MENU, 150, None);
            }
            _ => {}
        },
        MSG_SAVED => balloon(h, tr("Captured", "แคปแล้ว"), tr("Saved in the library", "บันทึกในคลังภาพแล้ว")),
        MSG_RESCUED => balloon(h, tr("Recording saved", "บันทึกวิดีโอให้แล้ว"), tr("It was cut off, but everything up to then is in the library", "วิดีโอที่อัดค้างไว้อยู่ในคลังแล้ว ครบถึงตอนที่หยุด")),
        MSG_FAILED => match w.0 {
            1 => balloon(h, tr("Picture not saved", "บันทึกภาพไม่ได้"), tr("Check the drive's free space and access to the picture folder", "เช็คพื้นที่ว่างของไดรฟ์และสิทธิ์ของโฟลเดอร์ภาพ")),
            2 => balloon(h, tr("Picture not copied", "คัดลอกภาพไม่ได้"), tr("Another program is using the clipboard. The picture is saved", "มีโปรแกรมอื่นใช้คลิปบอร์ดอยู่ แต่ภาพบันทึกไว้แล้ว")),
            _ => balloon(h, tr("The editor did not open", "เปิด Editor ไม่ได้"), tr("The picture is saved in the picture folder", "ภาพบันทึกไว้แล้ว เปิดได้จากโฟลเดอร์ภาพ")),
        },
        WM_TIMER => {
            let _ = KillTimer(Some(h), w.0);
            if w.0 == TIMER_MENU {
                if let Some(t) = app(|a| a.after_menu.take()) {
                    run(h, t);
                }
            } else {
                let (left, c) = app(|a| {
                    a.count = a.count.saturating_sub(1);
                    (a.count, a.count_window)
                });
                if left > 0 {
                    let _ = InvalidateRect(Some(c), None, false);
                    SetTimer(Some(h), TIMER_COUNT, 1000, None);
                } else {
                    let _ = DestroyWindow(c);
                    let _ = GdiFlush();
                    std::thread::sleep(std::time::Duration::from_millis(60));
                    run(h, Trigger::Region);
                }
            }
        }
        WM_DESTROY => {
            let _ = Shell_NotifyIconW(NIM_DELETE, &notify_data(h));
            PostQuitMessage(0);
        }
        _ if m == app(|a| a.taskbar_created) => tray(h, NIM_ADD), // Explorer restarted
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

fn main() -> Result<()> {
    log::catch_panics();
    win::use_physical_pixels();
    unsafe {
        let _one = CreateMutexW(None, true, w!("Local\\jabjor.Capture"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Already running: a second launch means "capture now".
            let class = win::wide(CLASS_CAPTURE);
            if let Ok(h) = FindWindowW(PCWSTR(class.as_ptr()), None) {
                let _ = PostMessageW(Some(h), MSG_TRIGGER, WPARAM(Trigger::Region as usize), LPARAM(0));
            }
            return Ok(());
        }
        let settings = Settings::load();
        hook::OWN_KEY.store(settings.own_print_screen, Relaxed);
        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                settings,
                icon: win::app_icon(32),
                busy: false,
                after_menu: None,
                count: 0,
                count_window: HWND::default(),
                taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            })
        });
        let class = win::wide(CLASS_CAPTURE);
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: PCWSTR(class.as_ptr()), ..Default::default() });
        let name = win::wide(APP_NAME);
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW, PCWSTR(class.as_ptr()), PCWSTR(name.as_ptr()), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst), None,
        )?;
        lang::reload();
        tray(h, NIM_ADD);
        if !std::env::args().any(|a| a == "--background") {
            balloon(h, tr("jabjor is running", "jabjor เปิดอยู่แล้ว"), tr("Press PrintScreen to capture", "กด PrintScreen เพื่อแคป"));
        }
        hook::start(h);
        let raw = h.0 as isize;
        std::thread::spawn(move || rescue(raw));
        // Works even while an administrator window has focus, where the hook cannot see keys.
        if let Err(e) = RegisterHotKey(Some(h), 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_S.0 as u32) {
            log::write(&format!("backup key Ctrl+Alt+S is taken: {e}"));
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    Ok(())
}
