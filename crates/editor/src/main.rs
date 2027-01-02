#![windows_subsystem = "windows"]
//! Window, menus, dialogs and text entry of the editor. Closing the window ends the process.
mod app;
mod clip;
mod paint;
mod render;

use app::*;
use clip::{Goal, MSG_CLIP};
use render::{ink_on, Gfx, PAD};
use jab_core::{doc::*, image::Image, lang::{self, tr}, log, store, win, CLASS_CAPTURE, CLASS_EDITOR, COPYDATA_OPEN, MSG_TRIGGER};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::channel,
    time::Duration,
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::*, DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{
            Controls::*,
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::*,
            Shell::{Common::COMDLG_FILTERSPEC, *},
            WindowsAndMessaging::*,
        },
    },
};

const MSG_THUMB: u32 = WM_APP + 1;
const MSG_COMMIT: u32 = WM_APP + 2;
const MSG_FIT_EDIT: u32 = WM_APP + 3;
const MSG_OPEN: u32 = WM_APP + 4;
const TIMER_SAVE: usize = 1;
const TIMER_TOAST: usize = 2;
const TIMER_CLIP: usize = 3;
const EDIT_ID: usize = 77;

struct Typing {
    hwnd: HWND,
    font: HFONT,
    brush: HBRUSH,
    id: u32,
    before: Doc,
    new: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static TYPING: RefCell<Option<Typing>> = const { RefCell::new(None) };
    static PAPER: Cell<(COLORREF, COLORREF, HBRUSH)> = const { Cell::new((COLORREF(0), COLORREF(0), HBRUSH(std::ptr::null_mut()))) };
    static PENDING: RefCell<Vec<PathBuf>> = const { RefCell::new(vec![]) };
}

/// Run `f` on the app, then whatever it queued, then schedule a save and a repaint.
fn with<R>(h: HWND, f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let (out, later, dirty, toast) = APP.with(|a| {
        let mut g = a.try_borrow_mut().ok()?;
        let a = g.as_mut()?;
        let r = f(a);
        Some((r, std::mem::take(&mut a.later), a.dirty, a.toast.is_some()))
    })?;
    unsafe {
        if dirty {
            SetTimer(Some(h), TIMER_SAVE, 400, None);
        }
        if toast {
            SetTimer(Some(h), TIMER_TOAST, 300, None);
        }
        let _ = InvalidateRect(Some(h), None, false);
    }
    for l in later {
        perform(h, l);
    }
    Some(out)
}

fn bgr(rgb: u32) -> COLORREF {
    COLORREF((rgb & 0xFF) << 16 | (rgb & 0xFF00) | rgb >> 16)
}

fn shell_open(target: &Path, args: Option<&str>) {
    let (t, a) = (win::wide(target), args.map(win::wide));
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(t.as_ptr()), a.as_ref().map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr())), None, SW_SHOWNORMAL);
    }
}
fn show_in_folder(p: &Path) {
    shell_open(Path::new("explorer.exe"), Some(&format!("/select,\"{}\"", p.display())));
}

