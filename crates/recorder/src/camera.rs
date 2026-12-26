//! The camera picture is an ordinary window on top of the screen, so it is recorded with everything
//! else and what the user sees is what the video shows. Drag to move, wheel to resize.
use jab_core::{image::Image, lang::tr, log, win};
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering::Relaxed},
        Arc, Mutex,
    },
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        Media::MediaFoundation::*,
        System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED},
        UI::WindowsAndMessaging::*,
    },
};

const MSG_FRAME: u32 = WM_APP + 20;
const CLASS: PCWSTR = w!("jabjor.Camera");
/// 0 until the first picture.
const LIVE: u8 = 1;
const FAILED: u8 = 2;

#[derive(Default)]
struct Shared {
    frame: Mutex<Option<Image>>,
    stop: AtomicBool,
    state: AtomicU8,
}

struct Face {
    shared: Arc<Shared>,
    width: i32,
}
thread_local!(static FACE: RefCell<Option<Face>> = const { RefCell::new(None) });

pub struct Camera {
    pub win: HWND,
    shared: Arc<Shared>,
}

unsafe fn text(a: &IMFActivate, key: &GUID) -> String {
    let (mut p, mut n) = (PWSTR::null(), 0);
    if a.GetAllocatedString(key, &mut p, &mut n).is_err() {
        return String::new();
    }
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as _));
    s
}

unsafe fn sources() -> Result<Vec<IMFActivate>> {
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
    let mut a = None;
    MFCreateAttributes(&mut a, 1)?;
    let a = a.ok_or(Error::from(E_POINTER))?;
    a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
    let (mut p, mut n) = (std::ptr::null_mut(), 0);
    MFEnumDeviceSources(&a, &mut p, &mut n)?;
    if p.is_null() {
        return Ok(vec![]);
    }
    let v = std::slice::from_raw_parts_mut(p, n as usize).iter_mut().filter_map(Option::take).collect();
    CoTaskMemFree(Some(p as _));
    Ok(v)
}

/// Cameras: id and name.
pub fn devices() -> Vec<(String, String)> {
    unsafe {
        match sources() {
            Ok(v) => v.iter().map(|a| (text(a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK), text(a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME))).collect(),
            Err(e) => {
                log::write(&format!("cameras: {e}"));
                vec![]
            }
        }
    }
}

/// Read pictures until told to stop. The device is released on return, which turns its light off.
unsafe fn watch(id: &str, shared: &Shared, win: isize) -> Result<()> {
    let all = sources()?;
    let link = |a: &&IMFActivate| text(a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK) == id;
    let a = all.iter().find(link).or(all.first()).ok_or(Error::new(E_FAIL, "no camera"))?;
    let src: IMFMediaSource = a.ActivateObject()?;
    let result = (|| {
        let mut at = None;
        MFCreateAttributes(&mut at, 1)?;
        let at = at.ok_or(Error::from(E_POINTER))?;
        at.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let r = MFCreateSourceReaderFromMediaSource(&src, &at)?;
        const FIRST: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        // A small wide picture is plenty; the full size of the camera would only cost power.
        let mut best: Option<(u64, IMFMediaType)> = None;
        let mut n = 0;
        while let Ok(t) = r.GetNativeMediaType(FIRST, n) {
            n += 1;
            let size = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
            let rate = t.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
            let (w, h) = (size >> 32, size & 0xFFFF_FFFF);
            let fps = (rate >> 32) / (rate & 0xFFFF_FFFF).max(1);
            if h == 0 {
                continue;
            }
            let score = w.abs_diff(960) + if w * 9 == h * 16 { 0 } else { 400 } + if (24..=31).contains(&fps) { 0 } else { 2000 } + if w < 640 { 1000 } else { 0 };
            if best.as_ref().is_none_or(|b| score < b.0) {
                best = Some((score, t));
            }
        }
        let native = best.ok_or(Error::new(E_FAIL, "the camera offers no picture"))?.1;
        r.SetCurrentMediaType(FIRST, None, &native)?;
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        r.SetCurrentMediaType(FIRST, None, &t)?;
        let t = r.GetCurrentMediaType(FIRST)?;
        let size = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (w, h) = ((size >> 32) as usize, size as u32 as usize);
        let up = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).is_ok_and(|s| (s as i32) < 0);
        while !shared.stop.load(Relaxed) {
            let (mut flags, mut s) = (0, None);
            r.ReadSample(FIRST, 0, None, Some(&mut flags), None, Some(&mut s))?;
            if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 {
                return Err(Error::new(E_FAIL, "the camera stopped"));
            }
            let Some(s) = s else { continue };
            let b = s.ConvertToContiguousBuffer()?;
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            b.Lock(&mut p, None, Some(&mut n))?;
            if n as usize >= w * h * 4 {
                let all = std::slice::from_raw_parts(p, w * h * 4);
                let px = if up { all.chunks_exact(w * 4).rev().flatten().copied().collect() } else { all.to_vec() };
                *shared.frame.lock().unwrap() = Some(Image { w: w as u32, h: h as u32, px });
                shared.state.store(LIVE, Relaxed);
            }
            b.Unlock()?;
            let _ = PostMessageW(Some(HWND(win as _)), MSG_FRAME, WPARAM(0), LPARAM(0));
        }
        Ok(())
    })();
    let _ = src.Shutdown();
    let _ = a.ShutdownObject();
    result
}

