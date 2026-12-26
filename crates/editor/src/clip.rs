//! A video open in the editor: where playback is, what is chosen on the timeline and what is cut out.
//! Cuts are a list beside the file; the video itself is never changed.
use jab_core::{image::Image, log, win};
use jab_media::{after_cuts, is_cut, tidy, Frames, Info, Span, SECOND};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc::{channel, Receiver},
        Arc,
    },
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Media::MediaFoundation::*,
        System::Com::{CoCreateInstance, CLSCTX_ALL},
        UI::WindowsAndMessaging::*,
    },
};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;

pub const MSG_CLIP: u32 = WM_APP + 30;
/// Pictures along the timeline.
pub const FILM: usize = 18;

#[implement(IMFMediaEngineNotify)]
struct Listener {
    window: isize,
}
impl IMFMediaEngineNotify_Impl for Listener_Impl {
    fn EventNotify(&self, event: u32, _: usize, detail: u32) -> Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            log::write(&format!("video cannot be played: {detail:#x}"));
        }
        unsafe { PostMessageW(Some(HWND(self.window as _)), MSG_CLIP, WPARAM(event as usize), LPARAM(0)) }
    }
}

/// Plays into a child window of the editor. Mouse input passes through it.
pub struct Player {
    pub win: HWND,
    engine: IMFMediaEngine,
    /// Asked for while an earlier jump was still under way.
    next: Option<f64>,
}
unsafe extern "system" fn screen_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(h, m, w, l),
    }
}
impl Player {
    pub fn new(parent: HWND, path: &Path) -> Result<Player> {
        unsafe {
            let class = w!("jabjor.Screen");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(screen_proc), lpszClassName: class, ..Default::default() });
            let win = CreateWindowExW(WINDOW_EX_STYLE(0), class, None, WS_CHILD, 0, 0, 16, 16, Some(parent), None, None, None)?;
            let make = || -> Result<IMFMediaEngine> {
                let f: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_ALL)?;
                let mut a = None;
                MFCreateAttributes(&mut a, 3)?;
                let a = a.ok_or(Error::from(E_POINTER))?;
                let to: IMFMediaEngineNotify = Listener { window: parent.0 as isize }.into();
                a.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &to)?;
                a.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, win.0 as u64)?;
                a.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, 87)?; // B8G8R8A8
                let e = f.CreateInstance(0, &a)?;
                e.SetSource(&BSTR::from(path.to_string_lossy().as_ref()))?;
                Ok(e)
            };
            match make() {
                Ok(engine) => Ok(Player { win, engine, next: None }),
                Err(e) => {
                    let _ = DestroyWindow(win);
                    Err(e)
                }
            }
        }
    }
    pub fn place(&self, x: i32, y: i32, w: i32, h: i32) {
        unsafe {
            let _ = SetWindowPos(self.win, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            if let Ok(e) = self.engine.cast::<IMFMediaEngineEx>() {
                let _ = e.UpdateVideoStream(None, Some(&RECT { left: 0, top: 0, right: w, bottom: h }), None);
            }
        }
    }
    pub fn seek(&mut self, t: i64) {
        let t = t as f64 / SECOND as f64;
        unsafe {
            if self.engine.IsSeeking().as_bool() {
                self.next = Some(t);
            } else {
                let _ = self.engine.SetCurrentTime(t);
            }
        }
    }
    /// Carry out the last jump that had to wait.
    fn settle(&mut self) {
        if let Some(t) = self.next {
            if !unsafe { self.engine.IsSeeking() }.as_bool() {
                self.next = None;
                let _ = unsafe { self.engine.SetCurrentTime(t) };
            }
        }
    }
    fn now(&self) -> i64 {
        (unsafe { self.engine.GetCurrentTime() } * SECOND as f64) as i64
    }
    fn busy(&self) -> bool {
        self.next.is_some() || unsafe { self.engine.IsSeeking() }.as_bool()
    }
    fn run(&self, on: bool) {
        unsafe {
            let _ = if on { self.engine.Play() } else { self.engine.Pause() };
        }
    }
    fn ended(&self) -> bool {
        unsafe { self.engine.IsEnded() }.as_bool()
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        unsafe {
            let _ = self.engine.Shutdown();
            let _ = DestroyWindow(self.win);
        }
    }
}