/// Popup menu at the mouse. Returns the chosen index.
fn menu(h: HWND, rows: &[(String, bool)]) -> Option<usize> {
    unsafe {
        let m = CreatePopupMenu().ok()?;
        for (n, (t, on)) in rows.iter().enumerate() {
            let t = win::wide(t);
            let _ = AppendMenuW(m, if *on { MF_CHECKED } else { MF_STRING }, n + 1, PCWSTR(t.as_ptr()));
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let n = TrackPopupMenu(m, TPM_RETURNCMD, p.x, p.y, None, h, None).0;
        let _ = DestroyMenu(m);
        (n > 0).then(|| n as usize - 1)
    }
}

fn perform(h: HWND, l: Later) {
    match l {
        Later::EditText { id, before, new } => start_typing(h, id, before, new),
        Later::SaveAs => save_as(h),
        Later::SizeMenu => {
            const P: [u32; 8] = [25, 33, 50, 75, 100, 125, 150, 200];
            let Some((now, (w, hgt))) = with(h, |a| (a.doc.scale, a.img.as_ref().map_or((0, 0), |i| (i.w, i.h)))) else { return };
            let crop = with(h, |a| a.doc.crop).flatten();
            let rows: Vec<_> = P
                .iter()
                .map(|&p| {
                    let (ow, oh) = Doc { crop, scale: p, ..Default::default() }.out_size(w, hgt);
                    (format!("{p}%   ({ow} × {oh})"), p == now)
                })
                .collect();
            if let Some(n) = menu(h, &rows) {
                with(h, |a| a.set_scale(P[n]));
            }
        }
        Later::DayMenu => {
            let Some((days, now)) = with(h, |a| (a.days(), a.day.clone())) else { return };
            let mut rows = vec![(tr("All days", "ทุกวัน").to_string(), now.is_none())];
            rows.extend(days.iter().take(60).map(|(d, n)| (format!("{}   ({n})", paint::nice_day(d)), now.as_ref() == Some(d))));
            if let Some(n) = menu(h, &rows) {
                with(h, |a| {
                    a.day = n.checked_sub(1).map(|n| days[n].0.clone());
                    a.scroll = 0.0;
                });
            }
        }
        Later::EntryMenu(n) => entry_menu(h, n),
        Later::Attach => {
            with(h, |a| {
                if let Some(c) = &mut a.clip {
                    c.attach(h);
                }
            });
            place_screen(h);
            unsafe {
                SetTimer(Some(h), TIMER_CLIP, 30, None);
            }
        }
        Later::CopyFile(p) => {
            let r = win::copy_file(&p);
            with(h, |a| match r {
                Ok(()) => a.say(tr("Video copied. Paste it into a chat or folder", "คัดลอกวิดีโอแล้ว วางในแชตหรือโฟลเดอร์ได้เลย")),
                Err(e) => {
                    log::write(&format!("copy file: {e}"));
                    a.say(tr("Not copied. Another program is using the clipboard, try again", "คัดลอกไม่ได้ มีโปรแกรมอื่นใช้คลิปบอร์ดอยู่ ลองอีกครั้ง"));
                }
            });
        }
        Later::Folder => {
            let p = with(h, |a| (a.path.clone(), a.root.clone()));
            match p {
                Some((Some(p), _)) => show_in_folder(&p),
                Some((None, root)) => {
                    let _ = std::fs::create_dir_all(&root);
                    shell_open(&root, None);
                }
                None => {}
            }
        }
        Later::Theme => dress(h),
        Later::NewCapture => unsafe {
            let class = win::wide(CLASS_CAPTURE);
            match FindWindowW(PCWSTR(class.as_ptr()), None) {
                Ok(c) => {
                    let _ = ShowWindow(h, SW_MINIMIZE);
                    let c = c.0 as isize;
                    // Give the window time to leave the screen first.
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(350));
                        let _ = PostMessageW(Some(HWND(c as _)), MSG_TRIGGER, WPARAM(1), LPARAM(0));
                    });
                }
                Err(_) => {
                    let ok = Command::new(win::sibling("jabjor.exe")).spawn().is_ok();
                    with(h, |a| a.say(&if ok { format!("{} {}", tr("Capture is running.", "เปิดตัวแคปแล้ว"), jab_core::keys::hint(&jab_core::settings::Settings::load())) } else { tr("jabjor.exe is missing from the program folder", "ไม่พบไฟล์ jabjor.exe ในโฟลเดอร์โปรแกรม").into() }));
                }
            }
        },
        Later::Title => {
            let name = with(h, |a| a.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned())).flatten();
            let t = win::wide(name.map_or(jab_core::TITLE.into(), |n| format!("{n} - {}", jab_core::TITLE)));
            unsafe {
                let _ = SetWindowTextW(h, PCWSTR(t.as_ptr()));
            }
        }
    }
}

/// Keep the playing video where the layout wants it.
fn place_screen(h: HWND) {
    with(h, |a| {
        if let (Some(r), Some(p)) = (a.screen(), a.clip.as_ref().and_then(|c| c.player.as_ref())) {
            p.place(r.x as i32, r.y as i32, r.w as i32, r.h as i32);
        }
    });
}

/// Title bar, border and menus in the same shade as the rest of the window.
fn dress(h: HWND) {
    let Some(dark) = with(h, |a| a.dark) else { return };
    win::menus(dark);
    let t = paint::theme(dark);
    let set = |what, v: u32| unsafe {
        let _ = DwmSetWindowAttribute(h, what, &v as *const _ as _, 4);
    };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
    set(DWMWA_CAPTION_COLOR, bgr(t.bar).0);
    set(DWMWA_TEXT_COLOR, bgr(t.muted).0);
    set(DWMWA_BORDER_COLOR, bgr(t.line).0);
}