unsafe fn paint(h: HWND, f: &Face) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(h, &mut ps);
    let mut r = RECT::default();
    let _ = GetClientRect(h, &mut r);
    match &*f.shared.frame.lock().unwrap() {
        Some(i) => {
            // Fill the window, cutting what does not fit its shape.
            let (iw, ih) = (i.w as i32, i.h as i32);
            let (sw, sh) = if iw * r.bottom > ih * r.right { (ih * r.right / r.bottom.max(1), ih) } else { (iw, iw * r.bottom / r.right.max(1)) };
            SetStretchBltMode(dc, HALFTONE);
            StretchDIBits(dc, 0, 0, r.right, r.bottom, (iw - sw) / 2, (ih - sh) / 2, sw, sh, Some(i.px.as_ptr() as _), &win::dib_info(iw, ih), DIB_RGB_COLORS, SRCCOPY);
        }
        None => {
            win::fill(dc, r, win::BLACK);
            let font = win::ui_font(13, false);
            let t = if f.shared.state.load(Relaxed) == FAILED { tr("Camera is busy or blocked", "กล้องถูกใช้อยู่หรือถูกปิดกั้น") } else { tr("Starting camera", "กำลังเปิดกล้อง") };
            win::text(dc, font, t, r, win::SOFT, DT_CENTER);
            let _ = DeleteObject(font.into());
        }
    }
    let _ = EndPaint(h, &ps);
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_PAINT => FACE.with(|f| {
            if let Some(f) = &*f.borrow() {
                paint(h, f);
            }
        }),
        WM_ERASEBKGND => return LRESULT(1),
        MSG_FRAME => {
            let _ = InvalidateRect(Some(h), None, false);
        }
        WM_LBUTTONDOWN => {
            SendMessageW(h, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
        }
        WM_SETCURSOR => {
            if let Ok(c) = LoadCursorW(None, IDC_SIZEALL) {
                SetCursor(Some(c));
            }
            return LRESULT(1);
        }
        WM_MOUSEWHEEL => {
            let up = (w.0 >> 16) as i16 > 0;
            let width = FACE.with(|f| f.borrow_mut().as_mut().map(|f| {
                f.width = (f.width + if up { 32 } else { -32 }).clamp(160, 960);
                f.width
            }));
            if let Some(width) = width {
                // Grow around the middle.
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                let (cx, cy, hgt) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2, width * 9 / 16);
                let _ = SetWindowPos(h, None, cx - width / 2, cy - hgt / 2, width, hgt, SWP_NOZORDER | SWP_NOACTIVATE);
                let _ = InvalidateRect(Some(h), None, false);
            }
        }
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

impl Camera {
    /// Show the camera in the lower right corner of the recorded area.
    pub unsafe fn start(id: &str, width: i32, area: RECT) -> Result<Camera> {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: CLASS, ..Default::default() });
        let width = width.min((area.right - area.left) * 2 / 5).clamp(160, 960);
        let (hgt, gap) = (width * 9 / 16, 16);
        let win = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, CLASS, w!("jabjor camera"), WS_POPUP,
            area.right - width - gap, area.bottom - hgt - gap, width, hgt, None, None, None, None,
        )?;
        let shared = Arc::new(Shared::default());
        FACE.with(|f| *f.borrow_mut() = Some(Face { shared: shared.clone(), width }));
        win::round_window(win);
        let _ = ShowWindow(win, SW_SHOWNOACTIVATE);
        let (s, id, raw) = (shared.clone(), id.to_owned(), win.0 as isize);
        std::thread::spawn(move || {
            if let Err(e) = watch(&id, &s, raw) {
                log::write(&format!("camera: {e}"));
                *s.frame.lock().unwrap() = None;
                s.state.store(FAILED, Relaxed);
                let _ = PostMessageW(Some(HWND(raw as _)), MSG_FRAME, WPARAM(0), LPARAM(0));
            }
        });
        Ok(Camera { win, shared })
    }
    pub fn live(&self) -> bool {
        self.shared.state.load(Relaxed) != FAILED
    }
}
impl Drop for Camera {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        unsafe {
            let _ = DestroyWindow(self.win);
        }
    }
}
/// The size the user left the camera at.
pub fn width() -> Option<u32> {
    FACE.with(|f| f.borrow().as_ref().map(|f| f.width as u32))
}
