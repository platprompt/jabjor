//! Editor state: which picture is open, what is selected, and how input changes it.
//! Nothing here opens dialogs or child windows; those are queued in `later` and run by `main`.
use crate::{
    clip::{self, Clip, Goal, Hold},
    render::{Gfx, Patches, PAD},
};
use jab_core::{lang::{self, tr}, 
    doc::*,
    image::Image,
    log,
    settings::{app_dir, Settings},
    store::{self, Entry},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender},
    time::Instant,
};
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap, ID2D1HwndRenderTarget};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Select,
    Draw(Kind),
    Crop,
}
/// Name in English and Thai, shortcut letter, tool.
pub const TOOLS: [([&str; 2], char, Tool); 11] = [
    (["Select", "เลือก"], 'V', Tool::Select),
    (["Arrow", "ลูกศร"], 'A', Tool::Draw(Kind::Arrow)),
    (["Box", "กรอบ"], 'R', Tool::Draw(Kind::Rect)),
    (["Ellipse", "วงรี"], 'E', Tool::Draw(Kind::Ellipse)),
    (["Line", "เส้น"], 'L', Tool::Draw(Kind::Line)),
    (["Text", "ข้อความ"], 'T', Tool::Draw(Kind::Text)),
    (["Callout", "กล่องคำพูด"], 'C', Tool::Draw(Kind::Callout)),
    (["Step number", "เลขขั้นตอน"], 'N', Tool::Draw(Kind::Step)),
    (["Highlight", "ไฮไลต์"], 'H', Tool::Draw(Kind::Highlight)),
    (["Blur", "เบลอ"], 'B', Tool::Draw(Kind::Blur)),
    (["Crop", "ครอป"], 'X', Tool::Crop),
];
/// A thin line follows these in the tool rail.
pub const GROUPS: [usize; 4] = [0, 4, 7, 9];
pub const COLORS: [u32; 7] = [0xE5383B, 0xFF8A00, 0xFFC800, 0x16A34A, 0x1E88E5, 0x111111, 0xFFFFFF];
pub const MARKERS: [u32; 5] = [0xFFE94A, 0xA8F0B8, 0xA9DDFF, 0xFFC2D9, 0xFFD2A1];
pub const WIDTHS: [f32; 4] = [3.0, 5.0, 8.0, 14.0];
pub const BLURS: [f32; 3] = [10.0, 16.0, 28.0];
pub const FONTS: [f32; 5] = [16.0, 22.0, 30.0, 44.0, 64.0];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Tool(Tool),
    Color(u32),
    Width(f32),
    Font(f32),
    Undo,
    Redo,
    Copy,
    SaveAs,
    Delete,
    SizeMenu,
    ZoomIn,
    ZoomOut,
    Fit,
    Actual,
    CropApply,
    CropCancel,
    CropReset,
    DayMenu,
    Folder,
    NewCapture,
    Library,
    Theme,
    Language,
    Open(usize),
    /// Take a colour from the picture.
    Pick,
    Play,
    CutOut,
    KeepOnly,
    BringBack,
    SaveFrame,
    StopJob,
}

/// Work that opens a menu, dialog or child window and so must run outside the state borrow.
pub enum Later {
    EditText { id: u32, before: Doc, new: bool },
    SaveAs,
    SizeMenu,
    DayMenu,
    EntryMenu(usize),
    /// Set up playback for the video just opened.
    Attach,
    CopyFile(PathBuf),
    Folder,
    NewCapture,
    Title,
    Theme,
}

pub enum Drag {
    None,
    Pan { from: Pt, pan: Pt },
    Item { id: u32, grip: Grip, last: Pt, before: Doc },
    New { id: u32, start: Pt, before: Doc },
    CropNew(Pt),
    CropGrip(Grip),
    CropMove(Pt),
    /// The edge of the picture itself. Until it is let go, the picture stays where it was on screen.
    Edge { grip: Grip, from: Pt, start: Rc, now: Rc, origin: Pt, scale: f32 },
    /// On the timeline of a video.
    Time,
}

pub struct Thumb {
    pub img: Option<Image>,
    pub bmp: Option<ID2D1Bitmap>,
}
pub type ThumbResult = (PathBuf, Option<Image>);

pub struct App {
    pub gfx: Gfx,
    pub rt: Option<ID2D1HwndRenderTarget>,
    pub base: Option<ID2D1Bitmap>,
    pub patches: Patches,
    pub size: (f32, f32),
    pub dark: bool,
    pub library: bool,
    /// UI scale from the monitor's DPI.
    pub s: f32,

    pub path: Option<PathBuf>,
    pub img: Option<Image>,
    /// The video that is open, instead of a picture.
    pub clip: Option<Clip>,
    /// The next click takes a colour.
    pub picking: bool,
    /// The editor's window, for work done beside it to report to.
    pub window: isize,
    pub doc: Doc,
    pub hist: History,
    pub sel: Option<u32>,
    pub tool: Tool,
    /// Colour, width, font per kind.
    pub styles: HashMap<String, (u32, f32, f32)>,
    pub crop: (Pt, Pt),
    pub drag: Drag,
    pub fit: bool,
    /// Show all of a long picture instead of its width.
    pub whole: bool,
    pub zoom: f32,
    pub pan: Pt,
    pub mouse: Pt,
    pub space: bool,
    pub editing: Option<u32>,
    pub hots: Vec<(Rc, Act)>,
    pub toast: Option<(String, Instant)>,

    pub root: PathBuf,
    pub entries: Vec<Entry>,
    pub day: Option<String>,
    pub scroll: f32,
    pub thumbs: HashMap<PathBuf, Thumb>,
    pub asked: HashSet<PathBuf>,
    pub ask: Sender<PathBuf>,
    pub got: Receiver<ThumbResult>,

    pub dirty: bool,
    pub later: Vec<Later>,
}

pub const TOP: f32 = 52.0;
pub const LEFT: f32 = 56.0;
pub fn is_video(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["mp4", "mov", "m4v"].iter().any(|v| e.eq_ignore_ascii_case(v)))
}
/// How much room can be added to each side of a picture.
const ROOM: f32 = 4000.0;
pub const FOOT: f32 = 32.0;
/// Below a video: its controls and its film strip.
pub const TIME: f32 = 124.0;
/// Library column: its width, its heading, one picture, one picture with its label.
pub const SIDE: f32 = 196.0;
pub const HEAD: f32 = 44.0;
pub const THUMB_W: f32 = 164.0;
pub const THUMB_H: f32 = 92.0;
pub const ROW: f32 = 128.0;

fn saved_theme() -> Option<bool> {
    std::fs::read_to_string(app_dir().join("theme")).ok().map(|s| s.trim() == "dark")
}

fn default_style(k: Kind) -> (u32, f32, f32) {
    match k {
        Kind::Highlight => (MARKERS[0], 5.0, 22.0),
        Kind::Blur => (0, BLURS[1], 22.0),
        Kind::Text => (COLORS[0], 5.0, 30.0),
        Kind::Arrow => (COLORS[0], 8.0, 22.0),
        _ => (COLORS[0], 5.0, 22.0),
    }
}

