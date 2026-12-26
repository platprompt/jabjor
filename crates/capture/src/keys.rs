//! The window where shortcuts are chosen: click one, press the new key, and it is saved.
use crate::{hook, Trigger};
use jab_core::{keys::{Key, Problem, COUNT}, lang::tr, settings::Settings, win, CLASS_KEYS};
use std::{cell::RefCell, sync::atomic::Ordering::Relaxed};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

/// In the order of `Keys::all`.
pub const ACTIONS: [Trigger; COUNT] = [Trigger::Region, Trigger::Monitor, Trigger::ActiveWindow, Trigger::LongPage, Trigger::Record, Trigger::Delayed];
pub fn action_name(n: usize) -> &'static str {
    match n {
        0 => tr("Capture area or window", "แคปพื้นที่หรือหน้าต่าง"),
        1 => tr("Capture full screen", "แคปเต็มจอ"),
        2 => tr("Capture the window in use", "แคปหน้าต่างที่ใช้อยู่"),
        3 => tr("Capture long page", "แคปหน้ายาว"),
        4 => tr("Record video / stop", "อัดวิดีโอ / หยุดอัด"),
        _ => tr("Capture after a countdown", "แคปหลังนับถอยหลัง"),
    }
}
/// The shortcut for a menu line, or nothing.
pub fn label(s: &Settings, t: Trigger) -> String {
    ACTIONS.iter().position(|a| *a == t).map(|n| s.keys.all()[n]).filter(|k| s.own_print_screen && k.is_set()).map_or(String::new(), |k| format!("\t{}", k.name()))
}

/// Windows' own hotkeys, beside the hook: they also work while an administrator window is in front,
/// where the hook sees nothing. The first of these ids is the spare key.
const SPARE: i32 = 1;
const FIRST: i32 = 10;
const SPARE_KEY: Key = Key { vk: b'S', mods: jab_core::keys::CTRL | jab_core::keys::ALT };

pub fn action_of(hotkey: usize) -> Trigger {
    hotkey.checked_sub(FIRST as usize).and_then(|n| ACTIONS.get(n)).copied().unwrap_or(Trigger::Region)
}
/// Put the shortcuts in the settings to use. Returns which of them another program has claimed too.
pub fn apply(main: HWND, s: &Settings) -> [bool; COUNT] {
    let keys = if s.own_print_screen { s.keys.all() } else { [Key::NONE; COUNT] };
    let mut claimed = [false; COUNT];
    unsafe {
        let _ = UnregisterHotKey(Some(main), SPARE);
        for n in 0..COUNT {
            let _ = UnregisterHotKey(Some(main), FIRST + n as i32);
        }
        let register = |id, k: Key| {
            use jab_core::keys::*;
            let m = [(CTRL, MOD_CONTROL), (ALT, MOD_ALT), (SHIFT, MOD_SHIFT), (WIN, MOD_WIN)].into_iter().filter(|m| k.mods & m.0 != 0).fold(MOD_NOREPEAT, |a, m| a | m.1);
            RegisterHotKey(Some(main), id, m, k.vk as u32)
        };
        for (n, k) in keys.into_iter().enumerate() {
            hook::KEYS[n].store(k.pack(), Relaxed);
            claimed[n] = k.is_set() && register(FIRST + n as i32, k).is_err();
        }
        if !keys.contains(&SPARE_KEY) {
            let _ = register(SPARE, SPARE_KEY);
        }
    }
    claimed
}

const W: i32 = 520;
const PAD: i32 = 22;
const TOP: i32 = 84;
const ROW: i32 = 54;
const FOOT: i32 = TOP + ROW * COUNT as i32 + 8;
const H: i32 = FOOT + 90;
const KEY_LEFT: i32 = W - PAD - 212;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Key(usize),
    On,
    Reset,
    Close,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Note {
    None,
    Saved,
    /// Saved, and this other action lost the key.
    Moved(usize),
    Removed,
    Reset,
    No(Problem),
}
struct Look {
    settings: Settings,
    claimed: [bool; COUNT],
    learning: Option<usize>,
    held: u8,
    note: Note,
    hover: Option<Hit>,
}
struct State {
    main: HWND,
    look: Look,
    hots: Vec<(RECT, Hit)>,
}
thread_local!(static STATE: RefCell<Option<State>> = const { RefCell::new(None) });

