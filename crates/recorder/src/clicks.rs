//! A ring that spreads where the mouse is clicked, so viewers can follow along.
use crate::video::Control;
use jab_core::win;
use std::{
    cell::Cell,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc,
    },
    time::Instant,
};
use windows::{
    core::*,
    Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*},
};

const SIZE: i32 = 88;
const LASTS: f32 = 0.38;
thread_local!(static AT: Cell<Option<POINT>> = const { Cell::new(None) });

unsafe extern "system" fn on_mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && matches!(w.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
        AT.set(Some((*(l.0 as *const MSLLHOOKSTRUCT)).pt));
    }
    CallNextHookEx(None, code, w, l)
}

/// White ring between two black ones, visible on any picture. `t` runs from 0 to 1. Premultiplied BGRA.
fn ring(t: f32, px: &mut [u8]) {
    let (r, fade) = (12.0 + 26.0 * (1.0 - (1.0 - t).powi(2)), 1.0 - t * t);
    for (n, p) in px.chunks_exact_mut(4).enumerate() {
        let (x, y) = ((n as i32 % SIZE) as f32 + 0.5, (n as i32 / SIZE) as f32 + 0.5);
        let d = ((x - SIZE as f32 / 2.0).hypot(y - SIZE as f32 / 2.0) - r).abs();
        let band = |half: f32| (half - d + 0.5).clamp(0.0, 1.0);
        let (all, white) = (band(3.5) * fade, band(2.0) * fade);
        let g = (white * 255.0) as u8;
        p.copy_from_slice(&[g, g, g, (all.max(white) * 255.0) as u8]);
    }
}

/// Runs until `stop`. Draws only while recording, and only for clicks inside `area`.
pub fn start(area: RECT, ctl: Arc<Control>, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || unsafe {
        let class = w!("jabjor.Click");
        unsafe extern "system" fn plain(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            DefWindowProcW(h, m, w, l)
        }
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain), lpszClassName: class, ..Default::default() });
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED;
        let Ok(h) = CreateWindowExW(ex, class, None, WS_POPUP, 0, 0, SIZE, SIZE, None, None, None, None) else { return };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(Some(dc), &win::dib_info(SIZE, SIZE), DIB_RGB_COLORS, &mut bits, None, 0) else { return };
        SelectObject(dc, bmp.into());
        let px = std::slice::from_raw_parts_mut(bits as *mut u8, (SIZE * SIZE * 4) as usize);
        let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0);
        if let Err(e) = &hook {
            jab_core::log::write(&format!("clicks cannot be shown: {e}"));
        }
        let mut now: Option<(POINT, Instant)> = None;
        while !stop.load(Relaxed) {
            // The hook runs on this thread, so messages must keep moving or the mouse would lag.
            let wait = if now.is_some() { 12 } else { 200 };
            MsgWaitForMultipleObjects(None, false, wait, QS_ALLINPUT);
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
            if let Some(p) = AT.take() {
                let inside = p.x >= area.left && p.x < area.right && p.y >= area.top && p.y < area.bottom;
                let mut owner = 0;
                GetWindowThreadProcessId(WindowFromPoint(p), Some(&mut owner));
                if inside && owner != std::process::id() && ctl.started.load(Relaxed) && !ctl.paused.load(Relaxed) {
                    now = Some((p, Instant::now()));
                }
            }
            if let Some((p, since)) = now {
                let t = since.elapsed().as_secs_f32() / LASTS;
                if t >= 1.0 {
                    now = None;
                    let _ = ShowWindow(h, SW_HIDE);
                    continue;
                }
                ring(t, px);
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
                let at = POINT { x: p.x - SIZE / 2, y: p.y - SIZE / 2 };
                let _ = UpdateLayeredWindow(h, None, Some(&at), Some(&SIZE2), Some(dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
                // The click may have just brought another always-on-top window in front of the ring.
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
        if let Ok(hook) = hook {
            let _ = UnhookWindowsHookEx(hook);
        }
        let _ = DestroyWindow(h);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bmp.into());
    });
}
const SIZE2: windows::Win32::Foundation::SIZE = windows::Win32::Foundation::SIZE { cx: SIZE, cy: SIZE };