fn entry_menu(h: HWND, n: usize) {
    let Some(Some(e)) = with(h, |a| a.shown().get(n).map(|e| (*e).clone())) else { return };
    let rows = [tr("Open", "เปิด"), tr("Show in folder", "แสดงในโฟลเดอร์"), tr("Move to Recycle Bin", "ย้ายไปถังขยะ")].map(|t| (t.to_string(), false));
    match menu(h, &rows) {
        Some(0) => {
            with(h, |a| a.open_entry(n));
        }
        Some(1) => show_in_folder(&e.path),
        Some(2) => {
            let open = with(h, |a| a.path.as_ref() == Some(&e.path)) == Some(true);
            if open {
                with(h, |a| a.close_picture());
            }
            // Double-null-terminated list: the picture and its edits.
            let mut from = win::wide(&e.path);
            let side = e.path.with_extension("json");
            if side.exists() {
                from.extend(win::wide(&side));
            }
            from.push(0);
            let mut op = SHFILEOPSTRUCTW {
                hwnd: h,
                wFunc: FO_DELETE,
                pFrom: PCWSTR(from.as_ptr()),
                fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION).0 as u16,
                ..Default::default()
            };
            let ok = unsafe { SHFileOperationW(&mut op) } == 0;
            with(h, |a| {
                a.refresh();
                a.say(if ok { tr("Moved to the Recycle Bin", "ย้ายไปถังขยะแล้ว") } else { tr("Could not move it. The file may be open elsewhere", "ย้ายไปถังขยะไม่ได้ ไฟล์อาจถูกเปิดอยู่") });
            });
        }
        _ => {}
    }
}

/// Ask where to save. Each kind is a name and a file ending; the first is the usual one.
/// The dialog keeps the ending in step with the chosen kind and asks before replacing a file.
fn ask_path(h: HWND, title: &str, kinds: [(&str, &str); 2], name: &str) -> Option<PathBuf> {
    let ask = || unsafe {
        let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL)?;
        let words = kinds.map(|(n, e)| (win::wide(n), win::wide(format!("*.{e}"))));
        d.SetFileTypes(&[0, 1].map(|n| COMDLG_FILTERSPEC { pszName: PCWSTR(words[n].0.as_ptr()), pszSpec: PCWSTR(words[n].1.as_ptr()) }))?;
        d.SetDefaultExtension(&HSTRING::from(kinds[0].1))?;
        d.SetTitle(&HSTRING::from(title))?;
        d.SetFileName(&HSTRING::from(format!("{name}.{}", kinds[0].1)))?;
        d.SetOptions(d.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT)?;
        d.Show(Some(h))?;
        let path = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let r = path.to_string();
        CoTaskMemFree(Some(path.0 as _));
        Ok::<_, Error>(PathBuf::from(r?))
    };
    match ask() {
        Ok(p) => Some(p),
        Err(e) => {
            if e.code() != HRESULT::from_win32(ERROR_CANCELLED.0) {
                log::write(&format!("save dialog: {e}"));
            }
            None
        }
    }
}

fn save_as(h: HWND) {
    if with(h, |a| a.clip.is_some()) == Some(true) {
        let stem = with(h, |a| a.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned())).flatten().unwrap_or_default();
        let kinds = [(tr("MP4 video", "วิดีโอ MP4"), "mp4"), (tr("GIF, moving picture without sound", "GIF ภาพเคลื่อนไหวไม่มีเสียง"), "gif")];
        let name = format!("{stem}-{}", tr("edited", "ตัดแล้ว"));
        if let Some(p) = ask_path(h, tr("Save video as", "บันทึกวิดีโอเป็น"), kinds, &name) {
            with(h, |a| a.write_video(Goal::Save, p));
        }
        return;
    }
    let Some(Some(out)) = with(h, |a| a.flattened()) else { return };
    let stem = with(h, |a| a.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned())).flatten().unwrap_or_default();
    let kinds = [(tr("PNG, sharpest", "PNG คมชัดที่สุด"), "png"), (tr("JPG, small file", "JPG ไฟล์เล็ก"), "jpg")];
    let Some(path) = ask_path(h, tr("Save picture as", "บันทึกภาพเป็น"), kinds, &stem) else { return };
    let jpg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"));
    let r = if jpg { out.save_jpg(&path, 92) } else { out.save_png(&path) };
    with(h, |a| match r {
        Ok(()) => a.say(tr("Saved", "บันทึกแล้ว")),
        Err(e) => {
            log::write(&format!("save as: {e}"));
            a.say(tr("Not saved. Try another folder", "บันทึกไม่ได้ ลองเลือกโฟลเดอร์อื่น"));
        }
    });
}

// ---- typing on the picture ---------------------------------------------------------------

