#![windows_subsystem = "windows"]
//! Records one area to MP4 and shows a small control bar that is not visible in the video.
//! usage: jabjor-recorder --rect x,y,w,h   (desktop pixels)
//!        jabjor-recorder --wait           (get ready now, the area follows as WM_COPYDATA)
//!        jabjor-recorder --rescue         (finish recordings that were cut off; the exit code counts them)
mod audio;
mod camera;
mod clicks;
mod panel;
mod video;

use audio::Source;
use camera::Camera;
use jab_core::{lang::{self, tr}, log, settings::Settings, store, win, CLASS_RECORDER, COPYDATA_RECORD, MSG_REC_STOP};
use panel::{Devices, Hit, Look, What};
use std::{
    cell::Cell,
    path::PathBuf,
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicI64, Ordering::Relaxed},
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
        Storage::FileSystem::GetDiskFreeSpaceExW,
        System::{DataExchange::COPYDATASTRUCT, Power::*, Threading::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

const MSG_DONE: u32 = WM_APP + 1;
const MSG_DEVICES: u32 = WM_APP + 2;
const BAR_W: i32 = 532;
const BAR_H: i32 = 52;
/// Under the bar while there is something to say.
const NOTE_H: i32 = 30;
/// Pause, microphone, computer sound, camera, finish, discard.
const BUTTONS: [(i32, i32); 6] = [(112, 98), (220, 42), (266, 42), (312, 42), (364, 98), (466, 58)];

/// How long a `--wait` recorder lives without being given an area.
const WAIT_MS: u32 = 5 * 60_000;
const TIMER_TICK: usize = 1;
const TIMER_WAIT: usize = 2;
const TIMER_COUNT: usize = 3;
/// Say so before the drive fills up, and stop while there is still room to finish the file.
const DRIVE_LOW: u64 = 2 << 30;
const DRIVE_FULL: u64 = 300 << 20;

struct State {
    ctl: Arc<Control>,
    cfg: Settings,
    stopping: bool,
    result: Arc<Mutex<Option<Result<()>>>>,
    /// Hands the worker its job. Dropping it unused ends the worker.
    start: Option<Sender<(Job, PathBuf, PathBuf)>>,
    /// Unfinished file and final name, once the worker has its job.
    files: Option<(PathBuf, PathBuf)>,
    /// Recording has begun, any countdown is over.
    going: bool,
    /// The chosen area on the desktop.
    area: RECT,
    /// Microphone and computer sound.
    sound: Vec<Source>,
    epoch: Arc<AtomicI64>,
    end: Arc<AtomicBool>,
    camera: Option<Camera>,
    devices: Option<Devices>,
    found: Arc<Mutex<Option<Devices>>>,
    panel: HWND,
    hots: Vec<(RECT, Hit)>,
    hover: Option<Hit>,
    sliding: Option<(What, RECT)>,
    levels: [f32; 2],
    count: u32,
    counter: HWND,
    note: Option<&'static str>,
    free: u64,
    ticks: u32,
    /// Why the recording ended by itself.
    ended: Option<&'static str>,
}
impl State {
    fn new(cfg: Settings, ctl: Arc<Control>, start: Option<Sender<(Job, PathBuf, PathBuf)>>) -> State {
        State {
            ctl, cfg, stopping: false, result: Default::default(), start, files: None, going: false, area: RECT::default(), sound: vec![],
            epoch: Arc::new(i64::MAX.into()), end: Default::default(), camera: None, devices: None, found: Default::default(),
            panel: HWND::default(), hots: vec![], hover: None, sliding: None, levels: [0.0; 2], count: 0, counter: HWND::default(),
            note: None, free: u64::MAX, ticks: 0, ended: None,
        }
    }
    fn on(&self, w: What) -> bool {
        match w {
            What::Microphone => self.cfg.record_microphone,
            What::Speaker => self.cfg.record_system_audio,
            What::Camera => self.camera.is_some(),
        }
    }
    unsafe fn turn(&mut self, w: What) {
        let on = {
            let (on, _) = panel::setting(&mut self.cfg, w);
            *on = !*on;
            *on
        };
        self.set(w, on);
    }
    unsafe fn set(&mut self, w: What, on: bool) {
        match w {
            What::Microphone | What::Speaker => {
                if let Some(s) = self.sound.get(w as usize) {
                    s.knobs.turn(on);
                }
                self.levels[w as usize] = 0.0;
            }
            What::Camera => {
                self.remember_size();
                self.camera = None;
                if on {
                    self.camera = Camera::start(&self.cfg.camera, self.cfg.camera_width as i32, self.area).inspect_err(|e| log::write(&format!("camera window: {e}"))).ok();
                }
            }
        }
    }
    fn remember_size(&mut self) {
        if let (Some(_), Some(w)) = (&self.camera, camera::width()) {
            self.cfg.camera_width = w;
        }
    }
    /// Levels rise at once and fall slowly, which is easier to read.
    fn measure(&mut self) {
        for (l, s) in self.levels.iter_mut().zip(&self.sound) {
            *l = s.knobs.take_peak().max(*l * 0.8);
        }
    }
}
thread_local!(static STATE: Cell<*mut State> = const { Cell::new(std::ptr::null_mut()) });

unsafe fn state() -> Option<&'static mut State> {
    STATE.get().as_mut()
}

