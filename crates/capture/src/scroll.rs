//! Captures a long page: scrolls the window under the chosen area and joins what it sees.
use crate::{hook, overlay, stitch::*};
use jab_core::{image::Image, lang::tr, log, win};
use std::{cell::Cell, sync::atomic::Ordering::Relaxed, time::{Duration, Instant}};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

/// Longest picture: enough for almost any article, small enough to open and edit.
const MAX_ROWS: usize = 30_000;
const MAX_BYTES: usize = 240 << 20;
const HINT_W: i32 = 430;
const HINT_H: i32 = 44;
/// The left part, which shows the size and is drawn again at every step.
const SIZE_W: i32 = 160;
pub const MIN_SIZE: (i32, i32) = (100, 200);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum End {
    /// The end of the page, or the user said it is enough.
    Done,
    /// The page did not move at all.
    Fixed,
    /// The page changed too much to go on; the picture ends there.
    Lost,
    /// The picture reached its longest.
    Full,
}

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Go,
    Enough,
    Cancel,
}
thread_local! {
    static ASK: Cell<Ask> = const { Cell::new(Ask::Go) };
    /// Width and height of the picture so far.
    static SIZE: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_KEYDOWN => match VIRTUAL_KEY(w.0 as u16) {
            VK_ESCAPE => ASK.set(Ask::Cancel),
            VK_RETURN => ASK.set(Ask::Enough),
            _ => {}
        },
        WM_ERASEBKGND => return LRESULT(1),
        WM_LBUTTONUP => ASK.set(Ask::Enough),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let screen = BeginPaint(h, &mut ps);
            // Finished off screen first: drawn straight to the window, it blinks with every step.
            let dc = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, HINT_W, HINT_H);
            let old = SelectObject(dc, bmp.into());
            draw(dc);
            let _ = BitBlt(screen, 0, 0, HINT_W, HINT_H, Some(dc), 0, 0, SRCCOPY);
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            let _ = EndPaint(h, &ps);
        }
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

unsafe fn draw(dc: HDC) {
    let (font, bold) = (win::ui_font(14, false), win::ui_font(14, true));
    let all = RECT { left: 0, top: 0, right: HINT_W, bottom: HINT_H };
    win::fill(dc, all, win::BLACK);
    let (w, h) = SIZE.get();
    win::text(dc, bold, &format!("{w} × {h} px"), RECT { left: 18, ..all }, win::WHITE, DT_LEFT);
    let mut x = HINT_W - 14;
    for (key, what) in [("Esc", tr("Cancel", "ยกเลิก")), ("Enter", tr("Stop here", "พอแค่นี้"))] {
        x -= win::text_width(dc, font, what);
        win::text(dc, font, what, RECT { left: x, ..all }, win::SOFT, DT_LEFT);
        x -= win::text_width(dc, bold, key) + 21;
        let cap = RECT { left: x, right: x + win::text_width(dc, bold, key) + 14, top: 10, bottom: HINT_H - 10 };
        win::tile(dc, cap, 5, win::RAISED);
        win::text(dc, bold, key, cap, win::WHITE, DT_CENTER);
        x -= 16;
    }
    for f in [font, bold] {
        let _ = DeleteObject(f.into());
    }
}

/// Beside the area when there is room, else inside its lower edge. It is never in the picture.
fn hint_place(r: RECT, m: RECT) -> POINT {
    let x = ((r.left + r.right - HINT_W) / 2).clamp(m.left, (m.right - HINT_W).max(m.left));
    let y = if r.bottom + 12 + HINT_H <= m.bottom {
        r.bottom + 12
    } else if r.top - 12 - HINT_H >= m.top {
        r.top - 12 - HINT_H
    } else {
        r.bottom - 12 - HINT_H
    };
    POINT { x, y }
}