unsafe fn draw(dc: HDC, l: &Look) -> Vec<(RECT, Hit)> {
    let mut hots = vec![];
    let (font, small, bold, big) = (win::ui_font(14, false), win::ui_font(13, false), win::ui_font(14, true), win::ui_font(17, true));
    let over = |h: Hit| l.hover == Some(h);
    let on = l.settings.own_print_screen;
    win::fill(dc, RECT { left: 0, top: 0, right: W, bottom: H }, win::BLACK);
    win::text(dc, big, tr("Keyboard shortcuts", "ปุ่มลัด"), RECT { left: PAD, top: 14, right: W - 60, bottom: 46 }, win::WHITE, DT_LEFT);
    win::text(dc, small, tr("Click a key, then press the new one. It is saved at once.", "คลิกที่ปุ่ม แล้วกดปุ่มใหม่บนแป้นพิมพ์ บันทึกให้ทันที"), RECT { left: PAD, top: 44, right: W - PAD, bottom: 70 }, win::SOFT, DT_LEFT);
    let x = RECT { left: W - 48, top: 12, right: W - 14, bottom: 46 };
    if over(Hit::Close) {
        win::tile(dc, x, 8, win::RAISED);
    }
    win::text(dc, big, "×", x, win::WHITE, DT_CENTER);
    hots.push((x, Hit::Close));

    for (n, key) in l.settings.keys.all().into_iter().enumerate() {
        let y = TOP + ROW * n as i32;
        let learning = l.learning == Some(n);
        let shared = on && l.claimed[n] && !learning;
        let name = RECT { left: PAD, top: y, right: KEY_LEFT - 10, bottom: y + if shared { 28 } else { 46 } };
        win::text(dc, bold, action_name(n), name, if on { win::WHITE } else { win::SOFT }, DT_LEFT);
        if shared {
            win::text(dc, small, tr("Also used by another program", "มีโปรแกรมอื่นใช้ปุ่มนี้ด้วย"), RECT { left: PAD, top: y + 25, right: KEY_LEFT - 10, bottom: y + 46 }, win::SOFT, DT_LEFT);
        }
        let r = RECT { left: KEY_LEFT, top: y + 3, right: W - PAD, bottom: y + 43 };
        let (back, ink) = match () {
            _ if learning => (win::WHITE, win::BLACK),
            _ if over(Hit::Key(n)) => (0x3A3A3A, win::WHITE),
            _ => (win::RAISED, if on && key.is_set() { win::WHITE } else { win::SOFT }),
        };
        win::tile(dc, r, 9, back);
        let shown = |s: String| s.replace('+', " + ");
        let t = match () {
            _ if learning && l.held != 0 => shown(Key::mods_name(l.held)),
            _ if learning => tr("Press a key", "กดปุ่มที่ต้องการ").into(),
            _ if key.is_set() => shown(key.name()),
            _ => tr("Not set", "ยังไม่ได้ตั้ง").into(),
        };
        win::text(dc, if learning || key.is_set() { bold } else { font }, &t, r, ink, DT_CENTER | DT_END_ELLIPSIS);
        hots.push((r, Hit::Key(n)));
    }

    win::fill(dc, RECT { left: PAD, right: W - PAD, top: FOOT, bottom: FOOT + 1 }, win::RAISED);
    let keys = l.settings.keys.all();
    let note = match l.note {
        Note::No(Problem::Typing) => tr("That key is needed for typing. Add Ctrl, Alt or Win", "ปุ่มนี้ใช้พิมพ์อยู่ ให้กดคู่กับ Ctrl, Alt หรือ Win").into(),
        Note::No(Problem::Needed) => tr("Windows and other programs need that key. Try another", "ปุ่มนี้ Windows และโปรแกรมอื่นต้องใช้ ลองปุ่มอื่น").into(),
        _ if l.learning.is_some() => tr("Esc keeps the old key, Delete removes it", "Esc ใช้ปุ่มเดิม Delete เอาปุ่มออก").to_string(),
        Note::Saved => tr("Saved. Ready to use", "บันทึกแล้ว ใช้ได้เลย").into(),
        Note::Moved(from) => format!("{} {}", tr("Saved. No key now for:", "บันทึกแล้ว ตอนนี้ยังไม่มีปุ่ม:"), action_name(from)),
        Note::Removed => tr("Key removed", "เอาปุ่มออกแล้ว").into(),
        Note::Reset => tr("Back to the default keys", "กลับเป็นปุ่มเริ่มต้นแล้ว").into(),
        Note::None if !on => tr("Shortcuts are off", "ปิดปุ่มลัดอยู่").into(),
        Note::None if (0..COUNT).any(|n| l.claimed[n] && keys[n].is_set()) => tr("When another program uses the same key, jabjor gets it first", "ถ้าปุ่มซ้ำกับโปรแกรมอื่น jabjor จะได้ปุ่มก่อน").into(),
        Note::None => String::new(),
    };
    win::text(dc, small, &note, RECT { left: PAD, top: FOOT + 6, right: W - PAD, bottom: FOOT + 34 }, if l.note == Note::None && l.learning.is_none() { win::SOFT } else { win::WHITE }, DT_LEFT | DT_END_ELLIPSIS);

    let y = FOOT + 38;
    win::switch(dc, PAD, y + 8, on);
    win::text(dc, font, tr("Use shortcuts", "ใช้ปุ่มลัด"), RECT { left: PAD + 50, top: y, right: 260, bottom: y + 38 }, win::WHITE, DT_LEFT);
    hots.push((RECT { left: PAD - 6, top: y, right: 260, bottom: y + 38 }, Hit::On));
    let r = RECT { left: KEY_LEFT, top: y, right: W - PAD, bottom: y + 38 };
    win::tile(dc, r, 9, if over(Hit::Reset) { 0x3A3A3A } else { win::RAISED });
    win::text(dc, font, tr("Reset to defaults", "กลับเป็นปุ่มเริ่มต้น"), r, win::WHITE, DT_CENTER);
    hots.push((r, Hit::Reset));
    for f in [font, small, bold, big] {
        let _ = DeleteObject(f.into());
    }
    hots
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.borrow_mut().as_mut().map(f))
}
fn redraw(h: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(h), None, false);
    }
}
fn learn(h: HWND, n: Option<usize>) {
    with(|s| {
        s.look.learning = n;
        s.look.held = hook::mods();
        if n.is_some() {
            s.look.note = Note::None;
        }
    });
    hook::learn(n.map(|_| h));
    redraw(h);
}
/// Change the settings on disk as they are now, since the recorder and the menu write them too.
fn change(h: HWND, f: impl FnOnce(&mut Settings) -> Note) {
    with(|s| {
        let mut now = Settings::load();
        s.look.note = f(&mut now);
        now.save();
        s.look.claimed = apply(s.main, &now);
        s.look.settings = now;
    });
    redraw(h);
}
fn learned(h: HWND, k: Key) {
    let Some(n) = with(|s| s.look.learning).flatten() else { return };
    let bare = |vk: VIRTUAL_KEY| k == Key { vk: vk.0 as u8, mods: 0 };
    if bare(VK_ESCAPE) {
        return learn(h, None);
    }
    let key = if bare(VK_DELETE) || bare(VK_BACK) { Key::NONE } else { k };
    if let Some(p) = key.problem().filter(|_| key.is_set()) {
        with(|s| s.look.note = Note::No(p));
        return redraw(h);
    }
    learn(h, None);
    change(h, |s| {
        let lost = s.keys.set(n, key);
        if !key.is_set() {
            return Note::Removed;
        }
        s.own_print_screen = true;
        lost.map_or(Note::Saved, Note::Moved)
    });
}
fn act(h: HWND, hit: Hit) {
    match hit {
        Hit::Key(n) => learn(h, if with(|s| s.look.learning) == Some(Some(n)) { None } else { Some(n) }),
        Hit::On => {
            learn(h, None);
            change(h, |s| {
                s.own_print_screen = !s.own_print_screen;
                Note::None
            })
        }
        Hit::Reset => {
            learn(h, None);
            change(h, |s| {
                s.keys = Default::default();
                Note::Reset
            })
        }
        Hit::Close => unsafe {
            let _ = DestroyWindow(h);
        },
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let at = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
    let hit = |p: POINT| with(|s| s.hots.iter().find(|x| PtInRect(&x.0, p).as_bool()).map(|x| x.1)).flatten();
    match m {
        hook::MSG_LEARN if w.0 != 0 => learned(h, Key::unpack(w.0 as u32)),
        hook::MSG_LEARN => {
            with(|s| s.look.held = hook::mods());
            redraw(h);
        }
        WM_LBUTTONDOWN => match hit(at) {
            Some(x) => act(h, x),
            None => learn(h, None),
        },
        WM_MOUSEMOVE => {
            let over = hit(at);
            if with(|s| std::mem::replace(&mut s.look.hover, over) != over) == Some(true) {
                redraw(h);
            }
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
        }
        0x02A3 => {
            // WM_MOUSELEAVE
            with(|s| s.look.hover = None);
            redraw(h);
        }
        // Without a mouse: arrows move, Enter chooses.
        WM_KEYDOWN => match VIRTUAL_KEY(w.0 as u16) {
            VK_ESCAPE => act(h, Hit::Close),
            k @ (VK_UP | VK_DOWN | VK_TAB) => {
                with(|s| {
                    let n = s.hots.len();
                    let now = s.hots.iter().position(|x| Some(x.1) == s.look.hover);
                    let back = k == VK_UP || (k == VK_TAB && hook::mods() & jab_core::keys::SHIFT != 0);
                    let to = now.map_or(1, |i| if back { i + n - 1 } else { i + 1 } % n);
                    s.look.hover = s.hots.get(to).map(|x| x.1);
                });
                redraw(h);
            }
            VK_RETURN | VK_SPACE => {
                if let Some(x) = with(|s| s.look.hover).flatten() {
                    act(h, x);
                }
            }
            _ => {}
        },
        // Every key goes to the hook only while this window is the one in use.
        WM_ACTIVATE if w.0 as u16 == 0 => learn(h, None),
        WM_NCHITTEST => {
            let mut p = at;
            let _ = ScreenToClient(h, &mut p);
            return LRESULT(if p.y < TOP - 10 && hit(p).is_none() { HTCAPTION } else { HTCLIENT } as isize);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => win::paint(h, |dc| {
            with(|s| s.hots = draw(dc, &s.look));
        }),
        WM_DESTROY => {
            hook::learn(None);
            STATE.with(|s| s.borrow_mut().take());
        }
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

pub fn open(main: HWND) -> Result<()> {
    unsafe {
        let class = win::wide(CLASS_KEYS);
        let class = PCWSTR(class.as_ptr());
        let settings = Settings::load();
        let claimed = apply(main, &settings);
        if let Ok(h) = FindWindowW(class, None) {
            with(|s| (s.look.settings, s.look.claimed) = (settings, claimed));
            redraw(h);
            let _ = SetForegroundWindow(h);
            return Ok(());
        }
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW)?, hIcon: win::app_icon(32), ..Default::default() });
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let m = crate::overlay::monitor_at(p);
        let look = Look { settings, claimed, learning: None, held: 0, note: Note::None, hover: None };
        STATE.with(|s| *s.borrow_mut() = Some(State { main, look, hots: vec![] }));
        let title = win::wide(tr("jabjor keyboard shortcuts", "ปุ่มลัดของ jabjor"));
        let h = CreateWindowExW(WS_EX_APPWINDOW, class, PCWSTR(title.as_ptr()), WS_POPUP, (m.left + m.right - W) / 2, (m.top + m.bottom - H) / 2, W, H, None, None, None, None)?;
        win::round_window(h);
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Set JAB_LOOK to a folder to keep the pictures.
    #[test]
    fn every_control_can_be_clicked_and_every_text_fits() {
        let look = |f: fn(&mut Look)| {
            let mut l = Look { settings: Settings::default(), claimed: [true, false, false, false, false, false], learning: None, held: 0, note: Note::None, hover: None };
            f(&mut l);
            l
        };
        let looks = [
            look(|_| {}),
            look(|l| (l.learning, l.held) = (Some(1), 5)),
            look(|l| (l.learning, l.note) = (Some(5), Note::No(Problem::Typing))),
            look(|l| (l.note, l.settings.own_print_screen) = (Note::Moved(0), false)),
        ];
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &win::dib_info(W, H), DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            SelectObject(dc, bmp.into());
            for thai in [false, true] {
                jab_core::lang::show(thai);
                for (n, l) in looks.iter().enumerate() {
                    let hots = draw(dc, l);
                    assert_eq!(hots.len(), COUNT + 3);
                    for (i, a) in hots.iter().enumerate() {
                        assert!(a.0.left >= 0 && a.0.right <= W && a.0.bottom <= H);
                        for b in &hots[i + 1..] {
                            assert!(a.0.right <= b.0.left || b.0.right <= a.0.left || a.0.bottom <= b.0.top || b.0.bottom <= a.0.top, "{a:?} and {b:?}");
                        }
                    }
                    if let Some(dir) = std::env::var_os("JAB_LOOK") {
                        let _ = GdiFlush();
                        let mut i = jab_core::image::Image { w: W as u32, h: H as u32, px: std::slice::from_raw_parts(bits as *const u8, (W * H * 4) as usize).to_vec() };
                        i.px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
                        i.save_png(&std::path::Path::new(&dir).join(format!("keys{n}{}.png", if thai { "-th" } else { "" }))).unwrap();
                    }
                }
                let bold = win::ui_font(14, true);
                for n in 0..COUNT {
                    assert!(win::text_width(dc, bold, action_name(n)) <= KEY_LEFT - 10 - PAD, "{}", action_name(n));
                }
                assert!(win::text_width(dc, bold, "Ctrl + Alt + Shift + Win + PrintScreen") <= W - PAD - KEY_LEFT + 60);
            }
            jab_core::lang::show(false);
        }
    }
}