/// What a finished job was for.
#[derive(Clone, PartialEq, Debug)]
pub enum Goal {
    Frame,
    Save,
    Copy(PathBuf),
}
pub struct Job {
    pub goal: Goal,
    share: Arc<AtomicU32>,
    pub stop: Arc<AtomicBool>,
    pub done: Receiver<std::result::Result<bool, String>>,
}
impl Job {
    pub fn percent(&self) -> u32 {
        self.share.load(Relaxed)
    }
}
/// Run `work` beside the window; it reports the share done and learns whether to go on.
pub fn job(window: isize, goal: Goal, work: impl FnOnce(&dyn Fn(f32) -> bool) -> std::result::Result<bool, String> + Send + 'static) -> Job {
    let (share, stop) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicBool::new(false)));
    let (tx, done) = channel();
    let (sh, st) = (share.clone(), stop.clone());
    std::thread::spawn(move || {
        let _ = jab_media::start();
        let post = || unsafe {
            let _ = PostMessageW(Some(HWND(window as _)), MSG_CLIP, WPARAM(0), LPARAM(0));
        };
        let r = work(&|x| {
            let p = (x * 100.0) as u32;
            if sh.swap(p, Relaxed) != p {
                post();
            }
            !st.load(Relaxed)
        });
        let _ = tx.send(r);
        post();
    });
    Job { goal, share, stop, done }
}