fn start_typing(h: HWND, id: u32, before: Doc, new: bool) {
    finish_typing(h);
    let Some(Some((item, z))) = with(h, |a| {
        a.editing = Some(id);
        a.doc.get(id).cloned().map(|i| (i, a.scale()))
    }) else {
        return;
    };
    let callout = item.kind == Kind::Callout;
    let (paper, ink) = if callout { (item.color, ink_on(item.color)) } else { (if ink_on(item.color) == 0xFFFFFF { 0xFFFFFF } else { 0x111111 }, item.color) };
    unsafe {
        let align = if callout { ES_CENTER } else { ES_LEFT };
        let style = WS_CHILD | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | align) as u32);
        let style = if callout { style } else { style | WINDOW_STYLE(ES_AUTOHSCROLL as u32) };
        let text = win::wide(item.text.replace('\n', "\r\n"));
        let inst: Option<HINSTANCE> = GetModuleHandleW(None).ok().map(Into::into);
        let Ok(e) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), PCWSTR(text.as_ptr()), style, 0, 0, 10, 10, Some(h), Some(HMENU(EDIT_ID as _)), inst, None) else {
            return;
        };
        let font = CreateFontW(-((item.font * z).round() as i32).max(8), 0, 0, 0, 700, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, win::ui_face());
        let brush = CreateSolidBrush(bgr(paper));
        PAPER.set((bgr(paper), bgr(ink), brush));
        SendMessageW(e, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(0)));
        SendMessageW(e, EM_SETMARGINS, Some(WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize)), Some(LPARAM(0)));
        let end = text.len();
        SendMessageW(e, EM_SETSEL, Some(WPARAM(end)), Some(LPARAM(end as isize)));
        TYPING.with(|t| *t.borrow_mut() = Some(Typing { hwnd: e, font, brush, id, before, new }));
        fit_edit(h);
        let _ = ShowWindow(e, SW_SHOW);
        let _ = SetFocus(Some(e));
    }
}

fn edit_text(e: HWND) -> String {
    unsafe {
        let mut b = vec![0u16; GetWindowTextLengthW(e) as usize + 1];
        let n = GetWindowTextW(e, &mut b) as usize;
        String::from_utf16_lossy(&b[..n])
    }
}

/// Keep the entry box the size of its text.
fn fit_edit(h: HWND) {
    let Some((e, id)) = TYPING.with(|t| t.borrow().as_ref().map(|t| (t.hwnd, t.id))) else { return };
    let text = edit_text(e).replace("\r\n", "\n");
    // A trailing newline has no height in the layout, so measure it with a stand-in letter.
    let probe = format!("{text}M");
    let place = with(h, |a| {
        let (z, i) = (a.scale(), a.doc.get(id)?.clone());
        let r = i.rect();
        Some(if i.kind == Kind::Callout {
            let need = a.gfx.measure(&probe, i.font, true, (r.w - PAD * 2.0).max(i.font)).1;
            if need + PAD > r.h {
                a.doc.get_mut(id)?.b = pt(r.x + r.w, r.y + need + PAD);
                a.doc.get_mut(id)?.a = pt(r.x, r.y);
            }
            let hgt = r.h.max(need + PAD);
            let p = a.to_screen(pt(r.x + PAD, r.y + (hgt - need) / 2.0));
            (p, (r.w - PAD * 2.0) * z, need * z)
        } else {
            let (w, hgt) = a.gfx.measure(&probe, i.font, true, 100_000.0);
            (a.to_screen(i.a), (w + i.font) * z, hgt * z)
        })
    })
    .flatten();
    if let Some((p, w, hgt)) = place {
        unsafe {
            let _ = SetWindowPos(e, None, p.x as i32, p.y as i32, w.ceil() as i32, hgt.ceil() as i32 + 2, SWP_NOZORDER | SWP_NOACTIVATE);
            let _ = InvalidateRect(Some(e), None, true);
        }
    }
}

/// Returns true when there was something to finish.
fn finish_typing(h: HWND) -> bool {
    let Some(t) = TYPING.with(|t| t.borrow_mut().take()) else { return false };
    let text = edit_text(t.hwnd);
    unsafe {
        let _ = SetFocus(Some(h));
        let _ = DestroyWindow(t.hwnd);
        let _ = DeleteObject(t.font.into());
        let _ = DeleteObject(t.brush.into());
    }
    with(h, |a| a.text_done(t.id, text, t.before, t.new));
    true
}

// ---- window --------------------------------------------------------------------------------

fn held(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(k.0 as i32) < 0 }
}