impl App {
    pub fn new(gfx: Gfx, ask: Sender<PathBuf>, got: Receiver<ThumbResult>) -> App {
        let styles = std::fs::read_to_string(app_dir().join("editor.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        App {
            gfx, rt: None, base: None, patches: Patches::default(), size: (1.0, 1.0), s: 1.0,
            dark: saved_theme().unwrap_or_else(|| jab_core::win::windows_dark(false)), library: true,
            path: None, img: None, clip: None, picking: false, window: 0, doc: Doc::default(), hist: History::default(), sel: None,
            tool: Tool::Draw(Kind::Arrow), styles, crop: (pt(0.0, 0.0), pt(0.0, 0.0)), drag: Drag::None,
            fit: true, whole: false, zoom: 1.0, pan: pt(0.0, 0.0), mouse: pt(-1.0, -1.0), space: false, editing: None,
            hots: vec![], toast: None,
            root: store::root(&Settings::load()), entries: vec![], day: None, scroll: 0.0,
            thumbs: HashMap::new(), asked: HashSet::new(), ask, got,
            dirty: false, later: vec![],
        }
    }

    // ---- library -------------------------------------------------------------------------

    pub fn refresh(&mut self) {
        self.entries = store::list(&self.root);
    }
    pub fn shown(&self) -> Vec<&Entry> {
        self.entries.iter().filter(|e| self.day.as_ref().is_none_or(|d| *d == e.day)).collect()
    }
    /// Newest first, with the number of captures on each day.
    pub fn days(&self) -> Vec<(String, usize)> {
        let mut v: Vec<(String, usize)> = vec![];
        for e in &self.entries {
            match v.last_mut() {
                Some(l) if l.0 == e.day => l.1 += 1,
                _ => v.push((e.day.clone(), 1)),
            }
        }
        v
    }
    pub fn open_entry(&mut self, n: usize) {
        if let Some(path) = self.shown().get(n).map(|e| e.path.clone()) {
            self.open(&path);
        }
    }

    fn open_video(&mut self, path: &Path) {
        if self.clip.as_ref().is_some_and(|c| c.path == path) {
            return;
        }
        match Clip::open(path, path.starts_with(&self.root)) {
            Ok(c) => {
                self.close_picture();
                self.tool = Tool::Select;
                self.clip = Some(c);
                self.path = Some(path.to_owned());
                self.refresh();
                self.later.push(Later::Attach);
            }
            Err(e) => self.fail(tr("Could not open this video", "เปิดวิดีโอนี้ไม่ได้"), &e),
        }
    }

    pub fn open(&mut self, path: &Path) {
        self.flush();
        // A video being saved keeps its place until it is done.
        if self.clip.as_ref().is_some_and(|c| c.job.is_some()) {
            return self.say(tr("Still saving. Wait, or press Stop first", "ยังบันทึกวิดีโออยู่ รอให้เสร็จหรือกดหยุดก่อน"));
        }
        if is_video(path) {
            return self.open_video(path);
        }
        match Image::load_png(path) {
            Ok(img) => {
                // A picture from elsewhere is copied in, so edits never land beside someone's file.
                let path = if path.starts_with(&self.root) {
                    path.to_owned()
                } else {
                    match store::new_path(&self.root, "png").and_then(|p| img.save_png(&p).map(|_| p)) {
                        Ok(p) => p,
                        Err(e) => return self.fail(tr("Could not copy into the library", "คัดลอกเข้าคลังภาพไม่ได้"), &e),
                    }
                };
                self.clip = None;
                self.doc = store::load_doc(&path);
                self.img = Some(img);
                self.path = Some(path);
                self.base = None;
                self.patches = Patches::default();
                self.hist = History::default();
                self.sel = None;
                self.drag = Drag::None;
                self.fit_view();
                if self.tool == Tool::Crop {
                    self.tool = Tool::Select;
                }
                self.refresh();
                self.later.push(Later::Title);
            }
            Err(e) => self.fail(tr("Could not open this picture. It may be damaged or not a PNG", "เปิดภาพนี้ไม่ได้ ไฟล์อาจเสียหรือไม่ใช่ PNG"), &e),
        }
    }

    pub fn close_picture(&mut self) {
        self.dirty = false;
        (self.path, self.img, self.base, self.clip) = (None, None, None, None);
        self.picking = false;
        self.doc = Doc::default();
        self.sel = None;
        self.later.push(Later::Title);
    }

    fn fail(&mut self, msg: &str, e: &dyn std::fmt::Display) {
        log::write(&format!("{msg}: {e}"));
        self.say(msg);
    }
    pub fn say(&mut self, msg: &str) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    /// Edits are written on their own shortly after each change, and always before leaving a picture.
    pub fn flush(&mut self) {
        if std::mem::take(&mut self.dirty) {
            if let Some(p) = self.path.clone() {
                if let Err(e) = store::save_doc(&p, &self.doc) {
                    self.fail(tr("Edits not saved. Check the free space on the drive", "บันทึกการแก้ไขไม่ได้ เช็คพื้นที่ว่างของไดรฟ์"), &e);
                }
            }
        }
    }
    pub fn changed(&mut self, before: Doc) {
        if before != self.doc {
            self.hist.record(before);
            self.dirty = true;
        }
    }

    // ---- view ----------------------------------------------------------------------------

    fn side(&self) -> f32 {
        if self.library { SIDE * self.s } else { 0.0 }
    }
    pub fn canvas(&self) -> Rc {
        let s = self.s;
        Rc { x: LEFT * s, y: TOP * s, w: (self.size.0 - LEFT * s - self.side()).max(1.0), h: (self.size.1 - (TOP + FOOT) * s).max(1.0) }
    }
    /// Where a video plays: its place on screen, at most its real size.
    pub fn screen(&self) -> Option<Rc> {
        let i = &self.clip.as_ref()?.info;
        let (c, m) = (self.canvas(), 20.0 * self.s);
        let (w, h) = (c.w - m * 2.0, c.h - TIME * self.s - m * 1.5);
        let z = (w / i.w as f32).min(h / i.h as f32).clamp(0.01, 1.0);
        let (vw, vh) = ((i.w as f32 * z).round(), (i.h as f32 * z).round());
        Some(Rc { x: (c.x + (c.w - vw) / 2.0).round(), y: (c.y + m + (h - vh) / 2.0).round(), w: vw, h: vh })
    }
    /// The film strip under a video.
    pub fn film(&self) -> Rc {
        let (c, s) = (self.canvas(), self.s);
        Rc { x: c.x + 20.0 * s, y: c.y + c.h - 66.0 * s, w: (c.w - 40.0 * s).max(1.0), h: 48.0 * s }
    }
    fn time_at(&self, x: f32) -> i64 {
        let (f, len) = (self.film(), self.clip.as_ref().map_or(0, |c| c.info.len));
        ((x - f.x) as f64 / f.w as f64 * len as f64) as i64
    }
    pub fn x_of(&self, t: i64) -> f32 {
        let (f, len) = (self.film(), self.clip.as_ref().map_or(1, |c| c.info.len.max(1)));
        f.x + (t as f64 / len as f64) as f32 * f.w
    }
    /// The scrolling part of the library column.
    pub fn strip(&self) -> Rc {
        let (s, w) = (self.s, self.side());
        Rc { x: self.size.0 - w, y: (TOP + HEAD) * s, w, h: (self.size.1 - (TOP + HEAD + FOOT) * s).max(0.0) }
    }
    /// The picture as it was taken.
    pub fn full(&self) -> Rc {
        self.img.as_ref().map_or(Rc::default(), |i| Rc { x: 0.0, y: 0.0, w: i.w as f32, h: i.h as f32 })
    }
    /// Part of the picture on show. While cropping, all of it.
    pub fn view(&self) -> Rc {
        let kept = self.doc.crop.unwrap_or(self.full());
        match &self.drag {
            Drag::Edge { now, .. } => self.full().with(kept).with(*now),
            _ if self.tool == Tool::Crop => self.full().with(kept),
            _ => kept,
        }
    }
    /// Keep this part, or give the picture more room where it goes past it.
    fn keep(&mut self, r: Rc) {
        let (x, y) = (r.x.round(), r.y.round());
        let r = Rc { x, y, w: (r.x + r.w).round() - x, h: (r.y + r.h).round() - y };
        if r.w > 3.0 && r.h > 3.0 {
            let before = self.doc.clone();
            self.doc.crop = (r != self.full()).then_some(r);
            self.changed(before);
        }
    }
    /// The edge or corner of the picture at this place on screen: the line itself and a little outside it, so drawing can
    /// still start right at the edge.
    pub fn edge_at(&self, p: Pt) -> Option<Grip> {
        if self.tool == Tool::Crop || self.img.is_none() || self.clip.is_some() || self.picking || !self.canvas().has(p) {
            return None;
        }
        let (v, s) = (self.view(), self.s);
        let (a, b) = (self.to_screen(pt(v.x, v.y)), self.to_screen(pt(v.x + v.w, v.y + v.h)));
        // How far outside each side, in window pixels.
        let (l, t, r, d) = (a.x - p.x, a.y - p.y, p.x - b.x, p.y - b.y);
        let out = 14.0 * s;
        if l > out || t > out || r > out || d > out {
            return None;
        }
        // Along a side, its last bit belongs to the corner.
        let (near, end) = (|n: f32| n >= -2.0 * s, |n: f32| n >= -12.0 * s);
        if !(near(l) || near(t) || near(r) || near(d)) {
            return None;
        }
        Some(match (end(l), end(t), end(r), end(d)) {
            (true, true, ..) => Grip::A,
            (_, _, true, true) => Grip::B,
            (_, true, true, _) => Grip::C,
            (true, _, _, true) => Grip::D,
            (true, ..) => Grip::Ax,
            (_, true, ..) => Grip::Ay,
            (_, _, true, _) => Grip::Bx,
            _ => Grip::By,
        })
    }
    pub fn scale(&self) -> f32 {
        if let Drag::Edge { scale, .. } = self.drag {
            return scale;
        }
        if !self.fit {
            return self.zoom;
        }
        let (c, v, m) = (self.canvas(), self.view(), 48.0 * self.s);
        let wide = (c.w - m) / v.w.max(1.0);
        if self.long() { wide } else { wide.min((c.h - m) / v.h.max(1.0)) }.clamp(0.02, 1.0)
    }
    /// A long page is fitted by its width and read by scrolling.
    pub fn long(&self) -> bool {
        let v = self.view();
        self.fit && !self.whole && self.tool != Tool::Crop && v.h > v.w * 2.0 && v.h * 2.0 > self.canvas().h * 3.0
    }
    pub fn fit_view(&mut self) {
        (self.fit, self.whole, self.pan) = (true, false, pt(0.0, 0.0));
    }
    /// Keep a long page from being scrolled out of sight.
    fn hold_page(&mut self) {
        if self.long() {
            let spare = self.view().h * self.scale() + 48.0 * self.s - self.canvas().h;
            self.pan = pt(0.0, self.pan.y.clamp(-spare.max(0.0), 0.0));
        }
    }
    /// Screen position of the picture's own (0,0).
    pub fn origin(&self) -> Pt {
        if let Drag::Edge { origin, .. } = self.drag {
            return origin;
        }
        let (c, v, z) = (self.canvas().center(), self.view(), self.scale());
        let p = if self.long() {
            pt(0.0, self.pan.y + (v.h * z - self.canvas().h) / 2.0 + 24.0 * self.s)
        } else if self.fit {
            pt(0.0, 0.0)
        } else {
            self.pan
        };
        pt((c.x - v.w * z / 2.0 + p.x).round() - v.x * z, (c.y - v.h * z / 2.0 + p.y).round() - v.y * z)
    }
    pub fn to_img(&self, p: Pt) -> Pt {
        let (o, z) = (self.origin(), self.scale());
        pt((p.x - o.x) / z, (p.y - o.y) / z)
    }
    pub fn to_screen(&self, p: Pt) -> Pt {
        let (o, z) = (self.origin(), self.scale());
        pt(p.x * z + o.x, p.y * z + o.y)
    }
    pub fn set_zoom(&mut self, z: f32, about: Pt) {
        let at = self.to_img(about);
        if self.fit {
            self.pan = pt(0.0, 0.0);
        }
        (self.fit, self.zoom) = (false, z.clamp(0.05, 16.0));
        let now = self.to_screen(at);
        self.pan = pt(self.pan.x + about.x - now.x, self.pan.y + about.y - now.y);
    }

    // ---- styles --------------------------------------------------------------------------

    pub fn style(&self, k: Kind) -> (u32, f32, f32) {
        self.styles.get(&format!("{k:?}")).copied().unwrap_or(default_style(k))
    }
    /// The kind whose colour and size the property bar is showing.
    pub fn active_kind(&self) -> Option<Kind> {
        self.sel.and_then(|i| self.doc.get(i)).map(|i| i.kind).or(match self.tool {
            Tool::Draw(k) => Some(k),
            _ => None,
        })
    }
    pub fn active_style(&self) -> (u32, f32, f32) {
        match self.sel.and_then(|i| self.doc.get(i)) {
            Some(i) => (i.color, i.width, i.font),
            None => self.active_kind().map(|k| self.style(k)).unwrap_or_default(),
        }
    }
    fn restyle(&mut self, f: impl Fn(&mut (u32, f32, f32))) {
        let Some(k) = self.active_kind() else { return };
        let mut st = self.active_style();
        f(&mut st);
        self.styles.insert(format!("{k:?}"), st);
        if let Ok(j) = serde_json::to_string(&self.styles) {
            let _ = jab_core::image::write_atomic(&app_dir().join("editor.json"), j.as_bytes());
        }
        if let Some(id) = self.sel {
            let before = self.doc.clone();
            if let Some(i) = self.doc.get_mut(id) {
                (i.color, i.width, i.font) = st;
            }
            self.fit_text(id, false);
            self.changed(before);
        }
    }

    /// Make a text item's box match its text. `reset` also re-centres a new callout around it.
    pub fn fit_text(&mut self, id: u32, reset: bool) {
        let Some(i) = self.doc.get(id).cloned() else { return };
        let (a, b) = match i.kind {
            Kind::Text => {
                let (w, h) = self.gfx.measure(&i.text, i.font, true, 100_000.0);
                (i.a, pt(i.a.x + w, i.a.y + h))
            }
            Kind::Callout if reset => {
                let (w, _) = self.gfx.measure(&i.text, i.font, true, i.font * 16.0);
                let w = w.ceil() + 1.0;
                let (_, h) = self.gfx.measure(&i.text, i.font, true, w);
                let c = i.rect().center();
                let (w, h) = (w / 2.0 + PAD, h / 2.0 + PAD * 0.7);
                (pt(c.x - w, c.y - h), pt(c.x + w, c.y + h))
            }
            Kind::Callout => {
                let r = i.rect();
                let (_, h) = self.gfx.measure(&i.text, i.font, true, (r.w - PAD * 2.0).max(i.font));
                (pt(r.x, r.y), pt(r.x + r.w.max(i.font + PAD * 2.0), r.y + r.h.max(h + PAD)))
            }
            _ => return,
        };
        if let Some(i) = self.doc.get_mut(id) {
            (i.a, i.b) = (a, b);
        }
    }

    // ---- actions -------------------------------------------------------------------------

    pub fn set_tool(&mut self, t: Tool) {
        if self.img.is_none() {
            return;
        }
        self.sel = None;
        if t == Tool::Crop && self.tool != Tool::Crop {
            self.tool = t;
            let r = self.doc.crop.unwrap_or(self.view());
            self.crop = (pt(r.x, r.y), pt(r.x + r.w, r.y + r.h));
            self.fit_view();
        } else {
            self.tool = t;
        }
    }

    /// Colour of the picture under a point of the window.
    pub fn color_at(&self, p: Pt) -> Option<u32> {
        let (i, q) = (self.img.as_ref()?, self.to_img(p));
        if !self.canvas().has(p) {
            return None;
        }
        if self.view().has(q) && !self.full().has(q) {
            return Some(0xFFFFFF); // room added around the picture
        }
        if q.x < 0.0 || q.y < 0.0 || q.x >= i.w as f32 || q.y >= i.h as f32 {
            return None;
        }
        let at = (q.y as usize * i.w as usize + q.x as usize) * 4;
        Some((i.px[at + 2] as u32) << 16 | (i.px[at + 1] as u32) << 8 | i.px[at] as u32)
    }
    /// The colour goes to the pen in hand, and its code to the clipboard.
    fn pick(&mut self, p: Pt) {
        let Some(c) = self.color_at(p) else { return };
        self.picking = false;
        if self.active_kind().is_some_and(|k| k != Kind::Blur) {
            self.restyle(|s| s.0 = c);
        }
        let hex = format!("#{c:06X}");
        match jab_core::win::copy_text(&hex) {
            Ok(()) => self.say(&format!("{hex} {}", tr("copied", "คัดลอกแล้ว"))),
            Err(e) => self.fail(&format!("{hex} {}", tr("chosen, but not copied", "เลือกแล้ว แต่คัดลอกไม่ได้")), &e),
        }
    }

    /// What a button means while a video is open. False when it means the same as ever.
    fn act_video(&mut self, a: Act) -> bool {
        let root = self.root.clone();
        let window = self.window;
        let Some(c) = &mut self.clip else { return false };
        let mut whole = false;
        match a {
            Act::Play => c.play(!c.playing),
            Act::CutOut => whole = !c.cut_out(),
            Act::KeepOnly => whole = !c.keep_only(),
            Act::BringBack => c.bring_back(),
            Act::Undo => c.undo(),
            Act::Redo => c.redo(),
            Act::Delete => whole = c.sel.is_some() && !c.cut_out(),
            Act::StopJob => {
                if let Some(j) = &c.job {
                    j.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            Act::SaveFrame | Act::Copy | Act::SaveAs if c.job.is_some() => {}
            Act::SaveFrame => {
                c.play(false);
                let (from, at) = (c.path.clone(), c.at);
                c.job = Some(clip::job(window, Goal::Frame, move |_| {
                    let img = jab_media::Frames::open(&from).and_then(|f| f.at(at)).map_err(|e| e.to_string())?.image();
                    store::new_path(&root, "png").and_then(|p| img.save_png(&p)).map(|_| true).map_err(|e| e.to_string())
                }));
            }
            Act::Copy if c.cuts.is_empty() => self.later.push(Later::CopyFile(c.path.clone())),
            Act::Copy => {
                let dir = std::env::temp_dir().join("jabjor");
                let _ = std::fs::create_dir_all(&dir);
                // Copies of earlier days have been pasted long ago.
                for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                    let age = f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
                    if is_video(&f.path()) && age.is_some_and(|a| a.as_secs() > 86_400) {
                        let _ = std::fs::remove_file(f.path());
                    }
                }
                let to = dir.join(c.path.file_name().unwrap_or_default());
                self.write_video(Goal::Copy(to.clone()), to);
            }
            Act::SaveAs => self.later.push(Later::SaveAs),
            Act::Folder | Act::NewCapture | Act::DayMenu | Act::Library | Act::Theme | Act::Language | Act::Open(_) => return false,
            _ => {}
        }
        if whole {
            self.say(tr("Something has to be left of the video", "ต้องเหลือวิดีโอไว้บ้าง ตัดออกทั้งหมดไม่ได้"));
        }
        true
    }
    pub fn write_video(&mut self, goal: Goal, to: PathBuf) {
        let window = self.window;
        let Some(c) = &mut self.clip else { return };
        if clip::same_file(&c.path, &to) {
            return self.say(tr("Choose another name, so the original stays as it is", "ตั้งชื่ออื่น ไฟล์ต้นฉบับจะได้อยู่ครบ"));
        }
        c.play(false);
        let (from, cuts, len) = (c.path.clone(), c.cuts.clone(), c.info.len);
        c.job = Some(clip::job(window, goal, move |tell| clip::write(&from, &to, &cuts, len, tell)));
    }
    /// News from the player, the film strip or a job.
    pub fn clip_news(&mut self) {
        let Some(c) = &mut self.clip else { return };
        c.take_film();
        let Some(r) = c.job.as_ref().and_then(|j| j.done.try_recv().ok()) else { return };
        let Some(job) = c.job.take() else { return };
        match (r, job.goal) {
            (Ok(false), _) => self.say(tr("Stopped. Nothing was saved", "หยุดแล้ว ยังไม่ได้บันทึก")),
            (Ok(true), Goal::Frame) => {
                self.refresh();
                self.say(tr("Frame saved in the library", "บันทึกเฟรมนี้ในคลังแล้ว"));
            }
            (Ok(true), Goal::Save) => self.say(tr("Saved", "บันทึกแล้ว")),
            (Ok(true), Goal::Copy(p)) => self.later.push(Later::CopyFile(p)),
            (Err(e), _) => self.fail(tr("Not saved. Check the free space, or try another folder", "บันทึกไม่ได้ เช็คพื้นที่ว่าง หรือลองโฟลเดอร์อื่น"), &e),
        }
    }

    pub fn act(&mut self, a: Act) {
        if self.act_video(a) {
            return;
        }
        let mid = self.canvas().center();
        if a != Act::Pick {
            self.picking = false;
        }
        match a {
            Act::Pick => self.picking = self.img.is_some() && self.tool != Tool::Crop && !self.picking,
            Act::Play | Act::CutOut | Act::KeepOnly | Act::BringBack | Act::SaveFrame | Act::StopJob => {}
            Act::Tool(t) => self.set_tool(t),
            Act::Color(c) => self.restyle(|s| s.0 = c),
            Act::Width(w) => self.restyle(|s| s.1 = w),
            Act::Font(f) => self.restyle(|s| s.2 = f),
            Act::Undo | Act::Redo => {
                let done = if a == Act::Undo { self.hist.undo(&mut self.doc) } else { self.hist.redo(&mut self.doc) };
                self.dirty |= done;
                self.sel = self.sel.filter(|&i| self.doc.get(i).is_some());
            }
            Act::Copy => {
                if let Some(o) = self.flattened() {
                    let png = o.encode_png().ok();
                    match jab_core::win::copy_image(&o, png.as_deref()) {
                        Ok(()) => self.say(tr("Copied", "คัดลอกแล้ว วางได้เลย")),
                        Err(e) => self.fail(tr("Not copied. Another program is using the clipboard, try again", "คัดลอกไม่ได้ มีโปรแกรมอื่นใช้คลิปบอร์ดอยู่ ลองอีกครั้ง"), &e),
                    }
                }
            }
            Act::SaveAs if self.img.is_some() => self.later.push(Later::SaveAs),
            Act::SizeMenu if self.img.is_some() => self.later.push(Later::SizeMenu),
            Act::SaveAs | Act::SizeMenu => {}
            Act::Delete => {
                if let Some(id) = self.sel.take() {
                    let before = self.doc.clone();
                    self.doc.items.retain(|i| i.id != id);
                    self.changed(before);
                }
            }
            Act::ZoomIn => self.set_zoom(self.scale() * 1.25, mid),
            Act::ZoomOut => self.set_zoom(self.scale() / 1.25, mid),
            Act::Fit => {
                let whole = self.long();
                self.fit_view();
                self.whole = whole;
            }
            Act::Actual => {
                self.pan = pt(0.0, 0.0);
                (self.fit, self.zoom) = (false, 1.0);
            }
            Act::CropApply => {
                if self.img.is_none() {
                    return;
                }
                self.keep(Rc::of(self.crop.0, self.crop.1));
                self.set_tool(Tool::Select);
                self.fit_view();
            }
            Act::CropCancel => {
                self.set_tool(Tool::Select);
                self.fit_view();
            }
            Act::CropReset => {
                let v = self.full();
                self.crop = (pt(0.0, 0.0), pt(v.w, v.h));
            }
            Act::DayMenu => self.later.push(Later::DayMenu),
            Act::Folder => self.later.push(Later::Folder),
            Act::NewCapture => self.later.push(Later::NewCapture),
            Act::Library => self.library = !self.library,
            Act::Theme => {
                self.dark = !self.dark;
                let _ = std::fs::write(app_dir().join("theme"), if self.dark { "dark" } else { "light" });
                self.later.push(Later::Theme);
            }
            Act::Language => lang::choose(!lang::thai_on()),
            Act::Open(n) => self.open_entry(n),
        }
    }

    pub fn flattened(&mut self) -> Option<Image> {
        let r = self.gfx.export(self.img.as_ref()?, &self.doc);
        r.map_err(|e| self.fail(tr("Could not put the picture together", "รวมภาพไม่สำเร็จ"), &e)).ok()
    }

    pub fn set_scale(&mut self, percent: u32) {
        let before = self.doc.clone();
        self.doc.scale = percent;
        self.changed(before);
    }

    /// Finish typing. Empty new items disappear.
    pub fn text_done(&mut self, id: u32, text: String, before: Doc, new: bool) {
        self.editing = None;
        if let Some(i) = self.doc.get_mut(id) {
            i.text = text.replace("\r\n", "\n");
            if i.text.trim().is_empty() {
                self.doc.items.retain(|i| i.id != id);
                self.sel = None;
            } else {
                self.fit_text(id, new);
            }
        }
        self.changed(before);
    }

    // ---- mouse ---------------------------------------------------------------------------

    pub fn hot(&self, p: Pt) -> Option<usize> {
        self.hots.iter().rposition(|h| h.0.has(p))
    }

    /// Where an item can be pulled, in window pixels. Short sides get no grip of their own: the corners do.
    pub fn grips(&self, i: &Item) -> Vec<(Grip, Pt)> {
        let (r, z) = (i.rect(), self.scale());
        let room = |d: f32| d * z >= 44.0 * self.s;
        i.grips()
            .into_iter()
            .filter(|g| match g.0 {
                Grip::Ax | Grip::Bx => room(r.h),
                Grip::Ay | Grip::By => room(r.w),
                _ => true,
            })
            .map(|g| (g.0, self.to_screen(g.1)))
            .collect()
    }

    /// The drawing that a press here takes hold of, and by what. None: the press draws something new.
    pub fn hold_at(&self, p: Pt) -> Option<(u32, Grip)> {
        if self.tool == Tool::Crop || self.img.is_none() || self.clip.is_some() {
            return None;
        }
        let (q, z) = (self.to_img(p), self.scale());
        // Window pixels across. Lines are taken by their ends however flat they are.
        let across = |i: &Item| if matches!(i.kind, Kind::Arrow | Kind::Line) { f32::MAX } else { i.bounds().w.min(i.bounds().h) * z };
        let grip = |i: &Item| {
            let near = (across(i) / 3.0).clamp(4.0 * self.s, 9.0 * self.s);
            self.grips(i).into_iter().find(|g| (g.1.x - p.x).hypot(g.1.y - p.y) <= near).map(|g| (i.id, g.0))
        };
        let tol = 6.0 * self.s / z;
        if let Some(i) = self.sel.and_then(|i| self.doc.get(i)) {
            if let Some(g) = grip(i) {
                return Some(g);
            }
            if i.hit(q, tol) {
                return Some((i.id, Grip::Body));
            }
        }
        // Not selected: the pointer takes anything. A drawing tool takes only its own kind, so an arrow can still start
        // on a frame, and a filled area only by its edge, so another one can start inside it.
        let mine = |i: &&Item| match self.tool {
            Tool::Draw(k) if k != i.kind => false,
            Tool::Draw(Kind::Highlight | Kind::Blur) => !i.rect().grow(-tol).has(q),
            _ => true,
        };
        let i = self.doc.items.iter().rev().filter(mine).find(|i| i.hit(q, tol))?;
        grip(i).or(Some((i.id, Grip::Body)))
    }

    pub fn press(&mut self, p: Pt, pan: bool) {
        self.mouse = p;
        if !pan {
            if let Some(n) = self.hot(p) {
                return self.act(self.hots[n].1);
            }
        }
        if self.clip.is_some() {
            return self.press_video(p);
        }
        if !self.canvas().has(p) || self.img.is_none() {
            return;
        }
        if self.picking && !pan && !self.space {
            return self.pick(p);
        }
        let q = self.to_img(p);
        let tol = 6.0 * self.s / self.scale();
        if pan || self.space {
            return self.start_pan(p);
        }
        if self.tool == Tool::Crop {
            let (a, b) = self.crop;
            let corners = [(Grip::A, a), (Grip::B, b), (Grip::C, pt(b.x, a.y)), (Grip::D, pt(a.x, b.y))];
            let hit = corners.iter().find(|c| (c.1.x - q.x).hypot(c.1.y - q.y) <= tol * 2.0);
            let v = self.view();
            let r = Rc::of(a, b);
            self.drag = match hit {
                Some(c) => Drag::CropGrip(c.0),
                None if r.has(q) && (r.w < v.w || r.h < v.h) => Drag::CropMove(q),
                None => Drag::CropNew(q),
            };
            return;
        }
        // What is drawn already can be moved and resized without switching tools first.
        if let Some((id, grip)) = self.hold_at(p) {
            self.sel = Some(id);
            self.drag = Drag::Item { id, grip, last: q, before: self.doc.clone() };
            return;
        }
        if let Some(grip) = self.edge_at(p) {
            let start = self.view();
            self.sel = None;
            self.drag = Drag::Edge { grip, from: q, start, now: start, origin: self.origin(), scale: self.scale() };
            return;
        }
        let Tool::Draw(k) = self.tool else {
            self.sel = self.doc.pick_around(q, tol);
            return self.start_pan(p);
        };
        let (id, before, (color, width, font)) = (self.doc.next_id(), self.doc.clone(), self.style(k));
        self.doc.items.push(Item { id, kind: k, a: q, b: q, tip: q, color, width, font, text: String::new() });
        self.sel = Some(id);
        if k == Kind::Text {
            self.later.push(Later::EditText { id, before, new: true });
        } else {
            self.drag = Drag::New { id, start: q, before };
        }
    }

    fn press_video(&mut self, p: Pt) {
        let (f, t, s) = (self.film(), self.time_at(p.x), self.s);
        let ends = self.clip.as_ref().and_then(|c| c.sel).map(|e| (self.x_of(e.0), self.x_of(e.1)));
        let on_screen = self.screen().is_some_and(|r| r.has(p));
        let Some(c) = &mut self.clip else { return };
        if f.grow(8.0 * s).has(p) {
            c.play(false);
            let near = |x: f32| (x - p.x).abs() <= 7.0 * s;
            c.hold = Some(match ends {
                Some((a, _)) if near(a) => Hold::Start,
                Some((_, b)) if near(b) => Hold::End,
                _ => Hold::Press(t.clamp(0, c.info.len)),
            });
            if matches!(c.hold, Some(Hold::Press(_))) {
                c.go(t);
            }
            self.drag = Drag::Time;
        } else if on_screen {
            c.play(!c.playing);
        }
    }

    fn start_pan(&mut self, p: Pt) {
        if !self.fit || self.long() {
            self.drag = Drag::Pan { from: p, pan: self.pan };
        }
    }

    /// True when the window must be redrawn.
    pub fn motion(&mut self, p: Pt, shift: bool) -> bool {
        let (old, edge) = (self.hot(self.mouse), self.edge_at(self.mouse));
        self.mouse = p;
        let (q, t) = (self.to_img(p), self.time_at(p.x));
        let (full, snap) = (self.full(), 7.0 * self.s / self.scale());
        match &mut self.drag {
            Drag::None => return self.picking || old != self.hot(p) || edge != self.edge_at(p),
            Drag::Time => {
                let x = |t| self.x_of(t);
                // A shaky click is not a choice.
                let still = matches!(self.clip.as_ref().and_then(|c| c.hold), Some(Hold::Press(from)) if (x(from) - p.x).abs() < 4.0 * self.s);
                if let Some(c) = &mut self.clip {
                    if still {
                        c.sel = None;
                    } else {
                        c.drag(t);
                    }
                }
            }
            Drag::Pan { from, pan } => {
                self.pan = pt(pan.x + p.x - from.x, pan.y + p.y - from.y);
                self.hold_page();
            }
            Drag::Item { id, grip, last, .. } => {
                let (dx, dy) = (q.x - last.x, q.y - last.y);
                *last = q;
                let (id, grip) = (*id, *grip);
                if let Some(i) = self.doc.get_mut(id) {
                    let still = i.across(grip);
                    i.pull(grip, dx, dy);
                    if i.kind == Kind::Text && grip != Grip::Body {
                        // Letters do not grow quite evenly. Measured anew, the corner across stays where it was.
                        self.fit_text(id, false);
                        if let Some(i) = self.doc.get_mut(id) {
                            let now = i.across(grip);
                            i.shift(still.x - now.x, still.y - now.y);
                        }
                    }
                }
            }
            Drag::New { id, start, .. } => {
                let start = *start;
                if let Some(i) = self.doc.get_mut(*id) {
                    match i.kind {
                        Kind::Step => i.a = q,
                        // Press on the thing being pointed at, release where the words go.
                        Kind::Callout => {
                            let (w, h) = (i.font * 3.5, i.font * 1.1);
                            (i.a, i.b) = (pt(q.x - w, q.y - h), pt(q.x + w, q.y + h));
                        }
                        k => i.b = if shift { constrain(k, start, q) } else { q },
                    }
                }
            }
            Drag::Edge { grip, from, start: r, now, .. } => {
                let (dx, dy) = (q.x - from.x, q.y - from.y);
                // The edge the picture was taken with is easy to find again.
                let to = |n: f32, own: f32| if (n - own).abs() <= snap { own } else { n };
                let (mut a, mut b) = (pt(r.x, r.y), pt(r.x + r.w, r.y + r.h));
                if matches!(grip, Grip::A | Grip::D | Grip::Ax) {
                    a.x = to(a.x + dx, 0.0).min(b.x - 8.0).max(-ROOM);
                }
                if matches!(grip, Grip::A | Grip::C | Grip::Ay) {
                    a.y = to(a.y + dy, 0.0).min(b.y - 8.0).max(-ROOM);
                }
                if matches!(grip, Grip::B | Grip::C | Grip::Bx) {
                    b.x = to(b.x + dx, full.w).max(a.x + 8.0).min(full.w + ROOM);
                }
                if matches!(grip, Grip::B | Grip::D | Grip::By) {
                    b.y = to(b.y + dy, full.h).max(a.y + 8.0).min(full.h + ROOM);
                }
                // A click without moving changes nothing.
                *now = if dx == 0.0 && dy == 0.0 { *r } else { Rc::of(a, b) };
            }
            Drag::CropNew(s) => {
                let s = *s;
                self.crop = (self.inside(s), self.inside(q));
            }
            Drag::CropGrip(g) => {
                let g = *g;
                let q = self.inside(q);
                let (a, b) = &mut self.crop;
                match g {
                    Grip::A => *a = q,
                    Grip::B => *b = q,
                    Grip::C => (b.x, a.y) = (q.x, q.y),
                    _ => (a.x, b.y) = (q.x, q.y),
                }
            }
            Drag::CropMove(last) => {
                let (dx, dy) = (q.x - last.x, q.y - last.y);
                *last = q;
                let (r, v) = (Rc::of(self.crop.0, self.crop.1), self.view());
                let (x, y) = ((r.x + dx).clamp(v.x, (v.x + v.w - r.w).max(v.x)), (r.y + dy).clamp(v.y, (v.y + v.h - r.h).max(v.y)));
                self.crop = (pt(x, y), pt(x + r.w, y + r.h));
            }
        }
        true
    }
    fn inside(&self, p: Pt) -> Pt {
        let v = self.view();
        pt(p.x.clamp(v.x, v.x + v.w), p.y.clamp(v.y, v.y + v.h))
    }

    pub fn release(&mut self) {
        if let Some(c) = &mut self.clip {
            c.hold = None;
        }
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Item { id, grip, before, .. } => {
                // A box pulled too small for its words grows back around them.
                if grip != Grip::Body && self.doc.get(id).is_some_and(|i| i.kind == Kind::Callout) {
                    self.fit_text(id, false);
                }
                self.changed(before);
            }
            Drag::Edge { start, now, origin, .. } if now != start => {
                self.keep(now);
                if self.fit {
                    self.hold_page();
                } else {
                    // Zoomed in: what is on screen stays where it is.
                    let o = self.origin();
                    self.pan = pt(self.pan.x + origin.x - o.x, self.pan.y + origin.y - o.y);
                }
            }
            Drag::New { id, start, before } => {
                let Some(i) = self.doc.get_mut(id) else { return };
                if i.kind == Kind::Callout {
                    if i.a == i.b || i.rect().has(start) {
                        let (w, h) = (i.font * 3.5, i.font * 1.1);
                        let c = pt(start.x + w, start.y - h * 4.0);
                        (i.a, i.b) = (pt(c.x - w, c.y - h), pt(c.x + w, c.y + h));
                    }
                    self.later.push(Later::EditText { id, before, new: true });
                } else if i.is_trivial() {
                    // A click, not a drag: it means the drawing there, if there is one.
                    self.doc = before;
                    self.sel = self.doc.pick_around(start, 6.0 * self.s / self.scale());
                } else {
                    self.changed(before);
                }
            }
            _ => {}
        }
    }

    pub fn double_click(&mut self, p: Pt) -> bool {
        if self.hot(p).is_some() || !self.canvas().has(p) || self.tool == Tool::Crop {
            return false;
        }
        let Some(id) = self.doc.pick(self.to_img(p), 4.0) else { return false };
        if !self.doc.get(id).is_some_and(|i| matches!(i.kind, Kind::Text | Kind::Callout)) {
            return false;
        }
        self.sel = Some(id);
        self.later.push(Later::EditText { id, before: self.doc.clone(), new: false });
        true
    }

    pub fn wheel(&mut self, p: Pt, notches: f32, ctrl: bool, shift: bool) {
        if self.strip().has(p) {
            let max = (self.shown().len() as f32 * ROW * self.s - self.strip().h).max(0.0);
            self.scroll = (self.scroll - notches * ROW * self.s).clamp(0.0, max);
        } else if self.canvas().has(p) && self.img.is_some() {
            if ctrl {
                self.set_zoom(self.scale() * 1.2f32.powf(notches), p);
            } else if !self.fit || self.long() {
                let d = notches * 90.0 * self.s;
                if shift { self.pan.x += d } else { self.pan.y += d }
                self.hold_page();
            }
        }
    }

    pub fn nudge(&mut self, dx: f32, dy: f32) {
        if let Some(id) = self.sel {
            let before = self.doc.clone();
            if let Some(i) = self.doc.get_mut(id) {
                i.shift(dx, dy);
            }
            self.changed(before);
        }
    }

    pub fn escape(&mut self) {
        if let Some(c) = &mut self.clip {
            c.sel = None;
            return;
        }
        if std::mem::take(&mut self.picking) {
            return;
        }
        if matches!(self.drag, Drag::Edge { .. }) {
            self.drag = Drag::None;
            return;
        }
        if self.tool == Tool::Crop {
            self.act(Act::CropCancel);
        } else if self.sel.take().is_none() {
            self.tool = Tool::Select;
        }
    }

    /// Bring in finished thumbnails. True when something arrived.
    pub fn take_thumbs(&mut self) -> bool {
        let mut any = false;
        while let Ok((p, img)) = self.got.try_recv() {
            self.asked.remove(&p);
            if self.thumbs.len() > 300 {
                self.thumbs.clear();
            }
            self.thumbs.insert(p, Thumb { img, bmp: None });
            any = true;
        }
        any
    }
}

/// Shift: 45° steps for lines, equal sides for boxes.
fn constrain(k: Kind, a: Pt, b: Pt) -> Pt {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    if matches!(k, Kind::Arrow | Kind::Line) {
        let step = std::f32::consts::FRAC_PI_4;
        let ang = (dy.atan2(dx) / step).round() * step;
        let len = dx.hypot(dy);
        pt(a.x + ang.cos() * len, a.y + ang.sin() * len)
    } else {
        let m = dx.abs().max(dy.abs());
        pt(a.x + m.copysign(dx), a.y + m.copysign(dy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        std::env::set_var("JABJOR_HOME", std::env::temp_dir().join("jab-app-test"));
        let (ask, _r) = std::sync::mpsc::channel();
        let (_s, got) = std::sync::mpsc::channel();
        let mut a = App::new(Gfx::new().unwrap(), ask, got);
        a.styles.clear();
        a.size = (1300.0, 900.0);
        a.img = Some(Image::new(600, 400));
        a
    }
    fn drag(a: &mut App, from: Pt, to: Pt) {
        let (f, t) = (a.to_screen(from), a.to_screen(to));
        a.press(f, false);
        a.motion(t, false);
        a.release();
    }

    #[test]
    fn draw_move_undo_redo() {
        let mut a = app();
        a.set_tool(Tool::Draw(Kind::Rect));
        drag(&mut a, pt(50.0, 50.0), pt(150.0, 120.0));
        assert_eq!(a.doc.items.len(), 1);
        drag(&mut a, pt(50.0, 105.0), pt(70.0, 105.0));
        assert_eq!(a.doc.items.len(), 1, "dragging the selected frame moves it");
        assert!((a.doc.items[0].a.x - 70.0).abs() < 1.0);
        a.act(Act::Undo);
        assert!((a.doc.items[0].a.x - 50.0).abs() < 1.0);
        a.act(Act::Undo);
        assert!(a.doc.items.is_empty());
        a.act(Act::Redo);
        assert_eq!(a.doc.items.len(), 1);
    }

    #[test]
    fn a_frame_is_resized_with_its_own_tool_also_when_not_selected() {
        let mut a = app();
        a.set_tool(Tool::Draw(Kind::Rect));
        drag(&mut a, pt(100.0, 100.0), pt(300.0, 200.0));
        let at = |a: &App| { let r = a.doc.items[0].rect(); [r.x, r.y, r.x + r.w, r.y + r.h].map(|n| n.round() as i32) };
        for (from, to, want) in [
            (pt(300.0, 200.0), pt(340.0, 240.0), [100, 100, 340, 240]),
            (pt(340.0, 170.0), pt(320.0, 170.0), [100, 100, 320, 240]),
            (pt(210.0, 100.0), pt(210.0, 80.0), [100, 80, 320, 240]),
            (pt(140.0, 240.0), pt(150.0, 250.0), [110, 90, 330, 250]),
        ] {
            a.set_tool(Tool::Draw(Kind::Rect));
            assert_eq!(a.sel, None);
            drag(&mut a, from, to);
            assert_eq!((a.doc.items.len(), at(&a)), (1, want));
        }
        // Holding a corner a little beside it, without moving, changes nothing.
        let before = a.doc.clone();
        drag(&mut a, pt(333.0, 252.0), pt(333.0, 252.0));
        assert_eq!(a.doc, before);
        // Past the opposite side it turns over.
        drag(&mut a, pt(330.0, 170.0), pt(60.0, 170.0));
        assert_eq!(at(&a), [60, 90, 110, 250]);
    }

    #[test]
    fn every_kind_can_be_resized_and_moved() {
        for k in [Kind::Arrow, Kind::Line, Kind::Rect, Kind::Ellipse, Kind::Highlight, Kind::Blur, Kind::Step, Kind::Text, Kind::Callout] {
            let mut a = app();
            let (font, text) = (30.0, if matches!(k, Kind::Text | Kind::Callout) { "Check ตรวจ" } else { "" });
            a.doc.items.push(Item { id: 1, kind: k, a: pt(200.0, 150.0), b: pt(400.0, 260.0), tip: pt(100.0, 350.0), color: 0, width: 5.0, font, text: text.into() });
            a.fit_text(1, false);
            for tool in [Tool::Draw(k), Tool::Select] {
                let start = a.doc.clone();
                let i = start.items[0].clone();
                let knob = |g: Grip| i.grips().into_iter().find(|x| x.0 == g).unwrap().1;
                a.set_tool(tool);
                // The corners of round ones are beside them, and show once it is chosen.
                a.sel = matches!(k, Kind::Step | Kind::Ellipse).then_some(1);
                let b = knob(Grip::B);
                drag(&mut a, b, pt(b.x + 30.0, b.y + 20.0));
                let (was, now) = (i.bounds(), a.doc.items[0].bounds());
                assert_eq!(a.doc.items.len(), 1, "{k:?}: resizing draws nothing new");
                assert!(now.w > was.w + 10.0 && now.h > was.h + 3.0, "{k:?} {was:?} {now:?}");
                if k != Kind::Step {
                    assert!((now.x - was.x).abs() < 0.1 && (now.y - was.y).abs() < 0.1, "{k:?}: the corner across stays");
                }
                a.act(Act::Undo);
                assert_eq!(a.doc, start, "{k:?}: one step of undo");
                a.set_tool(tool);
                // The line of a hollow one, or the middle.
                let r = i.bounds();
                let hold = if matches!(k, Kind::Rect | Kind::Highlight | Kind::Blur) { pt(r.x + r.w * 0.25, r.y) } else if k == Kind::Ellipse { pt(r.x + r.w * 0.853, r.y + r.h * 0.146) } else { r.center() };
                drag(&mut a, hold, pt(hold.x + 25.0, hold.y + 15.0));
                let now = a.doc.items[0].bounds();
                assert!((now.x - r.x - 25.0).abs() < 0.5 && (now.y - r.y - 15.0).abs() < 0.5 && (now.w - r.w).abs() < 0.5, "{k:?} moves: {r:?} {now:?}");
                a.act(Act::Undo);
            }
        }
    }

    #[test]
    fn a_callout_pulled_too_small_keeps_its_words_inside() {
        let mut a = app();
        a.doc.items.push(Item { id: 1, kind: Kind::Callout, a: pt(200.0, 150.0), b: pt(400.0, 260.0), tip: pt(100.0, 350.0), color: 0, width: 5.0, font: 22.0, text: "Check the total first".into() });
        a.set_tool(Tool::Select);
        drag(&mut a, pt(400.0, 260.0), pt(205.0, 155.0));
        let r = a.doc.items[0].rect();
        let (w, h) = a.gfx.measure("Check the total first", 22.0, true, r.w - PAD * 2.0);
        assert!(r.w >= 22.0 && r.h >= h && w > 0.0, "{r:?}");
    }

    #[test]
    fn drawing_over_another_drawing_still_works() {
        let mut a = app();
        a.set_tool(Tool::Draw(Kind::Rect));
        drag(&mut a, pt(100.0, 100.0), pt(300.0, 200.0));
        drag(&mut a, pt(150.0, 130.0), pt(220.0, 180.0));
        assert_eq!(a.doc.items.len(), 2, "a frame inside a frame");
        a.set_tool(Tool::Draw(Kind::Arrow));
        drag(&mut a, pt(300.0, 170.0), pt(400.0, 300.0));
        assert_eq!(a.doc.items.len(), 3, "an arrow that starts on a frame");
        a.set_tool(Tool::Draw(Kind::Blur));
        drag(&mut a, pt(320.0, 40.0), pt(500.0, 140.0));
        a.set_tool(Tool::Draw(Kind::Blur));
        drag(&mut a, pt(380.0, 90.0), pt(560.0, 190.0));
        assert_eq!(a.doc.items.len(), 5, "a blur that starts inside another");
        // A click takes what is there, a frame also from its inside.
        let empty = pt(110.0, 190.0);
        drag(&mut a, empty, empty);
        assert_eq!((a.sel, a.doc.items.len()), (Some(1), 5));
    }

    #[test]
    fn a_click_with_a_shape_tool_leaves_nothing() {
        let mut a = app();
        a.set_tool(Tool::Draw(Kind::Arrow));
        drag(&mut a, pt(50.0, 50.0), pt(50.0, 50.0));
        assert!(a.doc.items.is_empty() && !a.hist.can_undo());
    }

    #[test]
    fn long_page_opens_at_its_top_and_scrolls_to_its_end() {
        let mut a = app();
        a.img = Some(Image::new(1200, 9000));
        let c = a.canvas();
        assert!((a.to_screen(pt(0.0, 0.0)).y - (c.y + 24.0)).abs() <= 1.0, "starts at the top");
        assert!(a.scale() > 0.5);
        for _ in 0..400 {
            a.wheel(c.center(), -1.0, false, false);
        }
        assert!((a.to_screen(pt(0.0, 9000.0)).y - (c.y + c.h - 24.0)).abs() <= 1.0, "ends at the bottom");
        a.act(Act::Fit);
        assert!(a.scale() < 0.2, "a second fit shows all of it");
    }
    #[test]
    fn zoom_keeps_the_point_under_the_mouse() {
        let mut a = app();
        let p = pt(500.0, 400.0);
        let before = a.to_img(p);
        a.wheel(p, 3.0, true, false);
        let after = a.to_img(p);
        assert!((before.x - after.x).abs() < 1.0 && (before.y - after.y).abs() < 1.0);
        assert!(a.scale() > 1.5);
    }

    #[test]
    fn crop_can_be_undone_and_reset() {
        let mut a = app();
        a.set_tool(Tool::Crop);
        drag(&mut a, pt(100.0, 100.0), pt(300.0, 200.0));
        a.act(Act::CropApply);
        let c = a.doc.crop.unwrap();
        assert!((c.w - 200.0).abs() <= 1.0 && (c.h - 100.0).abs() <= 1.0);
        a.set_tool(Tool::Crop);
        a.act(Act::CropReset);
        a.act(Act::CropApply);
        assert_eq!(a.doc.crop, None);
        a.act(Act::Undo);
        assert_eq!(a.doc.crop, Some(c));
    }

    #[test]
    fn the_edges_of_the_picture_cut_it_and_give_it_room() {
        let mut a = app();
        let full = a.full();
        // By how many picture pixels to move an edge, taken in the middle of it or at the corner.
        let pull = |a: &mut App, grip: Grip, dx: f32, dy: f32| {
            let v = a.view();
            let (x, y) = (
                match grip { Grip::A | Grip::D | Grip::Ax => v.x, Grip::Ay | Grip::By => v.x + v.w / 2.0, _ => v.x + v.w },
                match grip { Grip::A | Grip::C | Grip::Ay => v.y, Grip::Ax | Grip::Bx => v.y + v.h / 2.0, _ => v.y + v.h },
            );
            let p = a.to_screen(pt(x, y));
            assert_eq!(a.edge_at(p), Some(grip));
            let z = a.scale();
            a.press(p, false);
            a.motion(pt(p.x + dx * z, p.y + dy * z), false);
            assert!((a.scale() - z).abs() < 1e-6, "the picture holds still under the mouse");
            a.release();
            a.view()
        };
        let near = |r: Rc, x: f32, y: f32, w: f32, h: f32| (r.x - x).abs() <= 1.0 && (r.y - y).abs() <= 1.0 && (r.w - w).abs() <= 2.0 && (r.h - h).abs() <= 2.0;
        for tool in [Tool::Select, Tool::Draw(Kind::Arrow)] {
            a.set_tool(tool);
            for (grip, dx, dy, want) in [
                (Grip::Ax, 60.0, 500.0, (60.0, 0.0, full.w - 60.0, full.h)),
                (Grip::Ay, 500.0, 50.0, (60.0, 50.0, full.w - 60.0, full.h - 50.0)),
                (Grip::Bx, -70.0, 0.0, (60.0, 50.0, full.w - 130.0, full.h - 50.0)),
                (Grip::By, 0.0, -40.0, (60.0, 50.0, full.w - 130.0, full.h - 90.0)),
                (Grip::A, -120.0, -100.0, (-60.0, -50.0, full.w - 10.0, full.h + 10.0)),
                (Grip::B, 100.0, 90.0, (-60.0, -50.0, full.w + 90.0, full.h + 100.0)),
                (Grip::C, -90.0, 100.0, (-60.0, 50.0, full.w, full.h)),
            ] {
                let got = pull(&mut a, grip, dx, dy);
                assert!(near(got, want.0, want.1, want.2, want.3), "{tool:?} {grip:?}: {got:?}, expected {want:?}");
            }
            assert!(a.doc.items.is_empty(), "nothing is drawn by it");
            // Back near where it was taken, it is exactly the whole picture again.
            pull(&mut a, Grip::A, 62.0, -49.0);
            pull(&mut a, Grip::B, 61.0, -51.0);
            assert_eq!(a.doc.crop, None);
            a.act(Act::Undo);
            assert!(a.doc.crop.is_some());
            a.act(Act::Redo);
            // Never pulled inside out, and Esc lets go without a change.
            let v = pull(&mut a, Grip::Ax, 5000.0, 0.0);
            assert_eq!((v.w, v.h), (8.0, full.h));
            a.act(Act::Undo);
            let p = a.to_screen(pt(full.w, full.h / 2.0));
            a.press(p, false);
            a.motion(pt(p.x - 50.0, p.y), false);
            a.escape();
            a.release();
            assert_eq!(a.doc.crop, None);
            // A little inside the edge, a drawing starts as ever.
            assert_eq!(a.edge_at(pt(p.x - 8.0, p.y)), None);
        }
    }

    #[test]
    fn empty_text_is_dropped_without_an_undo_step() {
        let mut a = app();
        a.set_tool(Tool::Draw(Kind::Text));
        let p = a.to_screen(pt(100.0, 100.0));
        a.press(p, false);
        let Some(Later::EditText { id, before, new }) = a.later.pop() else { panic!("no text entry") };
        a.text_done(id, "  ".into(), before, new);
        assert!(a.doc.items.is_empty() && !a.hist.can_undo());
    }

    #[test]
    fn callout_box_wraps_its_text() {
        let mut a = app();
        a.set_tool(Tool::Draw(Kind::Callout));
        drag(&mut a, pt(100.0, 300.0), pt(300.0, 100.0));
        let Some(Later::EditText { id, before, new }) = a.later.pop() else { panic!("no text entry") };
        a.text_done(id, "กดปุ่มนี้เพื่อเริ่ม".into(), before, new);
        let i = a.doc.get(id).unwrap();
        let (w, h) = a.gfx.measure(&i.text, i.font, true, i.rect().w - PAD * 2.0);
        assert!(i.rect().w >= w + PAD * 2.0 - 1.0 && i.rect().h >= h);
        assert!((i.tip.x - 100.0).abs() < 1.0 && (i.tip.y - 300.0).abs() < 1.0);
    }

    #[test]
    fn a_colour_taken_from_the_picture_goes_to_the_pen() {
        let mut a = app();
        let at = (120 * 600 + 200) * 4;
        a.img.as_mut().unwrap().px[at..at + 3].copy_from_slice(&[0xE5, 0x88, 0x1E]);
        a.set_tool(Tool::Draw(Kind::Rect));
        a.act(Act::Pick);
        let p = a.to_screen(pt(200.5, 120.5));
        assert_eq!(a.color_at(p), Some(0x1E88E5));
        assert_eq!(a.color_at(pt(1.0, 1.0)), None);
        a.press(a.to_screen(pt(-5.0, 20.0)), false);
        assert!(a.picking, "a click beside the picture takes nothing");
        // Not pressed for real: that would replace what the user has on the clipboard.
        a.restyle(|s| s.0 = 0x1E88E5);
        assert_eq!(a.style(Kind::Rect).0, 0x1E88E5);
        a.escape();
        assert!(!a.picking && a.tool == Tool::Draw(Kind::Rect), "Esc only puts the dropper away");
    }

    #[test]
    fn restyling_the_selection_is_undoable_and_remembered() {
        let mut a = app();
        a.set_tool(Tool::Draw(Kind::Line));
        drag(&mut a, pt(50.0, 50.0), pt(200.0, 50.0));
        a.act(Act::Color(COLORS[4]));
        assert_eq!(a.doc.items[0].color, COLORS[4]);
        assert_eq!(a.style(Kind::Line).0, COLORS[4]);
        a.act(Act::Undo);
        assert_eq!(a.doc.items[0].color, COLORS[0]);
    }
}