/// Write the video without its cuts. The file appears under its name only when complete.
pub fn write(from: &Path, to: &Path, cuts: &[Span], len: i64, tell: &dyn Fn(f32) -> bool) -> std::result::Result<bool, String> {
    let ext = to.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let part = to.with_extension(format!("part.{ext}"));
    let r = if ext == "gif" {
        // Long ones are made coarser, or they would be larger than the video.
        let (fps, width) = if after_cuts(cuts, len) <= 10 * SECOND { (15, 960) } else { (10, 720) };
        jab_media::gif(from, &part, cuts, fps, width, tell).map_err(|e| e.to_string())
    } else if cuts.is_empty() {
        std::fs::copy(from, &part).map(|_| true).map_err(|e| e.to_string())
    } else {
        jab_media::cut(from, &part, cuts, tell).map_err(|e| e.to_string())
    };
    let r = match r {
        Ok(true) => std::fs::rename(&part, to).map(|_| true).map_err(|e| e.to_string()),
        r => r,
    };
    if !matches!(r, Ok(true)) {
        let _ = std::fs::remove_file(&part);
    }
    r
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hold {
    /// Pressed here; dragging starts a new choice.
    Press(i64),
    Start,
    End,
}

pub struct Clip {
    pub path: PathBuf,
    pub info: Info,
    pub cuts: Vec<Span>,
    past: Vec<Vec<Span>>,
    future: Vec<Vec<Span>>,
    pub sel: Option<Span>,
    /// Where playback is.
    pub at: i64,
    pub playing: bool,
    pub player: Option<Player>,
    pub film: Vec<Option<Image>>,
    pub shown: Vec<Option<ID2D1Bitmap>>,
    film_from: Option<Receiver<(usize, Image)>>,
    pub job: Option<Job>,
    pub hold: Option<Hold>,
    /// Inside the library, where cuts are remembered beside the file.
    ours: bool,
}

/// Cuts kept beside a video of the library.
pub fn remembered(path: &Path, len: i64) -> Vec<Span> {
    let side = std::fs::read_to_string(path.with_extension("json")).ok();
    side.and_then(|s| serde_json::from_str::<Vec<Span>>(&s).ok()).map(|c| tidy(&c, len)).unwrap_or_default()
}

impl Clip {
    pub fn open(path: &Path, ours: bool) -> Result<Clip> {
        jab_media::start()?;
        let info = jab_media::info(path)?;
        let cuts = if ours { remembered(path, info.len) } else { vec![] };
        Ok(Clip {
            path: path.into(), info, cuts, past: vec![], future: vec![], sel: None, at: 0, playing: false, player: None,
            film: vec![None; FILM], shown: vec![None; FILM], film_from: None, job: None, hold: None, ours,
        })
    }
    /// Start playback and the little pictures. Kept apart so tests need no window.
    pub fn attach(&mut self, h: HWND) {
        self.player = Player::new(h, &self.path).inspect_err(|e| log::write(&format!("player: {e}"))).ok();
        let (tx, rx) = channel();
        self.film_from = Some(rx);
        let (p, len, raw) = (self.path.clone(), self.info.len, h.0 as isize);
        std::thread::spawn(move || {
            let _ = jab_media::start();
            let Ok(f) = Frames::open(&p) else { return };
            for n in 0..FILM {
                let Ok(r) = f.at(len * (n as i64 * 2 + 1) / (FILM as i64 * 2)) else { continue };
                let i = r.image();
                let i = i.resize((i.w * 96 / i.h.max(1)).max(1), 96);
                // The clip was closed: nobody is listening any more.
                if tx.send((n, i)).is_err() {
                    return;
                }
                unsafe {
                    let _ = PostMessageW(Some(HWND(raw as _)), MSG_CLIP, WPARAM(0), LPARAM(0));
                }
            }
        });
    }
    pub fn take_film(&mut self) {
        while let Some((n, i)) = self.film_from.as_ref().and_then(|r| r.try_recv().ok()) {
            self.film[n] = Some(i);
            self.shown[n] = None;
        }
    }

    // ---- time ----
    pub fn go(&mut self, t: i64) {
        self.at = t.clamp(0, self.last());
        let at = self.at;
        if let Some(p) = &mut self.player {
            p.seek(at);
        }
    }
    /// Start of the last picture.
    fn last(&self) -> i64 {
        (self.info.len - self.info.frame()).max(0)
    }
    pub fn step(&mut self, frames: i64) {
        self.play(false);
        let f = self.info.frame();
        self.go(((self.at + f / 2) / f + frames) * f);
    }
    pub fn play(&mut self, on: bool) {
        if on && (self.at >= self.last() || self.cuts.last().is_some_and(|c| c.1 >= self.info.len && self.at >= c.0)) {
            self.go(0);
        }
        self.playing = on;
        if let Some(p) = &self.player {
            p.run(on);
        }
    }
    /// Follow playback and jump over what is cut. True when something moved.
    pub fn tick(&mut self) -> bool {
        let Some(p) = &mut self.player else { return false };
        p.settle();
        if !self.playing || p.busy() {
            return false;
        }
        let t = p.now();
        if p.ended() {
            self.playing = false;
            self.at = self.last();
            return true;
        }
        if let Some(c) = self.cuts.iter().find(|c| t >= c.0 && t < c.1).copied() {
            if c.1 >= self.info.len {
                self.play(false);
                self.go(c.0);
            } else {
                self.go(c.1);
            }
            return true;
        }
        let moved = t != self.at;
        self.at = t;
        moved
    }
    /// Length once the cuts are gone.
    pub fn left(&self) -> i64 {
        after_cuts(&self.cuts, self.info.len)
    }
    pub fn here_is_cut(&self) -> bool {
        is_cut(&self.cuts, self.at)
    }

    // ---- editing ----
    fn change(&mut self, cuts: Vec<Span>) -> bool {
        let cuts = tidy(&cuts, self.info.len);
        if cuts == self.cuts || after_cuts(&cuts, self.info.len) < self.info.frame() {
            return false;
        }
        self.past.push(std::mem::replace(&mut self.cuts, cuts));
        self.future.clear();
        self.sel = None;
        self.keep();
        true
    }
    /// False when nothing would be left.
    pub fn cut_out(&mut self) -> bool {
        let Some(s) = self.sel else { return true };
        let mut c = self.cuts.clone();
        c.push(s);
        self.change(c)
    }
    pub fn keep_only(&mut self) -> bool {
        let Some(s) = self.sel else { return true };
        let mut c = self.cuts.clone();
        c.extend([(0, s.0), (s.1, self.info.len)]);
        let done = self.change(c);
        if done {
            self.go(s.0);
        }
        done
    }
    pub fn bring_back(&mut self) {
        let at = self.at;
        let c = self.cuts.iter().filter(|c| at < c.0 || at >= c.1).copied().collect();
        self.change(c);
    }
    pub fn undo(&mut self) {
        if let Some(c) = self.past.pop() {
            self.future.push(std::mem::replace(&mut self.cuts, c));
            self.keep();
        }
    }
    pub fn redo(&mut self) {
        if let Some(c) = self.future.pop() {
            self.past.push(std::mem::replace(&mut self.cuts, c));
            self.keep();
        }
    }
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
    fn keep(&self) {
        if !self.ours {
            return;
        }
        let side = self.path.with_extension("json");
        let r = if self.cuts.is_empty() {
            std::fs::remove_file(&side).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
        } else {
            jab_core::image::write_atomic(&side, serde_json::to_string(&self.cuts).unwrap_or_default().as_bytes())
        };
        if let Err(e) = r {
            log::write(&format!("cuts not remembered: {e}"));
        }
    }
    /// Move one end of the choice, or start a new one.
    pub fn drag(&mut self, t: i64) {
        let t = t.clamp(0, self.info.len);
        let f = self.info.frame();
        match self.hold {
            Some(Hold::Press(from)) => self.sel = Some((from.min(t), from.max(t))).filter(|s| s.1 - s.0 >= f),
            Some(Hold::Start) => self.sel = self.sel.map(|s| (t.min(s.1 - f).max(0), s.1)),
            Some(Hold::End) => self.sel = self.sel.map(|s| (s.0, t.max(s.0 + f).min(self.info.len))),
            None => return,
        }
        self.go(t);
    }
    /// Set the start or the end to where playback is.
    pub fn mark(&mut self, end: bool) {
        let (a, b) = self.sel.unwrap_or((0, self.info.len));
        let t = self.at;
        self.sel = Some(if end { (if a < t { a } else { 0 }, t) } else { (t, if b > t { b } else { self.info.len }) }).filter(|s| s.1 > s.0);
    }
}
impl Drop for Clip {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.stop.store(true, Relaxed);
        }
    }
}