fn on_key(h: HWND, k: VIRTUAL_KEY) {
    let (ctrl, shift) = (held(VK_CONTROL), held(VK_SHIFT));
    let act = |a| {
        with(h, |x| x.act(a));
    };
    let step = if shift { 10.0 } else { 1.0 };
    if ctrl {
        match k {
            VK_Z if shift => act(Act::Redo),
            VK_Z => act(Act::Undo),
            VK_Y => act(Act::Redo),
            VK_C => act(Act::Copy),
            VK_S => act(Act::SaveAs),
            VK_0 | VK_NUMPAD0 => act(Act::Fit),
            VK_1 | VK_NUMPAD1 => act(Act::Actual),
            VK_OEM_PLUS | VK_ADD => act(Act::ZoomIn),
            VK_OEM_MINUS | VK_SUBTRACT => act(Act::ZoomOut),
            _ => {}
        }
        return;
    }
    if with(h, |a| a.clip.is_some()) == Some(true) {
        let go = |f: &dyn Fn(&mut clip::Clip)| {
            with(h, |a| if let Some(c) = &mut a.clip { f(c) });
        };
        let second = |c: &clip::Clip| if shift { jab_media::SECOND / c.info.frame().max(1) } else { 1 };
        match k {
            VK_SPACE | VK_K => act(Act::Play),
            VK_LEFT => go(&|c| c.step(-second(c))),
            VK_RIGHT => go(&|c| c.step(second(c))),
            VK_HOME => go(&|c| c.go(0)),
            VK_END => go(&|c| c.go(c.info.len)),
            VK_I => go(&|c| c.mark(false)),
            VK_O => go(&|c| c.mark(true)),
            VK_F => act(Act::SaveFrame),
            VK_DELETE | VK_BACK | VK_X => act(Act::CutOut),
            VK_ESCAPE => {
                with(h, |a| a.escape());
            }
            VK_TAB => act(Act::Library),
            _ => {}
        }
        return;
    }
    match k {
        VK_I => act(Act::Pick),
        VK_DELETE | VK_BACK => act(Act::Delete),
        VK_ESCAPE => {
            with(h, |a| a.escape());
        }
        VK_RETURN if with(h, |a| a.tool == Tool::Crop) == Some(true) => act(Act::CropApply),
        VK_SPACE => {
            with(h, |a| a.space = true);
        }
        VK_LEFT => {
            with(h, |a| a.nudge(-step, 0.0));
        }
        VK_RIGHT => {
            with(h, |a| a.nudge(step, 0.0));
        }
        VK_UP => {
            with(h, |a| a.nudge(0.0, -step));
        }
        VK_DOWN => {
            with(h, |a| a.nudge(0.0, step));
        }
        VK_TAB => act(Act::Library),
        _ => {
            // Virtual keys, not characters, so the letters work with a Thai keyboard layout too.
            if let Some(t) = TOOLS.iter().find(|t| t.1 as u16 == k.0) {
                act(Act::Tool(t.2));
            }
        }
    }
}

fn point(l: LPARAM) -> Pt {
    pt((l.0 as i16) as f32, ((l.0 >> 16) as i16) as f32)
}

fn resize(h: HWND) {
    unsafe {
        let mut r = RECT::default();
        let _ = GetClientRect(h, &mut r);
        let dpi = GetDpiForWindow(h) as f32 / 96.0;
        with(h, |a| {
            a.size = (r.right.max(1) as f32, r.bottom.max(1) as f32);
            a.s = dpi;
            let size = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U { width: r.right.max(1) as u32, height: r.bottom.max(1) as u32 };
            if a.rt.as_ref().is_some_and(|t| t.Resize(&size).is_err()) {
                a.rt = None;
            }
        });
    }
    place_screen(h);
}

