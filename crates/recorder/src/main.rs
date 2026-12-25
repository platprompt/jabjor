#![windows_subsystem = "windows"]
//! Records one area to MP4 and shows a small control bar that is not visible in the video.
//! usage: jabjor-recorder --rect x,y,w,h   (desktop pixels)
//!        jabjor-recorder --wait           (get ready now, the area follows as WM_COPYDATA)
mod audio;
mod video;

use jab_core::{lang::{self, tr}, log, settings::Settings, store, win, CLASS_RECORDER, COPYDATA_RECORD, MSG_REC_STOP};
use std::{
    cell::Cell,
    path::PathBuf,
    process::Command,
    sync::{
        atomic::Ordering::Relaxed,
        mpsc::{channel, Sender},
        Arc, Mutex,
    },
};
use video::*;
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        Media::{timeBeginPeriod, timeEndPeriod},
        System::{DataExchange::COPYDATASTRUCT, Threading::*},
        UI::WindowsAndMessaging::*,
    },
};

const MSG_DONE: u32 = WM_APP + 1;
const BAR_W: i32 = 384;
const BAR_H: i32 = 52;
/// Pause, finish, discard.
const BUTTONS: [(i32, i32); 3] = [(112, 98), (214, 98), (316, 60)];

/// How long a `--wait` recorder lives without being given an area.
const WAIT_MS: u32 = 5 * 60_000;
const TIMER_TICK: usize = 1;
const TIMER_WAIT: usize = 2;

struct State {
    ctl: Arc<Control>,
    cfg: Settings,
    discard: bool,
    stopping: bool,
    result: Arc<Mutex<Option<Result<()>>>>,
    /// Hands the worker its job. Dropping it unused ends the worker.
    start: Option<Sender<(Job, PathBuf)>>,
    /// Unfinished file and final name, once recording has been asked for.
    files: Option<(PathBuf, PathBuf)>,
}
thread_local!(static STATE: Cell<*mut State> = const { Cell::new(std::ptr::null_mut()) });

unsafe fn state() -> Option<&'static mut State> {
    STATE.get().as_mut()
}

fn message(h: Option<HWND>, text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let t = win::wide(text);
    unsafe { MessageBoxW(h, PCWSTR(t.as_ptr()), w!("jabjor"), style | MB_TOPMOST | MB_SETFOREGROUND) }
}

unsafe fn draw_bar(dc: HDC, s: &State) {
    win::fill(dc, RECT { left: 0, top: 0, right: BAR_W, bottom: BAR_H }, win::BLACK);
    let (font, bold, big) = (win::ui_font(14, false), win::ui_font(14, true), win::ui_font(18, true));
    let paused = s.ctl.paused.load(Relaxed);
    let started = s.ctl.started.load(Relaxed);
    let ms = s.ctl.active_ms.load(Relaxed);
    let mid = BAR_H / 2;
    win::tile(dc, RECT { left: 18, top: mid - 6, right: 30, bottom: mid + 6 }, 6, if started && !paused { win::LIVE } else { 0x5A5A5A });
    let clock = RECT { left: 38, top: 0, right: 110, bottom: BAR_H };
    if started {
        win::text(dc, big, &format!("{:02}:{:02}", ms / 60_000, ms / 1000 % 60), clock, win::WHITE, DT_LEFT);
    } else {
        win::text(dc, font, tr("Starting", "เตรียม…"), clock, win::SOFT, DT_LEFT);
    }
    let at = |n: usize| RECT { left: BUTTONS[n].0, top: 9, right: BUTTONS[n].0 + BUTTONS[n].1, bottom: BAR_H - 9 };
    // Pause: a glyph and a word.
    let r = at(0);
    win::tile(dc, r, 7, win::RAISED);
    if paused {
        for n in 0..6 {
            win::fill(dc, RECT { left: r.left + 14 + n * 2, right: r.left + 16 + n * 2, top: mid - 6 + n, bottom: mid + 6 - n }, win::WHITE);
        }
    } else {
        for x in [14, 20] {
            win::fill(dc, RECT { left: r.left + x, right: r.left + x + 3, top: mid - 6, bottom: mid + 6 }, win::WHITE);
        }
    }
    win::text(dc, bold, if paused { tr("Resume", "อัดต่อ") } else { tr("Pause", "พัก") }, RECT { left: r.left + 30, ..r }, win::WHITE, DT_LEFT);
    let r = at(1);
    win::tile(dc, r, 7, win::WHITE);
    win::text(dc, bold, if s.stopping { tr("Saving", "กำลังบันทึก") } else { tr("Done", "เสร็จ") }, r, win::BLACK, DT_CENTER);
    win::text(dc, font, tr("Discard", "ทิ้ง"), at(2), win::SOFT, DT_CENTER);
    for f in [font, bold, big] {
        let _ = DeleteObject(f.into());
    }
}