/// Handle window messages for a while. False when the program is closing.
fn wait(ms: u64) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        unsafe {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                if m.message == WM_QUIT {
                    ASK.set(Ask::Cancel);
                    PostQuitMessage(m.wParam.0 as i32);
                    return false;
                }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || ASK.get() != Ask::Go {
            return true;
        }
        std::thread::sleep(left.min(Duration::from_millis(8)));
    }
}

fn wheel(at: POINT, rest: POINT, notches: i32) {
    unsafe {
        // Move and turn in one call, so a hand on the mouse cannot come between the two.
        let v = win::virtual_screen();
        let part = |p: i32, from: i32, to: i32| (((p - from) as i64 * 65536 + 32768) / (to - from) as i64) as i32;
        let go = MOUSEINPUT {
            dx: part(at.x, v.left, v.right),
            dy: part(at.y, v.top, v.bottom),
            dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            ..Default::default()
        };
        let turn = MOUSEINPUT { dwFlags: MOUSEEVENTF_WHEEL, mouseData: (-120 * notches) as u32, ..Default::default() };
        let both = [go, turn].map(|mi| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } });
        if SendInput(&both, size_of::<INPUT>() as i32) != 2 {
            log::write("Windows refused the scroll; the page may belong to an administrator program");
        }
        wait(60);
        // Off the page, so nothing under the mouse lights up in the picture.
        let _ = SetCursorPos(rest.x, rest.y);
    }
}

/// Wait until the page has moved and come to rest.
fn settled(r: RECT, before: &Marks) -> Result<Image> {
    let start = Instant::now();
    let mut last: Option<Marks> = None;
    loop {
        wait(35);
        let img = win::grab_screen(r, false)?;
        let now = Marks::of(&img);
        let ms = start.elapsed().as_millis();
        if let Some(l) = &last {
            let moving = now.differs(l);
            // A small part that never rests is a video or an animation on the page.
            let calm = moving == 0 || (ms > 500 && moving * 20 < now.len());
            if calm && (ms > 400 || now.differs(before) > 0) {
                return Ok(img);
            }
        }
        if ms > 1500 || ASK.get() != Ask::Go {
            return Ok(img);
        }
        last = Some(now);
    }
}

/// Scroll down from what is on screen. `None` when cancelled.
pub fn run(r: RECT, mouse: POINT) -> Result<Option<(Image, End)>> {
    let mut old = POINT::default();
    ASK.set(Ask::Go);
    SIZE.set(((r.right - r.left) as usize, (r.bottom - r.top) as usize));
    let hint = unsafe {
        let _ = GetCursorPos(&mut old);
        let class = w!("jabjor.Scroll");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
        let p = hint_place(r, overlay::monitor_at(POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }));
        let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class, w!("JabJor"), WS_POPUP, p.x, p.y, HINT_W, HINT_H, None, None, None, None)?;
        win::round_window(h);
        // Hiding it from captures is only needed on top of the area.
        if p.y < r.bottom && p.y + HINT_H > r.top {
            if let Err(e) = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE) {
                log::write(&format!("the scroll hint may show in the picture: {e}"));
            }
        }
        h
    };
    let result = page(r, mouse, hint);
    hook::OVERLAY.store(0, Relaxed);
    unsafe {
        let _ = DestroyWindow(hint);
        let _ = SetCursorPos(old.x, old.y);
    }
    let (picture, end) = result?;
    Ok((ASK.get() != Ask::Cancel).then(|| (picture.finish(), end)))
}