fn bring_forward(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
        // Windows may refuse focus to a background program; at least rise above the others.
        for z in [HWND_TOPMOST, HWND_NOTOPMOST] {
            let _ = SetWindowPos(h, Some(z), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

/// The pointer over a drawing that a press would take hold of: which way it resizes, or that it moves.
fn hold_cursor(a: &App, p: Pt) -> Option<PCWSTR> {
    let edge = match &a.drag {
        Drag::Edge { grip, .. } => Some(*grip),
        Drag::None if a.hold_at(p).is_none() => a.edge_at(p),
        _ => None,
    };
    if let Some(g) = edge {
        return Some(match g {
            Grip::A | Grip::B => IDC_SIZENWSE,
            Grip::C | Grip::D => IDC_SIZENESW,
            Grip::Ax | Grip::Bx => IDC_SIZEWE,
            _ => IDC_SIZENS,
        });
    }
    let (id, grip) = match &a.drag {
        Drag::Item { id, grip, .. } => (*id, *grip),
        Drag::None if a.canvas().has(p) => a.hold_at(p)?,
        _ => return None,
    };
    let i = a.doc.get(id)?;
    let falling = i.kind == Kind::Step || (i.b.x - i.a.x) * (i.b.y - i.a.y) >= 0.0;
    Some(match grip {
        _ if matches!(i.kind, Kind::Arrow | Kind::Line) => IDC_SIZEALL,
        Grip::Body | Grip::Tip => IDC_SIZEALL,
        Grip::A | Grip::B => if falling { IDC_SIZENWSE } else { IDC_SIZENESW },
        Grip::C | Grip::D => if falling { IDC_SIZENESW } else { IDC_SIZENWSE },
        Grip::Ax | Grip::Bx => IDC_SIZEWE,
        Grip::Ay | Grip::By => IDC_SIZENS,
    })
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let failed = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(|a| a.paint(h).is_err())));
            let _ = EndPaint(h, &ps);
            if failed == Some(true) {
                std::thread::sleep(Duration::from_millis(30));
                let _ = InvalidateRect(Some(h), None, false);
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE if w.0 != SIZE_MINIMIZED as usize => {
            resize(h);
            fit_edit(h);
        }
        WM_DPICHANGED => {
            let r = &*(l.0 as *const RECT);
            let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            resize(h);
        }
        WM_GETMINMAXINFO => {
            (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = {
                let k = GetDpiForWindow(h).max(96) as i32;
                POINT { x: 980 * k / 96, y: 660 * k / 96 }
            };
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN => {
            let p = point(l);
            // A click outside the text being typed only finishes it.
            let on_canvas = with(h, |a| a.canvas().has(p)) == Some(true);
            if finish_typing(h) && on_canvas {
                return LRESULT(0);
            }
            if m == WM_LBUTTONDBLCLK && with(h, |a| a.double_click(p)) == Some(true) {
                return LRESULT(0);
            }
            SetCapture(h);
            with(h, |a| a.press(p, m == WM_MBUTTONDOWN));
        }
        WM_MOUSEMOVE => {
            let p = point(l);
            let shift = held(VK_SHIFT);
            let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
            // Repaint only when something visible changed.
            let redraw = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(|a| a.motion(p, shift))));
            if redraw == Some(true) {
                let _ = InvalidateRect(Some(h), None, false);
            }
        }
        WM_MOUSELEAVE => {
            with(h, |a| {
                if matches!(a.drag, Drag::None) {
                    a.mouse = pt(-1.0, -1.0);
                }
            });
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            let (p, shift) = (point(l), held(VK_SHIFT));
            with(h, |a| {
                a.motion(p, shift);
                a.release();
            });
            let _ = ReleaseCapture();
        }
        WM_RBUTTONUP => {
            let p = point(l);
            with(h, |a| {
                if let Some((_, Act::Open(n))) = a.hot(p).map(|n| a.hots[n]) {
                    a.later.push(Later::EntryMenu(n));
                }
            });
        }
        WM_MOUSEWHEEL => {
            finish_typing(h);
            let mut p = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
            let _ = ScreenToClient(h, &mut p);
            let n = ((w.0 >> 16) as i16) as f32 / 120.0;
            with(h, |a| a.wheel(pt(p.x as f32, p.y as f32), n, held(VK_CONTROL), held(VK_SHIFT)));
        }
        WM_KEYDOWN => on_key(h, VIRTUAL_KEY(w.0 as u16)),
        WM_KEYUP if w.0 == VK_SPACE.0 as usize => {
            with(h, |a| a.space = false);
        }
        WM_KILLFOCUS => {
            with(h, |a| a.space = false);
        }
        WM_SETCURSOR if (l.0 & 0xFFFF) as u32 == HTCLIENT => {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let _ = ScreenToClient(h, &mut p);
            let p = pt(p.x as f32, p.y as f32);
            let c = APP.with(|a| {
                a.try_borrow().ok().and_then(|a| {
                    a.as_ref().map(|a| match a.tool {
                        _ if a.hot(p).is_some() => IDC_HAND,
                        _ if a.clip.is_some() => {
                            let over = a.film().grow(8.0 * a.s).has(p);
                            let ends = a.clip.as_ref().and_then(|c| c.sel).map(|e| [a.x_of(e.0), a.x_of(e.1)]);
                            if over && ends.is_some_and(|e| e.iter().any(|x| (x - p.x).abs() <= 7.0 * a.s)) {
                                IDC_SIZEWE
                            } else if over || a.screen().is_some_and(|r| r.has(p)) {
                                IDC_HAND
                            } else {
                                IDC_ARROW
                            }
                        }
                        _ if a.picking && a.canvas().has(p) => IDC_CROSS,
                        _ if a.space || matches!(a.drag, Drag::Pan { .. }) => IDC_SIZEALL,
                        _ if hold_cursor(a, p).is_some() => hold_cursor(a, p).unwrap_or(IDC_ARROW),
                        Tool::Select => IDC_ARROW,
                        Tool::Draw(Kind::Text) if a.canvas().has(p) => IDC_IBEAM,
                        _ if a.canvas().has(p) && a.img.is_some() => IDC_CROSS,
                        _ => IDC_ARROW,
                    })
                })
            });
            if let Ok(c) = LoadCursorW(None, c.unwrap_or(IDC_ARROW)) {
                SetCursor(Some(c));
            }
            return LRESULT(1);
        }
        WM_CTLCOLOREDIT => {
            let (paper, ink, brush) = PAPER.get();
            let dc = HDC(w.0 as _);
            SetTextColor(dc, ink);
            SetBkColor(dc, paper);
            return LRESULT(brush.0 as isize);
        }
        WM_COMMAND if w.0 & 0xFFFF == EDIT_ID => match (w.0 >> 16) as u32 {
            EN_KILLFOCUS => {
                let _ = PostMessageW(Some(h), MSG_COMMIT, WPARAM(l.0 as usize), LPARAM(0));
            }
            EN_CHANGE => {
                let _ = PostMessageW(Some(h), MSG_FIT_EDIT, WPARAM(0), LPARAM(0));
            }
            _ => {}
        },
        MSG_COMMIT => {
            // Ignore a late notice from an entry box that is already gone.
            if TYPING.with(|t| t.borrow().as_ref().is_some_and(|t| t.hwnd.0 as usize == w.0)) {
                finish_typing(h);
            }
        }
        MSG_FIT_EDIT => fit_edit(h),
        MSG_THUMB => {
            with(h, |a| a.take_thumbs());
        }
        MSG_CLIP => {
            with(h, |a| a.clip_news());
        }
        WM_TIMER if w.0 == TIMER_CLIP => {
            let moved = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(|a| a.clip.as_mut().map(|c| c.tick()))));
            match moved {
                Some(None) => {
                    let _ = KillTimer(Some(h), TIMER_CLIP);
                }
                Some(Some(true)) => {
                    let _ = InvalidateRect(Some(h), None, false);
                }
                _ => {}
            }
        }
        WM_TIMER if w.0 == TIMER_SAVE => {
            let _ = KillTimer(Some(h), TIMER_SAVE);
            with(h, |a| a.flush());
        }
        WM_TIMER if w.0 == TIMER_TOAST => {
            let done = with(h, |a| {
                a.toast.take_if(|t| t.1.elapsed() > Duration::from_millis(2200));
                a.toast.is_none()
            });
            if done == Some(true) {
                let _ = KillTimer(Some(h), TIMER_TOAST);
            }
        }
        WM_ACTIVATE if w.0 & 0xFFFF != 0 => {
            lang::reload();
            with(h, |a| a.refresh());
            return DefWindowProcW(h, m, w, l);
        }
        WM_COPYDATA => {
            let c = &*(l.0 as *const COPYDATASTRUCT);
            if c.dwData != COPYDATA_OPEN || c.lpData.is_null() {
                return LRESULT(0);
            }
            let s = std::slice::from_raw_parts(c.lpData as *const u16, c.cbData as usize / 2);
            let s = String::from_utf16_lossy(s);
            // Answer at once; the picture opens on the next turn of the loop.
            PENDING.with(|p| p.borrow_mut().push(s.trim_end_matches('\0').into()));
            let _ = PostMessageW(Some(h), MSG_OPEN, WPARAM(0), LPARAM(0));
            return LRESULT(1);
        }
        MSG_OPEN => {
            finish_typing(h);
            for p in PENDING.with(|p| std::mem::take(&mut *p.borrow_mut())) {
                if p.as_os_str().is_empty() {
                    with(h, |a| a.refresh());
                } else {
                    with(h, |a| {
                        (a.day, a.scroll) = (None, 0.0);
                        a.open(&p);
                    });
                }
            }
            bring_forward(h);
        }
        WM_DROPFILES => {
            let d = HDROP(w.0 as _);
            let mut b = [0u16; 1024];
            let n = DragQueryFileW(d, 0, Some(&mut b)) as usize;
            DragFinish(d);
            finish_typing(h);
            with(h, |a| a.open(Path::new(&String::from_utf16_lossy(&b[..n]))));
        }
        // Another program called off the shutdown.
        WM_ENDSESSION if w.0 == 0 => {}
        WM_CLOSE | WM_ENDSESSION => {
            if with(h, |a| a.clip.as_ref().is_some_and(|c| c.job.is_some())) == Some(true) {
                let t = win::wide(tr("The video is still being saved. Stop it and close?", "ยังบันทึกวิดีโออยู่ หยุดแล้วปิดเลยไหม?"));
                if m == WM_CLOSE && MessageBoxW(Some(h), PCWSTR(t.as_ptr()), w!("JabJor"), MB_YESNO | MB_ICONWARNING) != IDYES {
                    return LRESULT(0);
                }
                with(h, |a| {
                    a.act(Act::StopJob);
                    // Long enough for the half-written file to be cleared away.
                    if let Some(j) = a.clip.as_ref().and_then(|c| c.job.as_ref()) {
                        let _ = j.done.recv_timeout(Duration::from_secs(2));
                    }
                });
            }
            finish_typing(h);
            with(h, |a| a.flush());
            if m == WM_CLOSE {
                // Everything is on disk. Ending playback in order can take seconds on a busy PC, so do not wait for it.
                let _ = ShowWindow(h, SW_HIDE);
                let _ = TerminateProcess(GetCurrentProcess(), 0);
            }
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

fn thumb_worker(h: isize, ask: std::sync::mpsc::Receiver<PathBuf>, out: std::sync::mpsc::Sender<ThumbResult>) {
    let _ = jab_media::start();
    while let Ok(p) = ask.recv() {
        let video = app::is_video(&p);
        let found = if video {
            // A little way in: many recordings begin on an empty screen.
            jab_media::Frames::open(&p).and_then(|f| f.at(f.info.len / 10)).ok().map(|r| r.image())
        } else {
            Image::load_png(&p).ok()
        };
        let img = found.map(|i| {
            // Of a long page, only its top: all of it would be a thin line.
            let i = if i.h > i.w * 2 { i.crop(0, 0, i.w as i32, (i.w * 56 / 100) as i32).unwrap_or(i) } else { i };
            let z = (300.0 / i.w as f32).min(168.0 / i.h as f32).min(1.0);
            i.resize((i.w as f32 * z) as u32, (i.h as f32 * z) as u32)
        });
        if out.send((p, img)).is_err() {
            return;
        }
        unsafe {
            let _ = PostMessageW(Some(HWND(h as _)), MSG_THUMB, WPARAM(0), LPARAM(0));
        }
    }
}

fn export_only(from: &str, to: &str) -> std::result::Result<(), Box<dyn std::error::Error>> {
    if app::is_video(Path::new(from)) {
        jab_media::start()?;
        let len = jab_media::info(Path::new(from))?.len;
        clip::write(Path::new(from), Path::new(to), &clip::remembered(Path::new(from), len), len, &|_| true)?;
        return Ok(());
    }
    let img = Image::load_png(Path::new(from))?;
    Gfx::new()?.export(&img, &store::load_doc(Path::new(from)))?.save_png(Path::new(to))?;
    Ok(())
}

fn main() -> Result<()> {
    log::catch_panics();
    win::use_physical_pixels();
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let args: Vec<String> = std::env::args().skip(1).collect();
        if let [flag, from, to] = &args[..] {
            if flag == "--export" {
                let r = export_only(from, to);
                if let Err(e) = &r {
                    log::write(&format!("export: {e}"));
                }
                std::process::exit(r.is_err() as i32);
            }
        }
        let path = args.first().map(PathBuf::from);
        // One editor at a time, unless the existing one is stuck.
        if win::send_path_to_editor(path.as_deref().unwrap_or(Path::new(""))) {
            return Ok(());
        }
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_STANDARD_CLASSES });
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = win::wide(CLASS_EDITOR);
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc),
            hInstance: inst,
            hIcon: win::app_icon(48),
            hIconSm: win::app_icon(16),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        });
        let (ask, asked) = channel();
        let (done, got) = channel();
        let mut app = App::new(Gfx::new()?, ask, got);
        app.refresh();
        if path.is_none() {
            app.tool = Tool::Select;
        }
        APP.with(|a| *a.borrow_mut() = Some(app));

        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        let k = mi.rcWork;
        let (kw, kh) = (k.right - k.left, k.bottom - k.top);
        let (ww, wh) = ((kw * 86 / 100).max(960).min(kw), (kh * 88 / 100).max(640).min(kh));
        let name = win::wide(jab_core::TITLE);
        let h = CreateWindowExW(
            WS_EX_ACCEPTFILES, PCWSTR(class.as_ptr()), PCWSTR(name.as_ptr()), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            k.left + (kw - ww) / 2, k.top + (kh - wh) / 2, ww, wh, None, None, Some(inst), None,
        )?;
        dress(h);
        let raw = h.0 as isize;
        with(h, |a| a.window = raw);
        std::thread::spawn(move || thumb_worker(raw, asked, done));
        resize(h);
        if let Some(p) = path {
            with(h, |a| a.open(&p));
        }
        let _ = ShowWindow(h, SW_SHOW);
        bring_forward(h);

        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            if m.message == WM_KEYDOWN {
                let e = TYPING.with(|t| t.borrow().as_ref().map(|t| t.hwnd));
                if e == Some(m.hwnd) {
                    let k = VIRTUAL_KEY(m.wParam.0 as u16);
                    if k == VK_ESCAPE || (k == VK_RETURN && held(VK_CONTROL)) {
                        finish_typing(h);
                        continue;
                    }
                    if k == VK_A && held(VK_CONTROL) {
                        SendMessageW(m.hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                        continue;
                    }
                }
            }
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        // Edits are on disk by now. An editor that lingers without a window is exactly what
        // must not happen, so leave without waiting for libraries to unload.
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    Ok(())
}
