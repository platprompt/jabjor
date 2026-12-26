//! Owns the Print Screen key.
//!
//! A low-level keyboard hook sees a key before Windows hands it to whichever program registered it
//! as a hotkey, and the hook installed last is called first. Re-installing every few seconds puts
//! us back in front after another program adds a hook, and recovers if Windows drops ours.
//! The hook runs on its own thread, so slow work elsewhere can never delay typing.
use crate::Trigger;
use jab_core::MSG_TRIGGER;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use windows::Win32::{
    Foundation::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

static MAIN: AtomicIsize = AtomicIsize::new(0);
/// While the selection overlay is open it receives its keys from here, focused or not.
pub static OVERLAY: AtomicIsize = AtomicIsize::new(0);
pub static OWN_KEY: AtomicBool = AtomicBool::new(true);
static HELD: AtomicBool = AtomicBool::new(false);

const REINSTALL_MS: u32 = 5_000;

fn down(k: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(k.0 as i32) < 0 }
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let vk = VIRTUAL_KEY((*(l.0 as *const KBDLLHOOKSTRUCT)).vkCode as u16);
        let press = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let overlay = OVERLAY.load(Relaxed);
        if overlay != 0 && matches!(vk, VK_ESCAPE | VK_RETURN | VK_V | VK_L | VK_C | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) {
            if press {
                let _ = PostMessageW(Some(HWND(overlay as _)), WM_KEYDOWN, WPARAM(vk.0 as usize), LPARAM(0));
            }
            return LRESULT(1);
        }
        // Win+PrintScreen stays with Windows.
        if vk == VK_SNAPSHOT && OWN_KEY.load(Relaxed) && !down(VK_LWIN) && !down(VK_RWIN) {
            if !press {
                HELD.store(false, Relaxed);
            } else if !HELD.swap(true, Relaxed) {
                let t = if down(VK_SHIFT) && down(VK_CONTROL) {
                    Trigger::LongPage
                } else if down(VK_SHIFT) {
                    Trigger::Record
                } else if down(VK_CONTROL) {
                    Trigger::Monitor
                } else if down(VK_MENU) {
                    Trigger::ActiveWindow
                } else {
                    Trigger::Region
                };
                let _ = PostMessageW(Some(HWND(MAIN.load(Relaxed) as _)), MSG_TRIGGER, WPARAM(t as usize), LPARAM(0));
            }
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, w, l)
}

pub fn start(main: HWND) {
    MAIN.store(main.0 as isize, Relaxed);
    std::thread::spawn(|| unsafe {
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
