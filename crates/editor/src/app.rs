//! Editor state: which picture is open, what is selected, and how input changes it.
//! Nothing here opens dialogs or child windows; those are queued in `later` and run by `main`.
use crate::render::{Gfx, Patches, PAD};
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
}

/// Work that opens a menu, dialog or child window and so must run outside the state borrow.
pub enum Later {
    EditText { id: u32, before: Doc, new: bool },
    SaveAs,
    SizeMenu,
    DayMenu,
    EntryMenu(usize),
    Launch(PathBuf),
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
pub const FOOT: f32 = 32.0;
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
            path: None, img: None, doc: Doc::default(), hist: History::default(), sel: None,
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
        let Some((path, video)) = self.shown().get(n).map(|e| (e.path.clone(), e.video)) else { return };
        if video {
            self.later.push(Later::Launch(path));
        } else {
            self.open(&path);
        }
    }

    pub fn open(&mut self, path: &Path) {
        self.flush();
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
        (self.path, self.img, self.base) = (None, None, None);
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
    /// The scrolling part of the library column.
    pub fn strip(&self) -> Rc {
        let (s, w) = (self.s, self.side());
        Rc { x: self.size.0 - w, y: (TOP + HEAD) * s, w, h: (self.size.1 - (TOP + HEAD + FOOT) * s).max(0.0) }
    }
    /// Part of the picture on show. While cropping, all of it.
    pub fn view(&self) -> Rc {
        let Some(i) = &self.img else { return Rc::default() };
        let full = Rc { x: 0.0, y: 0.0, w: i.w as f32, h: i.h as f32 };
        if self.tool == Tool::Crop { full } else { self.doc.crop.unwrap_or(full) }
    }
    pub fn scale(&self) -> f32 {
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
                let (_, h) = self.gfx.measure(&i.text, i.font, true, r.w - PAD * 2.0);
                (pt(r.x, r.y), pt(r.x + r.w, r.y + r.h.max(h + PAD)))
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

    pub fn act(&mut self, a: Act) {
        let mid = self.canvas().center();
        match a {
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
                let Some(img) = &self.img else { return };
                let r = Rc::of(self.crop.0, self.crop.1);
                let (x, y) = (r.x.round() as i32, r.y.round() as i32);
                let c = img.clip(x, y, (r.x + r.w).round() as i32 - x, (r.y + r.h).round() as i32 - y);
                let full = (0, 0, img.w, img.h);
                if let Some(c) = c.filter(|c| c.2 > 3 && c.3 > 3) {
                    let before = self.doc.clone();
                    self.doc.crop = (c != full).then_some(Rc { x: c.0 as f32, y: c.1 as f32, w: c.2 as f32, h: c.3 as f32 });
                    self.changed(before);
                }
                self.set_tool(Tool::Select);
                self.fit_view();
            }
            Act::CropCancel => {
                self.set_tool(Tool::Select);
                self.fit_view();
            }
            Act::CropReset => {
                let v = self.view();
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

    fn grip_at(&self, p: Pt) -> Option<Grip> {
        let i = self.doc.get(self.sel?)?;
        let near = |q: Pt| {
            let q = self.to_screen(q);
            (q.x - p.x).hypot(q.y - p.y) <= 9.0 * self.s
        };
        i.grips().into_iter().find(|g| near(g.1)).map(|g| g.0)
    }

    pub fn press(&mut self, p: Pt, pan: bool) {
        self.mouse = p;
        if !pan {
            if let Some(n) = self.hot(p) {
                return self.act(self.hots[n].1);
            }
        }
        if !self.canvas().has(p) || self.img.is_none() {
            return;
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
        if let (Some(id), Some(grip)) = (self.sel, self.grip_at(p)) {
            self.drag = Drag::Item { id, grip, last: q, before: self.doc.clone() };
            return;
        }
        // The selected item can be moved without switching tools first.
        let on_selected = self.sel.and_then(|i| self.doc.get(i)).filter(|i| i.hit(q, tol)).map(|i| i.id);
        let k = match self.tool {
            Tool::Draw(k) if on_selected.is_none() => k,
            _ => {
                self.sel = on_selected.or_else(|| self.doc.pick(q, tol));
                match self.sel {
                    Some(id) => self.drag = Drag::Item { id, grip: Grip::Body, last: q, before: self.doc.clone() },
                    None => self.start_pan(p),
                }
                return;
            }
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

    fn start_pan(&mut self, p: Pt) {
        if !self.fit || self.long() {
            self.drag = Drag::Pan { from: p, pan: self.pan };
        }
    }

    /// True when the window must be redrawn.
    pub fn motion(&mut self, p: Pt, shift: bool) -> bool {
        let old = self.hot(self.mouse);
        self.mouse = p;
        let q = self.to_img(p);
        match &mut self.drag {
            Drag::None => return old != self.hot(p),
            Drag::Pan { from, pan } => {
                self.pan = pt(pan.x + p.x - from.x, pan.y + p.y - from.y);
                self.hold_page();
            }
            Drag::Item { id, grip, last, .. } => {
                let (dx, dy) = (q.x - last.x, q.y - last.y);
                *last = q;
                if let Some(i) = self.doc.get_mut(*id) {
                    if *grip == Grip::Body { i.shift(dx, dy) } else { i.drag(*grip, q) }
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
                let (x, y) = ((r.x + dx).clamp(0.0, v.w - r.w), (r.y + dy).clamp(0.0, v.h - r.h));
                self.crop = (pt(x, y), pt(x + r.w, y + r.h));
            }
        }
        true
    }
    fn inside(&self, p: Pt) -> Pt {
        let v = self.view();
        pt(p.x.clamp(0.0, v.w), p.y.clamp(0.0, v.h))
    }

    pub fn release(&mut self) {
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Item { before, .. } => self.changed(before),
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
                    self.doc = before;
                    self.sel = None;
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
        drag(&mut a, pt(50.0, 80.0), pt(70.0, 80.0));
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