fn message(h: Option<HWND>, text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let t = win::wide(text);
    unsafe { MessageBoxW(h, PCWSTR(t.as_ptr()), w!("JabJor"), style | MB_TOPMOST | MB_SETFOREGROUND) }
}

unsafe fn draw_bar(dc: HDC, s: &State) {
    win::fill(dc, RECT { left: 0, top: 0, right: BAR_W, bottom: BAR_H + NOTE_H }, win::BLACK);
    let (font, bold, big, icons) = (win::ui_font(14, false), win::ui_font(14, true), win::ui_font(18, true), panel::icon_font(18));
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
    // What goes into the video. Off is dim and struck through.
    for (n, (what, icon)) in [(What::Microphone, "\u{E720}"), (What::Speaker, "\u{E767}"), (What::Camera, "\u{E714}")].into_iter().enumerate() {
        let (r, on) = (at(n + 1), s.on(what));
        win::tile(dc, r, 7, if on { win::RAISED } else { win::BLACK });
        win::text(dc, icons, icon, RECT { bottom: r.bottom - 4, ..r }, if on { win::WHITE } else { 0x808080 }, DT_CENTER);
        if !on {
            let (cx, cy) = ((r.left + r.right) / 2, mid - 2);
            let pen = |w, c: u32| CreatePen(PS_SOLID, w, COLORREF(c));
            for (p, d) in [(pen(5, 0), 0), (pen(2, 0x808080), 0)] {
                let old = SelectObject(dc, p.into());
                let _ = MoveToEx(dc, cx - 9 + d, cy - 9, None);
                let _ = LineTo(dc, cx + 9 + d, cy + 9);
                SelectObject(dc, old);
                let _ = DeleteObject(p.into());
            }
        } else if n < 2 {
            let (a, b) = (r.left + 7, r.right - 7);
            let to = a + ((b - a) as f32 * panel::share(s.levels[n])) as i32;
            win::fill(dc, RECT { left: a, right: b, top: r.bottom - 6, bottom: r.bottom - 4 }, 0x4A4A4A);
            win::fill(dc, RECT { left: a, right: to, top: r.bottom - 6, bottom: r.bottom - 4 }, win::WHITE);
        }
    }
    let r = at(4);
    win::tile(dc, r, 7, win::WHITE);
    win::text(dc, bold, if s.stopping { tr("Saving", "กำลังบันทึก") } else { tr("Done", "เสร็จ") }, r, win::BLACK, DT_CENTER);
    win::text(dc, font, tr("Discard", "ทิ้ง"), at(5), win::SOFT, DT_CENTER);
    if let Some(t) = s.note {
        win::fill(dc, RECT { left: 18, right: BAR_W - 18, top: BAR_H - 1, bottom: BAR_H }, win::RAISED);
        win::text(dc, bold, t, RECT { left: 18, right: BAR_W - 18, top: BAR_H, bottom: BAR_H + NOTE_H - 2 }, win::WHITE, DT_LEFT);
    }
    for f in [font, bold, big, icons] {
        let _ = DeleteObject(f.into());
    }
}

