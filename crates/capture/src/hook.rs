//! Owns the shortcut keys, Print Screen first of all.
//!
//! A low-level keyboard hook sees a key before Windows hands it to whichever program registered it
//! as a hotkey, and the hook installed last is called first. Re-installing every few seconds puts
//! us back in front after another program adds a hook, and recovers if Windows drops ours.
//! The hook runs on its own thread, so slow work elsewhere can never delay typing.
use jab_core::{keys::{Key, ALT, COUNT, CTRL, SHIFT, WIN}, MSG_TRIGGER};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU16, AtomicU32, Ordering::Relaxed};
use windows::Win32::{
    Foundation::*,
    System::Threading::GetCurrentThreadId,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

static MAIN: AtomicIsize = AtomicIsize::new(0);
/// While the selection overlay is open it receives its keys from here, focused or not.
pub static OVERLAY: AtomicIsize = AtomicIsize::new(0);
/// A size is being typed in it, so it gets the digits too.
pub static TYPING: AtomicBool = AtomicBool::new(false);
/// Packed shortcuts in the order of `keys::ACTIONS`; 0 is none.
pub static KEYS: [AtomicU32; COUNT] = [const { AtomicU32::new(0) }; COUNT];
/// A window waiting to be told the next key, which then does nothing else.
static LEARN: AtomicIsize = AtomicIsize::new(0);
/// Posted to that window: a packed key, or 0 when Ctrl, Alt, Shift or Win went up or down.
pub const MSG_LEARN: u32 = WM_APP + 20;
/// The key we took and that is still down, so its repeats and its release are ours too.
static HELD: AtomicU16 = AtomicU16::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
/// A key number no keyboard has. Pressed while Alt or Win is down, it keeps their release from
/// opening a menu or Start.
const NOTHING: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

const REINSTALL_MS: u32 = 5_000;

/// The number on a key of the top row or the number pad.
pub fn digit(k: VIRTUAL_KEY) -> Option<u16> {
    [VK_0, VK_NUMPAD0].iter().find_map(|z| k.0.checked_sub(z.0).filter(|n| *n < 10))
}

fn down(k: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(k.0 as i32) < 0 }
}

pub fn mods() -> u8 {
    [(CTRL, down(VK_CONTROL)), (ALT, down(VK_MENU)), (SHIFT, down(VK_SHIFT)), (WIN, down(VK_LWIN) || down(VK_RWIN))].iter().filter(|m| m.1).map(|m| m.0).sum()
}
/// Send keys to this window until told `None`.
pub fn learn(to: Option<HWND>) {
    let to = to.map_or(0, |h| h.0 as isize);
    if LEARN.swap(to, Relaxed) != to && to != 0 {
        // First in line now, not at the next timer.
        unsafe {
            let _ = PostThreadMessageW(THREAD.load(Relaxed), WM_TIMER, WPARAM(0), LPARAM(0));
        }
    }
}
unsafe fn take(vk: VIRTUAL_KEY, mods: u8) {
    HELD.store(vk.0, Relaxed);
    if mods & (ALT | WIN) != 0 {
        let k = |flags| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: NOTHING, dwFlags: flags, ..Default::default() } } };
        SendInput(&[k(Default::default()), k(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
    }
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let vk = VIRTUAL_KEY((*(l.0 as *const KBDLLHOOKSTRUCT)).vkCode as u16);
        let press = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        // Before the overlay: the key that opened it may still be down, and may be one it uses.
        if vk.0 != 0 && HELD.load(Relaxed) == vk.0 {
            if !press {
                HELD.store(0, Relaxed);
            }
            return LRESULT(1);
        }
        let overlay = OVERLAY.load(Relaxed);
        let typed = TYPING.load(Relaxed) && (matches!(vk, VK_BACK | VK_TAB) || digit(vk).is_some());
        if overlay != 0 && (typed || matches!(vk, VK_ESCAPE | VK_RETURN | VK_V | VK_L | VK_C | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN)) {
            if press {
                let _ = PostMessageW(Some(HWND(overlay as _)), WM_KEYDOWN, WPARAM(vk.0 as usize), LPARAM(0));
            }
            return LRESULT(1);
        }
        let modifier = matches!(vk, VK_SHIFT | VK_CONTROL | VK_MENU | VK_LWIN | VK_RWIN) || (VK_LSHIFT.0..=VK_RMENU.0).contains(&vk.0);
        let learn = LEARN.load(Relaxed);
        if vk != NOTHING && !modifier {
            if press {
                let key = Key { vk: vk.0 as u8, mods: mods() };
                if learn != 0 {
                    take(vk, key.mods);
                    let _ = PostMessageW(Some(HWND(learn as _)), MSG_LEARN, WPARAM(key.pack() as usize), LPARAM(0));
                    return LRESULT(1);
                }
                // Only the exact combination, so Win+PrintScreen and the like stay with Windows.
                if let Some(n) = KEYS.iter().position(|k| k.load(Relaxed) == key.pack()) {
                    take(vk, key.mods);
                    let _ = PostMessageW(Some(HWND(MAIN.load(Relaxed) as _)), MSG_TRIGGER, WPARAM(crate::keys::ACTIONS[n] as usize), LPARAM(0));
                    return LRESULT(1);
                }
            }
        } else if modifier && learn != 0 {
            let _ = PostMessageW(Some(HWND(learn as _)), MSG_LEARN, WPARAM(0), LPARAM(0));
        }
    }
    CallNextHookEx(None, code, w, l)
}

pub fn start(main: HWND) {
    MAIN.store(main.0 as isize, Relaxed);
    std::thread::spawn(|| unsafe {
        THREAD.store(GetCurrentThreadId(), Relaxed);
        let install = || SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0);
        let mut hook = install();
        if let Err(e) = &hook {
            jab_core::log::write(&format!("keyboard hook failed: {e}"));
        }
        SetTimer(None, 0, REINSTALL_MS, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            if m.message == WM_TIMER {
                if let Ok(new) = install() {
                    if let Ok(old) = std::mem::replace(&mut hook, Ok(new)) {
                        let _ = UnhookWindowsHookEx(old);
                    }
                }
            }
        }
    });
}