/// 83.4 s -> 1:23.4
pub fn clock(t: i64) -> String {
    let d = (t.max(0) + SECOND / 20) / (SECOND / 10);
    let (m, s) = (d / 600, d % 600);
    format!("{m}:{:02}.{}", s / 10, s % 10)
}
/// Name for a copy that must never be the original.
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => win::wide(a) == win::wide(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn clip() -> Clip {
        Clip {
            path: "x.mp4".into(), info: Info { w: 640, h: 360, fps: (30, 1), len: 10 * SECOND, sound: true }, cuts: vec![], past: vec![],
            future: vec![], sel: None, at: 0, playing: false, player: None, film: vec![], shown: vec![], film_from: None, job: None,
            hold: None, ours: false,
        }
    }
    #[test]
    fn cut_keep_undo_and_bring_back() {
        let mut c = clip();
        c.sel = Some((2 * SECOND, 4 * SECOND));
        assert!(c.cut_out() && c.left() == 8 * SECOND && c.sel.is_none());
        c.sel = Some((SECOND, 6 * SECOND));
        assert!(c.keep_only());
        assert_eq!((c.left(), c.at), (3 * SECOND, SECOND));
        c.undo();
        assert_eq!(c.cuts, [(2 * SECOND, 4 * SECOND)]);
        c.redo();
        assert_eq!(c.left(), 3 * SECOND);
        c.undo();
        c.go(3 * SECOND);
        assert!(c.here_is_cut());
        c.bring_back();
        assert!(c.cuts.is_empty() && !c.here_is_cut());
        c.sel = Some((0, 10 * SECOND));
        assert!(!c.cut_out() && c.cuts.is_empty(), "the whole video cannot be cut away");
    }
    #[test]
    fn dragging_chooses_and_trims_the_choice() {
        let mut c = clip();
        c.hold = Some(Hold::Press(5 * SECOND));
        c.drag(3 * SECOND);
        assert_eq!(c.sel, Some((3 * SECOND, 5 * SECOND)));
        c.hold = Some(Hold::End);
        c.drag(20 * SECOND);
        assert_eq!(c.sel, Some((3 * SECOND, 10 * SECOND)));
        c.hold = Some(Hold::Start);
        c.drag(11 * SECOND);
        assert_eq!(c.sel.unwrap().1 - c.sel.unwrap().0, c.info.frame());
        assert!(c.at < c.info.len);
    }
    #[test]
    fn marks_and_clock() {
        let mut c = clip();
        c.go(4 * SECOND);
        c.mark(false);
        c.go(6 * SECOND);
        c.mark(true);
        assert_eq!(c.sel, Some((4 * SECOND, 6 * SECOND)));
        assert_eq!(clock(834 * SECOND / 10), "1:23.4");
    }
}