unsafe fn paint(h: HWND, s: &State) {
    let mut ps = PAINTSTRUCT::default();
    let screen = BeginPaint(h, &mut ps);
    let dc = CreateCompatibleDC(Some(screen));
    let bmp = CreateCompatibleBitmap(screen, BAR_W, BAR_H);
    let old = SelectObject(dc, bmp.into());
    draw_bar(dc, s);
    let _ = BitBlt(screen, 0, 0, BAR_W, BAR_H, Some(dc), 0, 0, SRCCOPY);
    SelectObject(dc, old);
    let _ = DeleteObject(bmp.into());
    let _ = DeleteDC(dc);
    let _ = EndPaint(h, &ps);
}

unsafe fn finish(h: HWND, s: &mut State) {
    s.stopping = true;
    s.ctl.stop.store(true, Relaxed);
    let _ = InvalidateRect(Some(h), None, false);
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(s) = state() else { return DefWindowProcW(h, m, w, l) };
    match m {
        WM_PAINT => paint(h, s),
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER if w.0 == TIMER_TICK => {
            let _ = InvalidateRect(Some(h), None, false);
        }
        WM_COPYDATA => {
            let c = &*(l.0 as *const COPYDATASTRUCT);
            if c.dwData != COPYDATA_RECORD || c.cbData as usize != size_of::<RECT>() || s.start.is_none() {
                return LRESULT(0);
            }
            begin(h, s, *(c.lpData as *const RECT));
            return LRESULT(1);
        }
        // Still waiting for an area: the user cancelled, so leave without a trace.
        MSG_REC_STOP | WM_CLOSE | WM_ENDSESSION | WM_TIMER if s.files.is_none() => {
            let _ = DestroyWindow(h);
        }
        WM_TIMER => {}
        MSG_REC_STOP | WM_CLOSE | WM_ENDSESSION => finish(h, s),
        WM_LBUTTONDOWN => {
            let (x, y) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
            match BUTTONS.iter().position(|b| x >= b.0 && x < b.0 + b.1 && (9..BAR_H - 9).contains(&y)) {
                Some(0) if !s.stopping => {
                    s.ctl.paused.fetch_xor(true, Relaxed);
                    let _ = InvalidateRect(Some(h), None, false);
                }
                Some(1) if !s.stopping => finish(h, s),
                Some(2) if !s.stopping => {
                    let resume = !s.ctl.paused.swap(true, Relaxed);
                    if message(Some(h), tr("Discard this recording? It cannot be brought back", "ทิ้งวิดีโอที่อัดอยู่ใช่ไหม? ทิ้งแล้วเอากลับมาไม่ได้"), MB_YESNO | MB_ICONWARNING) == IDYES {
                        s.discard = true;
                        finish(h, s);
                    } else if resume {
                        s.ctl.paused.store(false, Relaxed);
                    }
                }
                // Anywhere else on the bar moves it.
                None => {
                    SendMessageW(h, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
                }
                _ => {}
            }
        }
        MSG_DONE => {
            let _ = DestroyWindow(h);
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

unsafe extern "system" fn edge_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m != WM_PAINT {
        return DefWindowProcW(h, m, w, l);
    }
    // Black and white dashes, so the edge shows on any picture.
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(h, &mut ps);
    let mut r = RECT::default();
    let _ = GetClientRect(h, &mut r);
    win::fill(dc, r, win::BLACK);
    let flat = r.right > r.bottom;
    for a in (0..r.right.max(r.bottom)).step_by(16) {
        win::fill(dc, if flat { RECT { left: a, right: a + 8, ..r } } else { RECT { top: a, bottom: a + 8, ..r } }, win::WHITE);
    }
    let _ = EndPaint(h, &ps);
    LRESULT(0)
}

/// Round a desktop rectangle to what the encoder accepts: one monitor, even, not tiny.
fn fit(r: RECT, m: RECT) -> RECT {
    let (mw, mh) = (m.right - m.left, m.bottom - m.top);
    let axis = |a: i32, b: i32, lo: i32, len: i32, min: i32| {
        let size = ((b.min(lo + len) - a.max(lo)).max(min).min(len)) & !1;
        let start = (a - lo).clamp(0, len - size);
        (start, start + size)
    };
    let (left, right) = axis(r.left, r.right, m.left, mw, 160);
    let (top, bottom) = axis(r.top, r.bottom, m.top, mh, 128);
    RECT { left, top, right, bottom }
}

fn parse_rect() -> Option<RECT> {
    let a: Vec<String> = std::env::args().collect();
    let v: Vec<i32> = a.get(a.iter().position(|x| x == "--rect")? + 1)?.split(',').filter_map(|n| n.parse().ok()).collect();
    let [x, y, w, h] = v[..] else { return None };
    (w > 0 && h > 0).then_some(RECT { left: x, top: y, right: x + w, bottom: y + h })
}

/// Show the controls around the chosen area and set the worker going.
unsafe fn begin(bar: HWND, s: &mut State, want: RECT) {
    let _ = KillTimer(Some(bar), TIMER_WAIT);
    let monitor = MonitorFromRect(&want, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(monitor, &mut mi);
    let m = mi.rcMonitor;
    let rect = fit(want, m);

    let last = match store::new_path(&store::root(&s.cfg), "mp4") {
        Ok(p) => p,
        Err(e) => {
            log::write(&format!("no place for the video: {e}"));
            message(None, tr("Could not create the video file. Check the drive's free space and the picture folder", "สร้างไฟล์วิดีโอไม่ได้ เช็คพื้นที่ว่างของไดรฟ์และโฟลเดอร์ภาพ"), MB_OK | MB_ICONERROR);
            let _ = DestroyWindow(bar);
            return;
        }
    };
    // Hidden from the library until complete.
    let temp = last.with_file_name(format!("rec-{}", last.file_name().unwrap_or_default().to_string_lossy()));

    let r = RECT { left: rect.left + m.left, top: rect.top + m.top, right: rect.right + m.left, bottom: rect.bottom + m.top };
    if r != m {
        for (x, y, w, h) in [
            (r.left - 3, r.top - 3, r.right - r.left + 6, 3),
            (r.left - 3, r.bottom, r.right - r.left + 6, 3),
            (r.left - 3, r.top, 3, r.bottom - r.top),
            (r.right, r.top, 3, r.bottom - r.top),
        ] {
            if let Ok(e) = CreateWindowExW(FLOATING | WS_EX_TRANSPARENT, EDGE, None, WS_POPUP, x, y, w, h, None, None, None, None) {
                let _ = SetWindowDisplayAffinity(e, WDA_EXCLUDEFROMCAPTURE);
                let _ = ShowWindow(e, SW_SHOWNOACTIVATE);
            }
        }
    }
    // Below the area when there is room, otherwise inside it at the bottom.
    let work = mi.rcWork;
    let x = ((r.left + r.right - BAR_W) / 2).clamp(work.left, (work.right - BAR_W).max(work.left));
    let y = if r.bottom + 12 + BAR_H <= work.bottom { r.bottom + 12 } else { work.bottom - BAR_H - 16 };
    let _ = SetWindowPos(bar, Some(HWND_TOPMOST), x, y, BAR_W, BAR_H, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    SetTimer(Some(bar), TIMER_TICK, 200, None);

    let job = Job {
        monitor: monitor.0 as isize,
        rect,
        fps: s.cfg.record_fps.clamp(5, 60),
        cursor: s.cfg.record_cursor,
        system_audio: s.cfg.record_system_audio,
        microphone: s.cfg.record_microphone,
    };
    if let Some(start) = s.start.take() {
        let _ = start.send((job, temp.clone()));
    }
    s.files = Some((temp, last));
}

const EDGE: PCWSTR = w!("jabjor.Edge");
const FLOATING: WINDOW_EX_STYLE = WINDOW_EX_STYLE(WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0);

fn main() -> Result<()> {
    lang::reload();
    log::catch_panics();
    win::use_physical_pixels();
    unsafe {
        let _one = CreateMutexW(None, true, w!("Local\\jabjor.Recorder"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        let area = parse_rect();
        if area.is_none() && !std::env::args().any(|a| a == "--wait") {
            message(None, tr("Start a recording from jabjor with Shift+PrintScreen", "เปิดตัวอัดวิดีโอจาก jabjor โดยกด Shift+PrintScreen"), MB_OK);
            return Ok(());
        }
        let (start, jobs) = channel::<(Job, PathBuf)>();
        let ctl = Arc::new(Control::default());
        let result = Arc::new(Mutex::new(None));
        let mut s = State {
            ctl: ctl.clone(), cfg: Settings::load(), discard: false, stopping: false, result: result.clone(), start: Some(start), files: None,
        };
        STATE.set(&mut s);

        let class = win::wide(CLASS_RECORDER);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hCursor: LoadCursorW(None, IDC_ARROW)?, hIcon: win::app_icon(32), lpszClassName: PCWSTR(class.as_ptr()), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(edge_proc), lpszClassName: EDGE, ..Default::default() });
        let bar = CreateWindowExW(FLOATING, PCWSTR(class.as_ptr()), w!("jabjor"), WS_POPUP, 0, 0, BAR_W, BAR_H, None, None, None, None)?;
        win::round_window(bar);
        let _ = SetWindowDisplayAffinity(bar, WDA_EXCLUDEFROMCAPTURE);

        let raw = bar.0 as isize;
        let worker = std::thread::spawn(move || {
            let work = || -> Option<Result<()>> {
                let ready = prepare();
                let (job, file) = jobs.recv().ok()?;
                Some(ready.and_then(|r| record(&r, &job, &ctl, &file)))
            };
            timeBeginPeriod(1);
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Some(Err(Error::new(E_FAIL, tr("The recorder stopped unexpectedly", "ตัวอัดหยุดทำงานกลางคัน")))));
            timeEndPeriod(1);
            *result.lock().unwrap() = r;
            let _ = PostMessageW(Some(HWND(raw as _)), MSG_DONE, WPARAM(0), LPARAM(0));
        });
        match area {
            Some(r) => begin(bar, &mut s, r),
            None => {
                SetTimer(Some(bar), TIMER_WAIT, WAIT_MS, None);
            }
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        STATE.set(std::ptr::null_mut());
        s.start = None;
        let _ = worker.join();
        let outcome = s.result.lock().unwrap().take();
        if let Some((temp, last)) = s.files.take() {
            match outcome {
                _ if s.discard => {
                    let _ = std::fs::remove_file(&temp);
                }
                Some(Ok(())) => {
                    if let Err(e) = std::fs::rename(&temp, &last) {
                        log::write(&format!("video not renamed: {e}"));
                        message(None, &format!("{} {}", tr("The video is at", "วิดีโออยู่ที่"), temp.display()), MB_OK);
                    } else if s.cfg.open_editor && !win::send_path_to_editor(std::path::Path::new("")) {
                        let _ = Command::new(win::sibling("jabjor-editor.exe")).spawn();
                    }
                }
                other => {
                    let why = other.and_then(|r| r.err()).map(|e| format!("{e}")).unwrap_or_default();
                    log::write(&format!("recording failed: {why}"));
                    message(None, &format!("{}\n{why}", tr("The recording failed", "อัดวิดีโอไม่สำเร็จ")), MB_OK | MB_ICONERROR);
                }
            }
        }
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const M: RECT = RECT { left: 1920, top: 0, right: 3840, bottom: 1080 };

    #[test]
    fn area_is_even_and_relative_to_its_monitor() {
        let r = fit(RECT { left: 2020, top: 101, right: 2421, bottom: 402 }, M);
        assert_eq!(r, RECT { left: 100, top: 101, right: 500, bottom: 401 });
    }

    #[test]
    fn area_crossing_monitors_is_cut_to_one() {
        let r = fit(RECT { left: 1800, top: -50, right: 2520, bottom: 400 }, M);
        assert_eq!(r, RECT { left: 0, top: 0, right: 600, bottom: 400 });
    }

    #[test]
    fn tiny_area_grows_to_what_the_encoder_accepts() {
        let r = fit(RECT { left: 3830, top: 1070, right: 3840, bottom: 1080 }, M);
        assert_eq!((r.right - r.left, r.bottom - r.top), (160, 128));
        assert!(r.right <= 1920 && r.bottom <= 1080);
    }

    /// Set JAB_LOOK to a folder to keep a picture of the bar in each state.
    #[test]
    fn bar_shows_its_state() {
        let ctl = Arc::new(Control::default());
        let s = State { ctl: ctl.clone(), cfg: Settings::default(), discard: false, stopping: false, result: Default::default(), start: None, files: None };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &win::dib_info(BAR_W, BAR_H * 3), DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            SelectObject(dc, bmp.into());
            let dot = |n: i32| GetPixel(dc, 24, n * BAR_H + BAR_H / 2).0;
            for n in 0..3 {
                ctl.started.store(n > 0, Relaxed);
                ctl.paused.store(n == 2, Relaxed);
                ctl.active_ms.store(83_000, Relaxed);
                let _ = SetViewportOrgEx(dc, 0, n * BAR_H, None);
                draw_bar(dc, &s);
                let _ = SetViewportOrgEx(dc, 0, 0, None);
            }
            assert_eq!(dot(1), 0x303BFF, "red only while recording");
            assert!(dot(0) == 0x5A5A5A && dot(2) == 0x5A5A5A);
            if let Some(dir) = std::env::var_os("JAB_LOOK") {
                let px = std::slice::from_raw_parts(bits as *const u8, (BAR_W * BAR_H * 12) as usize).to_vec();
                let mut i = jab_core::image::Image { w: BAR_W as u32, h: BAR_H as u32 * 3, px };
                i.px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
                i.save_png(&std::path::Path::new(&dir).join("bar.png")).unwrap();
            }
        }
    }
}