/// Draw off screen first, so nothing flickers.
unsafe fn redraw(h: HWND) {
    let _ = InvalidateRect(Some(h), None, false);
}

unsafe fn finish(h: HWND, s: &mut State) {
    s.stopping = true;
    s.ctl.stop.store(true, Relaxed);
    redraw(h);
}

/// Several times a second while recording: levels, and anything the user should know.
unsafe fn tick(h: HWND, s: &mut State) {
    s.measure();
    s.ticks += 1;
    if s.ticks % 50 == 1 {
        if let Some((temp, _)) = &s.files {
            let dir = win::wide(temp.parent().unwrap_or(temp));
            let mut free = u64::MAX;
            let _ = GetDiskFreeSpaceExW(PCWSTR(dir.as_ptr()), Some(&mut free), None, None);
            s.free = free;
        }
        if s.free < DRIVE_FULL && !s.stopping {
            s.ended = Some(tr("The drive is almost full, so recording stopped. Everything up to then is saved", "ไดรฟ์ใกล้เต็ม เลยหยุดอัดให้ก่อน ส่วนที่อัดมาแล้วบันทึกครบ"));
            finish(h, s);
        }
    }
    let note = if s.stopping {
        None
    } else if s.free < DRIVE_LOW {
        Some(tr("The drive is nearly full", "ไดรฟ์ใกล้เต็มแล้ว"))
    } else if s.camera.as_ref().is_some_and(|c| !c.live()) {
        Some(tr("The camera gives no picture. Another program may be using it", "กล้องไม่มีภาพ อาจมีโปรแกรมอื่นใช้อยู่"))
    } else if s.sound.first().is_some_and(|m| m.knobs.silent_for(6)) {
        Some(tr("The microphone gives no sound. Check that it is not muted", "ไม่มีเสียงเข้าไมค์เลย เช็คว่าปิดไมค์อยู่ไหม"))
    } else {
        None
    };
    if note.is_some() != s.note.is_some() {
        let _ = SetWindowPos(h, None, 0, 0, BAR_W, BAR_H + if note.is_some() { NOTE_H } else { 0 }, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
    s.note = note;
    redraw(h);
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(s) = state() else { return DefWindowProcW(h, m, w, l) };
    match m {
        WM_PAINT => win::paint(h, |dc| draw_bar(dc, s)),
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER if w.0 == TIMER_TICK => tick(h, s),
        WM_TIMER if w.0 == TIMER_COUNT => {
            s.count = s.count.saturating_sub(1);
            if s.count > 0 {
                redraw(s.counter);
            } else {
                record_now(h, s);
            }
        }
        MSG_DEVICES => {
            s.devices = s.found.lock().unwrap().take().or(s.devices.take());
            redraw(s.panel);
        }
        WM_COPYDATA => {
            let c = &*(l.0 as *const COPYDATASTRUCT);
            if c.dwData != COPYDATA_RECORD || c.cbData as usize != size_of::<RECT>() || s.start.is_none() {
                return LRESULT(0);
            }
            begin(h, s, *(c.lpData as *const RECT));
            return LRESULT(1);
        }
        // Nothing recorded yet: the user cancelled, so leave without a trace.
        MSG_REC_STOP | WM_CLOSE | WM_ENDSESSION | WM_TIMER if !s.going => {
            s.ctl.discard.store(true, Relaxed);
            s.ctl.stop.store(true, Relaxed);
            let _ = DestroyWindow(h);
        }
        WM_TIMER => {}
        MSG_REC_STOP | WM_CLOSE | WM_ENDSESSION => finish(h, s),
        WM_LBUTTONDOWN => {
            let (x, y) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
            match BUTTONS.iter().position(|b| x >= b.0 && x < b.0 + b.1 && (9..BAR_H - 9).contains(&y)) {
                Some(0) if !s.stopping => {
                    s.ctl.paused.fetch_xor(true, Relaxed);
                    redraw(h);
                }
                Some(n @ 1..=3) if !s.stopping => {
                    let what = [What::Microphone, What::Speaker, What::Camera][n - 1];
                    let on = !s.on(what);
                    // For this recording only; the panel is where lasting choices are made.
                    match what {
                        What::Microphone => s.cfg.record_microphone = on,
                        What::Speaker => s.cfg.record_system_audio = on,
                        What::Camera => {}
                    }
                    s.set(what, on);
                    redraw(h);
                }
                Some(4) if !s.stopping => finish(h, s),
                Some(5) if !s.stopping => {
                    let resume = !s.ctl.paused.swap(true, Relaxed);
                    if message(Some(h), tr("Discard this recording? It cannot be brought back", "ทิ้งวิดีโอที่อัดอยู่ใช่ไหม? ทิ้งแล้วเอากลับมาไม่ได้"), MB_YESNO | MB_ICONWARNING) == IDYES {
                        s.ctl.discard.store(true, Relaxed);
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

// ---- the panel before recording ----------------------------------------------------------------

/// Choose a device from a list. The first entry follows whatever Windows uses.
unsafe fn pick_device(h: HWND, s: &mut State, what: What) {
    // Plugged in since the panel opened? Look again; asking for sound devices is quick.
    if let Some(d) = &mut s.devices {
        match what {
            What::Microphone => d.microphones = audio::devices(false),
            What::Speaker => d.speakers = audio::devices(true),
            What::Camera => {}
        }
    }
    let Some(list) = s.devices.as_ref().map(|d| d.of(what).to_vec()) else { return };
    let mut rows: Vec<(String, String)> = vec![];
    if what != What::Camera {
        let usual = audio::usual(what == What::Speaker);
        rows.push((String::new(), format!("{}   ({usual})", tr("Same as Windows", "ตามที่ Windows ใช้อยู่"))));
    }
    rows.extend(list);
    let now = panel::setting(&mut s.cfg, what).1.clone();
    let Ok(menu) = CreatePopupMenu() else { return };
    for (n, (id, name)) in rows.iter().enumerate() {
        let t = win::wide(name.replace('&', "&&"));
        let on = *id == now || (what == What::Camera && n == 0 && !rows.iter().any(|r| r.0 == now));
        let _ = AppendMenuW(menu, if on { MF_CHECKED } else { MF_STRING }, n + 1, PCWSTR(t.as_ptr()));
    }
    let r = s.hots.iter().find(|x| x.1 == Hit::Device(what)).map(|x| x.0).unwrap_or_default();
    let mut p = POINT { x: r.left, y: r.bottom + 2 };
    let _ = ClientToScreen(h, &mut p);
    win::menus(true);
    let n = TrackPopupMenu(menu, TPM_RETURNCMD, p.x, p.y, None, h, None).0 as usize;
    let _ = DestroyMenu(menu);
    let Some((id, _)) = n.checked_sub(1).and_then(|n| rows.get(n)) else { return };
    let (on, device) = panel::setting(&mut s.cfg, what);
    *device = id.clone();
    // Choosing one means wanting it.
    let was = std::mem::replace(on, true);
    if let Some(x) = s.sound.get(what as usize) {
        x.knobs.choose(id);
    }
    if what == What::Camera || !was {
        s.set(what, true);
    }
}

unsafe fn slide(s: &mut State, x: i32) {
    let Some((what, r)) = s.sliding else { return };
    let v = panel::volume_at(r, x);
    match what {
        What::Microphone => s.cfg.microphone_volume = v,
        _ => s.cfg.speaker_volume = v,
    }
    if let Some(k) = s.sound.get(what as usize) {
        k.knobs.gain.store(v, Relaxed);
    }
}

unsafe fn press(h: HWND, bar: HWND, s: &mut State, hit: Hit) {
    match hit {
        Hit::Turn(w) => s.turn(w),
        Hit::Device(w) => pick_device(h, s, w),
        Hit::Volume(_) => {}
        Hit::Fps(f) => s.cfg.record_fps = f,
        Hit::Countdown(c) => s.cfg.record_countdown = c,
        Hit::Pointer => s.cfg.record_cursor ^= true,
        Hit::Clicks => s.cfg.record_clicks ^= true,
        Hit::Cancel => {
            keep(s);
            let _ = DestroyWindow(bar);
            return;
        }
        Hit::Go => {
            keep(s);
            let _ = ShowWindow(h, SW_HIDE);
            return count_down(bar, s);
        }
    }
    redraw(h);
}
/// Remember the choices for next time, without undoing what was changed elsewhere meanwhile.
fn keep(s: &mut State) {
    s.remember_size();
    let mine = s.cfg.clone();
    let mut all = Settings::load();
    all.record_system_audio = mine.record_system_audio;
    all.record_microphone = mine.record_microphone;
    all.record_camera = mine.record_camera;
    all.record_cursor = mine.record_cursor;
    all.record_clicks = mine.record_clicks;
    all.record_fps = mine.record_fps;
    all.record_countdown = mine.record_countdown;
    all.microphone = mine.microphone;
    all.speaker = mine.speaker;
    all.camera = mine.camera;
    all.microphone_volume = mine.microphone_volume;
    all.speaker_volume = mine.speaker_volume;
    all.camera_width = mine.camera_width;
    all.save();
}

unsafe extern "system" fn panel_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(s) = state() else { return DefWindowProcW(h, m, w, l) };
    let class = win::wide(CLASS_RECORDER);
    let bar = FindWindowW(PCWSTR(class.as_ptr()), None).unwrap_or_default();
    let (x, y) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
    let has = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    match m {
        WM_PAINT => {
            let size = (s.area.right - s.area.left, s.area.bottom - s.area.top);
            let quiet = s.sound.first().is_some_and(|k| k.knobs.silent_for(3));
            let look = Look { cfg: &s.cfg, devices: s.devices.as_ref(), levels: s.levels, quiet, size, hover: s.hover };
            let mut hots = vec![];
            win::paint(h, |dc| hots = panel::draw(dc, &look));
            s.hots = hots;
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER => {
            s.measure();
            redraw(h);
        }
        WM_MOUSEMOVE => {
            slide(s, x);
            let over = s.hots.iter().find(|r| has(&r.0)).map(|r| r.1);
            if over != s.hover || s.sliding.is_some() {
                s.hover = over;
                redraw(h);
            }
        }
        WM_LBUTTONDOWN => match s.hots.iter().find(|r| has(&r.0)).copied() {
            Some((r, Hit::Volume(what))) => {
                s.sliding = Some((what, r));
                SetCapture(h);
                slide(s, x);
                redraw(h);
            }
            Some((_, hit)) => press(h, bar, s, hit),
            None => {
                SendMessageW(h, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
            }
        },
        WM_LBUTTONUP => {
            if s.sliding.take().is_some() {
                let _ = ReleaseCapture();
            }
        }
        WM_SETCURSOR if (l.0 & 0xFFFF) as u32 == HTCLIENT => {
            if let Ok(c) = LoadCursorW(None, if s.hover.is_some() { IDC_HAND } else { IDC_ARROW }) {
                SetCursor(Some(c));
            }
            return LRESULT(1);
        }
        WM_KEYDOWN => match VIRTUAL_KEY(w.0 as u16) {
            VK_RETURN => press(h, bar, s, Hit::Go),
            VK_ESCAPE => press(h, bar, s, Hit::Cancel),
            VK_M => press(h, bar, s, Hit::Turn(What::Microphone)),
            VK_S => press(h, bar, s, Hit::Turn(What::Speaker)),
            VK_C => press(h, bar, s, Hit::Turn(What::Camera)),
            _ => {}
        },
        WM_CLOSE => press(h, bar, s, Hit::Cancel),
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

unsafe fn show_panel(bar: HWND, s: &mut State, work: RECT) -> Result<()> {
    let class = w!("jabjor.RecordPanel");
    RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(panel_proc), hIcon: win::app_icon(32), lpszClassName: class, ..Default::default() });
    let a = s.area;
    let x = ((a.left + a.right - panel::W) / 2).clamp(work.left, (work.right - panel::W).max(work.left));
    let y = ((a.top + a.bottom - panel::H) / 2).clamp(work.top, (work.bottom - panel::H).max(work.top));
    s.panel = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, class, w!("JabJor"), WS_POPUP, x, y, panel::W, panel::H, None, None, None, None)?;
    win::round_window(s.panel);
    let _ = ShowWindow(s.panel, SW_SHOW);
    let _ = SetForegroundWindow(s.panel);
    SetTimer(Some(s.panel), TIMER_TICK, 60, None);
    let (found, raw) = (s.found.clone(), bar.0 as isize);
    std::thread::spawn(move || {
        let d = Devices { microphones: audio::devices(false), speakers: audio::devices(true), cameras: camera::devices(), usual: [audio::usual(false), audio::usual(true)] };
        *found.lock().unwrap() = Some(d);
        let _ = PostMessageW(Some(HWND(raw as _)), MSG_DEVICES, WPARAM(0), LPARAM(0));
    });
    Ok(())
}

unsafe extern "system" fn count_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(s) = state().filter(|_| m == WM_PAINT) else { return DefWindowProcW(h, m, w, l) };
    win::paint(h, |dc| {
        let r = RECT { left: 0, top: 0, right: 120, bottom: 120 };
        win::fill(dc, r, win::BLACK);
        let f = win::ui_font(64, true);
        win::text(dc, f, &s.count.to_string(), r, win::WHITE, DT_CENTER);
        let _ = DeleteObject(f.into());
    });
    LRESULT(0)
}
unsafe fn count_down(bar: HWND, s: &mut State) {
    s.count = s.cfg.record_countdown.min(10);
    if s.count == 0 {
        return record_now(bar, s);
    }
    // Get the video file and the screen ready while the numbers run.
    if !hand_over(bar, s) {
        return;
    }
    let class = w!("jabjor.RecordCount");
    RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(count_proc), lpszClassName: class, ..Default::default() });
    let a = s.area;
    if let Ok(c) = CreateWindowExW(FLOATING | WS_EX_TRANSPARENT, class, None, WS_POPUP, (a.left + a.right) / 2 - 60, (a.top + a.bottom) / 2 - 60, 120, 120, None, None, None, None) {
        win::round_window(c);
        let _ = SetWindowDisplayAffinity(c, WDA_EXCLUDEFROMCAPTURE);
        let _ = ShowWindow(c, SW_SHOWNOACTIVATE);
        s.counter = c;
    }
    SetTimer(Some(bar), TIMER_COUNT, 1000, None);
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

/// The area is known: mark it, start listening, then ask or record at once.
unsafe fn begin(bar: HWND, s: &mut State, want: RECT) {
    let _ = KillTimer(Some(bar), TIMER_WAIT);
    let monitor = MonitorFromRect(&want, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(monitor, &mut mi);
    let m = mi.rcMonitor;
    let rect = fit(want, m);
    let r = RECT { left: rect.left + m.left, top: rect.top + m.top, right: rect.right + m.left, bottom: rect.bottom + m.top };
    s.area = r;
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
    let c = &s.cfg;
    s.sound = vec![
        Source::start(false, c.record_microphone, &c.microphone, c.microphone_volume, s.epoch.clone(), s.end.clone()),
        Source::start(true, c.record_system_audio, &c.speaker, c.speaker_volume, s.epoch.clone(), s.end.clone()),
    ];
    if s.cfg.record_camera {
        s.set(What::Camera, true);
    }
    if s.cfg.record_panel {
        match show_panel(bar, s, mi.rcWork) {
            Ok(()) => return,
            Err(e) => log::write(&format!("panel: {e}")),
        }
    }
    record_now(bar, s);
}

/// Give the worker its job. It waits for `epoch` before it keeps anything.
unsafe fn hand_over(bar: HWND, s: &mut State) -> bool {
    let Some(start) = s.start.take() else { return true };
    let r = s.area;
    let monitor = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(monitor, &mut mi);
    let m = mi.rcMonitor;
    let last = match store::new_path(&store::root(&s.cfg), "mp4") {
        Ok(p) => p,
        Err(e) => {
            log::write(&format!("no place for the video: {e}"));
            message(None, tr("Could not create the video file. Check the drive's free space and the picture folder", "สร้างไฟล์วิดีโอไม่ได้ เช็คพื้นที่ว่างของไดรฟ์และโฟลเดอร์ภาพ"), MB_OK | MB_ICONERROR);
            let _ = DestroyWindow(bar);
            return false;
        }
    };
    // Hidden from the library until complete.
    let temp = last.with_file_name(format!("rec-{}", last.file_name().unwrap_or_default().to_string_lossy()));
    let job = Job {
        monitor: monitor.0 as isize,
        rect: RECT { left: r.left - m.left, top: r.top - m.top, right: r.right - m.left, bottom: r.bottom - m.top },
        fps: s.cfg.record_fps.clamp(5, 60),
        cursor: s.cfg.record_cursor,
        tracks: s.sound.iter().map(|k| k.track.clone()).collect(),
        epoch: s.epoch.clone(),
    };
    let _ = start.send((job, temp.clone(), last.clone()));
    s.files = Some((temp, last));
    true
}

/// Recording begins this moment: say so, and show the controls around the chosen area.
unsafe fn record_now(bar: HWND, s: &mut State) {
    let _ = KillTimer(Some(bar), TIMER_COUNT);
    for h in [s.panel, s.counter] {
        if !h.is_invalid() {
            let _ = DestroyWindow(h);
        }
    }
    (s.panel, s.counter) = (HWND::default(), HWND::default());
    if !hand_over(bar, s) {
        return;
    }
    // Sound counts from here even if the first picture takes longer.
    s.epoch.store(video::now(), Relaxed);
    s.going = true;

    // Below the area when there is room, otherwise inside it at the bottom.
    let r = s.area;
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST), &mut mi);
    let work = mi.rcWork;
    let x = ((r.left + r.right - BAR_W) / 2).clamp(work.left, (work.right - BAR_W).max(work.left));
    let tall = BAR_H + NOTE_H;
    let y = if r.bottom + 12 + tall <= work.bottom { r.bottom + 12 } else { work.bottom - tall - 16 };
    let _ = SetWindowPos(bar, Some(HWND_TOPMOST), x, y, BAR_W, BAR_H, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    SetTimer(Some(bar), TIMER_TICK, 100, None);
    // A presentation should not end because the screen went to sleep.
    SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
    // The six seconds of silence before a warning count from here.
    for k in s.sound.iter().filter(|k| k.knobs.on.load(Relaxed)) {
        k.knobs.turn(true);
    }
    if s.cfg.record_clicks {
        clicks::start(r, s.ctl.clone(), s.end.clone());
    }
}

const EDGE: PCWSTR = w!("jabjor.Edge");
const FLOATING: WINDOW_EX_STYLE = WINDOW_EX_STYLE(WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0);

fn main() -> Result<()> {
    lang::reload();
    log::catch_panics();
    win::use_physical_pixels();
    unsafe {
        if std::env::args().any(|a| a == "--rescue") {
            let _one = CreateMutexW(None, true, w!("Local\\jabjor.Rescue"))?;
            let saved = if GetLastError() == ERROR_ALREADY_EXISTS || jab_media::start().is_err() { 0 } else { jab_media::rescue(&store::root(&Settings::load())) };
            std::process::exit(saved as i32);
        }
        let _one = CreateMutexW(None, true, w!("Local\\jabjor.Recorder"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        let area = parse_rect();
        if area.is_none() && !std::env::args().any(|a| a == "--wait") {
            message(None, tr("Start a recording from the JabJor icon beside the clock", "เริ่มอัดวิดีโอได้จากไอคอน JabJor ข้างนาฬิกา"), MB_OK);
            return Ok(());
        }
        let (start, jobs) = channel::<(Job, PathBuf, PathBuf)>();
        let ctl = Arc::new(Control::default());
        let mut s = State::new(Settings::load(), ctl.clone(), Some(start));
        let result = s.result.clone();
        STATE.set(&mut s);

        let class = win::wide(CLASS_RECORDER);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hCursor: LoadCursorW(None, IDC_ARROW)?, hIcon: win::app_icon(32), lpszClassName: PCWSTR(class.as_ptr()), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(edge_proc), lpszClassName: EDGE, ..Default::default() });
        let bar = CreateWindowExW(FLOATING, PCWSTR(class.as_ptr()), w!("JabJor"), WS_POPUP, 0, 0, BAR_W, BAR_H, None, None, None, None)?;
        win::round_window(bar);
        let _ = SetWindowDisplayAffinity(bar, WDA_EXCLUDEFROMCAPTURE);

        let raw = bar.0 as isize;
        let worker = std::thread::spawn(move || {
            let work = || -> Option<Result<()>> {
                let ready = prepare();
                let (job, temp, last) = jobs.recv().ok()?;
                Some(ready.and_then(|r| record(r, &job, &ctl, &temp)).and_then(|_| {
                    if ctl.discard.load(Relaxed) {
                        return Ok(());
                    }
                    jab_media::finish(&temp, &last).map_err(|e| Error::new(E_FAIL, e.to_string()))
                }))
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
        s.end.store(true, Relaxed);
        s.camera = None;
        let _ = worker.join();
        // Lets go of the microphone properly.
        s.sound.drain(..).for_each(Source::join);
        let outcome = s.result.lock().unwrap().take();
        if let Some((temp, last)) = s.files.take() {
            match outcome {
                _ if s.ctl.discard.load(Relaxed) => {
                    let _ = std::fs::remove_file(&temp);
                }
                Some(Ok(())) => {
                    if s.cfg.open_editor && !win::send_path_to_editor(&last) {
                        let _ = Command::new(win::sibling("jabjor-editor.exe")).arg(&last).spawn();
                    }
                    if let Some(why) = s.ended {
                        message(None, why, MB_OK | MB_ICONWARNING);
                    }
                }
                other => {
                    let why = other.and_then(|r| r.err()).map(|e| format!("{e}")).unwrap_or_default();
                    log::write(&format!("recording failed: {why}"));
                    // What was written up to the failure is whole; keep it.
                    let kept = jab_media::finish(&temp, &last).is_ok();
                    let what = if kept { tr("The recording stopped early. What was recorded until then is saved", "การอัดหยุดก่อนเวลา ส่วนที่อัดไว้แล้วบันทึกให้ครบ") } else { tr("The recording failed", "อัดวิดีโอไม่สำเร็จ") };
                    message(None, &format!("{what}\n{why}"), MB_OK | MB_ICONERROR);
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
        let mut s = State::new(Settings { record_microphone: true, ..Default::default() }, ctl.clone(), None);
        (s.note, s.levels) = (Some(tr("The microphone gives no sound. Check that it is not muted", "")), [0.02, 0.2]);
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &win::dib_info(BAR_W, (BAR_H + NOTE_H) * 3), DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            SelectObject(dc, bmp.into());
            let dot = |n: i32| GetPixel(dc, 24, n * (BAR_H + NOTE_H) + BAR_H / 2).0;
            for n in 0..3 {
                ctl.started.store(n > 0, Relaxed);
                ctl.paused.store(n == 2, Relaxed);
                ctl.active_ms.store(83_000, Relaxed);
                let _ = SetViewportOrgEx(dc, 0, n * (BAR_H + NOTE_H), None);
                draw_bar(dc, &s);
                let _ = SetViewportOrgEx(dc, 0, 0, None);
            }
            assert_eq!(dot(1), 0x303BFF, "red only while recording");
            assert!(dot(0) == 0x5A5A5A && dot(2) == 0x5A5A5A);
            if let Some(dir) = std::env::var_os("JAB_LOOK") {
                let px = std::slice::from_raw_parts(bits as *const u8, (BAR_W * (BAR_H + NOTE_H) * 12) as usize).to_vec();
                let mut i = jab_core::image::Image { w: BAR_W as u32, h: (BAR_H + NOTE_H) as u32 * 3, px };
                i.px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
                i.save_png(&std::path::Path::new(&dir).join("bar.png")).unwrap();
            }
        }
    }
}