fn page(r: RECT, mouse: POINT, hint: HWND) -> Result<(Stitch, End)> {
    // Above the lower part of the area, where the hint may be.
    let low = r.top + (r.bottom - r.top) * 6 / 10;
    let at = POINT { x: mouse.x.clamp(r.left + 1, r.right - 2), y: mouse.y.clamp(r.top + 1, low) };
    let mut rest = RECT::default();
    unsafe {
        let _ = SetForegroundWindow(GetAncestor(WindowFromPoint(at), GA_ROOT));
        hook::OVERLAY.store(hint.0 as isize, Relaxed);
        let _ = ShowWindow(hint, SW_SHOWNOACTIVATE);
        let _ = GetWindowRect(hint, &mut rest);
        let _ = SetCursorPos(rest.left + 60, rest.top + HINT_H / 2);
    }
    let rest = POINT { x: rest.left + 60, y: rest.top + HINT_H / 2 };
    wait(180);
    let mut s = Stitch::new(win::grab_screen(r, false)?);
    let (mut notches, mut per, mut last, mut misses, mut moved) = (1, 0.0f32, 0.0f32, 0, false);
    while ASK.get() == Ask::Go {
        if s.height() >= MAX_ROWS || s.height() * (r.right - r.left) as usize * 4 >= MAX_BYTES {
            return Ok((s, End::Full));
        }
        wheel(at, rest, notches);
        let expected = (per > 0.0).then_some((per * notches as f32).round() as usize);
        let now = settled(r, s.marks())?;
        if ASK.get() != Ask::Go {
            break; // this picture may be half way
        }
        let mut step = s.push(now, expected);
        if step == Step::Lost {
            // Something may still be loading. Look once more.
            wait(450);
            step = s.push(win::grab_screen(r, false)?, None);
        }
        // The page went too far, or someone turned the wheel. Come back until the pictures meet.
        for _ in 0..4 {
            if step != Step::Lost || ASK.get() != Ask::Go {
                break;
            }
            wheel(at, rest, -notches);
            step = s.push(settled(r, s.marks())?, None);
        }
        match step {
            Step::Moved(d) => {
                (misses, moved) = (0, true);
                // The last step of a page is short, and someone may touch the wheel: go by two steps.
                let one = d as f32 / notches as f32;
                (per, last) = (one.max(last), one);
                notches = ((s.reach() as f32 / per) as i32).clamp(1, 15);
                SIZE.set((s.width(), s.height()));
                unsafe {
                    let _ = InvalidateRect(Some(hint), Some(&RECT { left: 0, top: 0, right: SIZE_W, bottom: HINT_H }), false);
                }
            }
            Step::Still => {
                misses += 1;
                if misses == 2 {
                    return Ok((s, if moved { End::Done } else { End::Fixed }));
                }
                wait(300); // a page that loads more as it goes
            }
            Step::Lost => {
                log::write(&format!("long page: lost its place at {} px", s.height()));
                return Ok((s, End::Lost));
            }
        }
    }
    Ok((s, End::Done))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The largest size fits beside the keys. JAB_LOOK names a folder to keep the pictures in.
    #[test]
    fn size_and_keys_fit_in_the_bar() {
        for thai in [false, true] {
            jab_core::lang::show(thai);
            SIZE.set((3840, 29_999));
            unsafe {
                let dc = CreateCompatibleDC(None);
                let mut bits = std::ptr::null_mut();
                let bmp = CreateDIBSection(Some(dc), &win::dib_info(HINT_W, HINT_H), DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
                let old = SelectObject(dc, bmp.into());
                draw(dc);
                let _ = GdiFlush();
                let mut px = std::slice::from_raw_parts(bits as *const u8, (HINT_W * HINT_H * 4) as usize).to_vec();
                px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
                // Nothing touches the line between the two parts.
                for row in px.chunks_exact(HINT_W as usize * 4) {
                    assert!(row[(SIZE_W as usize - 6) * 4..SIZE_W as usize * 4].chunks(4).all(|p| p[0] == 0));
                }
                if let Some(k) = std::env::var_os("JAB_LOOK") {
                    let _ = Image { w: HINT_W as u32, h: HINT_H as u32, px }.save_png(&std::path::Path::new(&k).join(format!("scroll-{thai}.png")));
                }
                SelectObject(dc, old);
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(dc);
            }
        }
    }
}
