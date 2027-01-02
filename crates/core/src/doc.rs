use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}
pub const fn pt(x: f32, y: f32) -> Pt {
    Pt { x, y }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rc {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rc {
    pub fn of(a: Pt, b: Pt) -> Rc {
        Rc { x: a.x.min(b.x), y: a.y.min(b.y), w: (a.x - b.x).abs(), h: (a.y - b.y).abs() }
    }
    pub fn has(&self, p: Pt) -> bool {
        p.x >= self.x && p.y >= self.y && p.x < self.x + self.w && p.y < self.y + self.h
    }
    pub fn grow(&self, d: f32) -> Rc {
        Rc { x: self.x - d, y: self.y - d, w: self.w + d * 2.0, h: self.h + d * 2.0 }
    }
    /// The smallest area around both.
    pub fn with(&self, o: Rc) -> Rc {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Rc { x, y, w: (self.x + self.w).max(o.x + o.w) - x, h: (self.y + self.h).max(o.y + o.h) - y }
    }
    pub fn center(&self) -> Pt {
        pt(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Arrow,
    Line,
    Rect,
    Ellipse,
    Text,
    Callout,
    Step,
    Highlight,
    Blur,
}

/// One annotation. All coordinates are pixels of the original capture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: u32,
    pub kind: Kind,
    pub a: Pt,
    pub b: Pt,
    /// Tip of a callout's tail.
    #[serde(default)]
    pub tip: Pt,
    pub color: u32,
    pub width: f32,
    pub font: f32,
    #[serde(default)]
    pub text: String,
}

/// How small and large letters and numbers can be pulled.
pub const FONT_MIN: f32 = 8.0;
pub const FONT_MAX: f32 = 400.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    Body,
    A,
    B,
    /// Corners b.x/a.y and a.x/b.y of a box.
    C,
    D,
    /// One side of a box: the one at a.x, a.y, b.x or b.y.
    Ax,
    Ay,
    Bx,
    By,
    Tip,
}

pub fn dist_to_segment(p: Pt, a: Pt, b: Pt) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = dx * dx + dy * dy;
    let t = if len > 0.0 { (((p.x - a.x) * dx + (p.y - a.y) * dy) / len).clamp(0.0, 1.0) } else { 0.0 };
    (p.x - a.x - t * dx).hypot(p.y - a.y - t * dy)
}

impl Item {
    pub fn rect(&self) -> Rc {
        Rc::of(self.a, self.b)
    }
    pub fn step_radius(&self) -> f32 {
        self.font * 0.85
    }
    /// What it covers. A step marker has only a middle and a size.
    pub fn bounds(&self) -> Rc {
        if self.kind == Kind::Step { Rc::of(self.a, self.a).grow(self.step_radius()) } else { self.rect() }
    }
    pub fn grips(&self) -> Vec<(Grip, Pt)> {
        match self.kind {
            Kind::Arrow | Kind::Line => vec![(Grip::A, self.a), (Grip::B, self.b)],
            Kind::Step | Kind::Text => {
                let r = self.bounds();
                let (a, b) = (pt(r.x, r.y), pt(r.x + r.w, r.y + r.h));
                vec![(Grip::A, a), (Grip::B, b), (Grip::C, pt(b.x, a.y)), (Grip::D, pt(a.x, b.y))]
            }
            _ => {
                let m = self.rect().center();
                let mut g = vec![
                    (Grip::A, self.a),
                    (Grip::B, self.b),
                    (Grip::C, pt(self.b.x, self.a.y)),
                    (Grip::D, pt(self.a.x, self.b.y)),
                    (Grip::Ax, pt(self.a.x, m.y)),
                    (Grip::Ay, pt(m.x, self.a.y)),
                    (Grip::Bx, pt(self.b.x, m.y)),
                    (Grip::By, pt(m.x, self.b.y)),
                ];
                if self.kind == Kind::Callout {
                    g.insert(0, (Grip::Tip, self.tip));
                }
                g
            }
        }
    }
    /// `tol` is the pick distance in image pixels.
    pub fn hit(&self, p: Pt, tol: f32) -> bool {
        let edge = tol + self.width / 2.0;
        match self.kind {
            Kind::Arrow | Kind::Line => dist_to_segment(p, self.a, self.b) <= edge,
            Kind::Step => (p.x - self.a.x).hypot(p.y - self.a.y) <= self.step_radius() + tol,
            Kind::Rect => self.rect().grow(edge).has(p) && !self.rect().grow(-edge).has(p),
            Kind::Ellipse => {
                let (r, c) = (self.rect(), self.rect().center());
                let norm = |d: f32| {
                    let (rx, ry) = ((r.w / 2.0 + d).max(0.01), (r.h / 2.0 + d).max(0.01));
                    ((p.x - c.x) / rx).powi(2) + ((p.y - c.y) / ry).powi(2)
                };
                norm(edge) <= 1.0 && norm(-edge) >= 1.0
            }
            Kind::Callout => self.rect().grow(tol).has(p) || dist_to_segment(p, self.rect().center(), self.tip) <= edge,
            _ => self.rect().grow(tol).has(p),
        }
    }
    pub fn shift(&mut self, dx: f32, dy: f32) {
        for p in [&mut self.a, &mut self.b, &mut self.tip] {
            p.x += dx;
            p.y += dy;
        }
    }
    pub fn drag(&mut self, g: Grip, to: Pt) {
        match g {
            Grip::A => self.a = to,
            Grip::B => self.b = to,
            Grip::C => (self.b.x, self.a.y) = (to.x, to.y),
            Grip::D => (self.a.x, self.b.y) = (to.x, to.y),
            Grip::Ax => self.a.x = to.x,
            Grip::Ay => self.a.y = to.y,
            Grip::Bx => self.b.x = to.x,
            Grip::By => self.b.y = to.y,
            Grip::Tip => self.tip = to,
            Grip::Body => {}
        }
    }
    /// Move one grip by a distance. Taking hold a little beside it must not make it jump.
    pub fn pull(&mut self, g: Grip, dx: f32, dy: f32) {
        if g == Grip::Body {
            return self.shift(dx, dy);
        }
        let Some((_, p)) = self.grips().into_iter().find(|k| k.0 == g) else { return };
        if !matches!(self.kind, Kind::Step | Kind::Text) {
            return self.drag(g, pt(p.x + dx, p.y + dy));
        }
        // Letters and numbers grow evenly: a number from its middle, a text from the corner across.
        let still = if self.kind == Kind::Step { self.a } else { self.across(g) };
        let (x, y) = (p.x - still.x, p.y - still.y);
        let by = 1.0 + (dx * x + dy * y) / (x * x + y * y).max(1.0);
        let font = (self.font * by).clamp(FONT_MIN, FONT_MAX);
        let by = font / self.font;
        self.font = font;
        if self.kind == Kind::Text {
            for q in [&mut self.a, &mut self.b] {
                *q = pt(still.x + (q.x - still.x) * by, still.y + (q.y - still.y) * by);
            }
        }
    }
    /// The corner across from one.
    pub fn across(&self, g: Grip) -> Pt {
        match g {
            Grip::A => self.b,
            Grip::B => self.a,
            Grip::C => pt(self.a.x, self.b.y),
            _ => pt(self.b.x, self.a.y),
        }
    }
    /// Too small to be intentional: the user clicked instead of dragging.
    pub fn is_trivial(&self) -> bool {
        let r = self.rect();
        match self.kind {
            Kind::Step => false,
            Kind::Text | Kind::Callout => self.text.trim().is_empty(),
            Kind::Arrow | Kind::Line => r.w.hypot(r.h) < 4.0,
            _ => r.w < 3.0 || r.h < 3.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Doc {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub crop: Option<Rc>,
    /// Output size in percent.
    pub scale: u32,
    pub items: Vec<Item>,
}
impl Default for Doc {
    fn default() -> Self {
        Self { version: 1, crop: None, scale: 100, items: vec![] }
    }
}

impl Doc {
    pub fn next_id(&self) -> u32 {
        self.items.iter().map(|i| i.id).max().unwrap_or(0) + 1
    }
    pub fn get(&self, id: u32) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }
    pub fn get_mut(&mut self, id: u32) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }
    /// Number shown on a step marker. Derived from order, so deleting one renumbers the rest.
    pub fn step_number(&self, id: u32) -> usize {
        self.items.iter().filter(|i| i.kind == Kind::Step).position(|i| i.id == id).map_or(0, |n| n + 1)
    }
    /// Topmost item under the point.
    pub fn pick(&self, p: Pt, tol: f32) -> Option<u32> {
        self.items.iter().rev().find(|i| i.hit(p, tol)).map(|i| i.id)
    }
    /// The item a click means: the one under the point, or else a frame or ring around it.
    pub fn pick_around(&self, p: Pt, tol: f32) -> Option<u32> {
        let hollow = |i: &&Item| matches!(i.kind, Kind::Rect | Kind::Ellipse) && i.rect().has(p);
        self.pick(p, tol).or_else(|| self.items.iter().rev().find(hollow).map(|i| i.id))
    }
    pub fn view(&self, w: u32, h: u32) -> Rc {
        self.crop.unwrap_or(Rc { x: 0.0, y: 0.0, w: w as f32, h: h as f32 })
    }
    pub fn out_size(&self, w: u32, h: u32) -> (u32, u32) {
        let v = self.view(w, h);
        let f = |n: f32| ((n * self.scale as f32 / 100.0).round() as u32).max(1);
        (f(v.w), f(v.h))
    }
}

/// Undo by whole-document snapshots. A document is a few hundred bytes, so this stays cheap.
#[derive(Default)]
pub struct History {
    past: Vec<Doc>,
    future: Vec<Doc>,
}
impl History {
    const LIMIT: usize = 200;
    /// Call with the state before a change.
    pub fn record(&mut self, before: Doc) {
        if self.past.len() == Self::LIMIT {
            self.past.remove(0);
        }
        self.past.push(before);
        self.future.clear();
    }
    pub fn undo(&mut self, now: &mut Doc) -> bool {
        let Some(p) = self.past.pop() else { return false };
        self.future.push(std::mem::replace(now, p));
        true
    }
    pub fn redo(&mut self, now: &mut Doc) -> bool {
        let Some(n) = self.future.pop() else { return false };
        self.past.push(std::mem::replace(now, n));
        true
    }
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u32, kind: Kind, a: Pt, b: Pt) -> Item {
        Item { id, kind, a, b, tip: pt(0.0, 0.0), color: 0xFF0000, width: 4.0, font: 20.0, text: String::new() }
    }

    #[test]
    fn steps_renumber_after_delete() {
        let mut d = Doc::default();
        for n in 1..=3 {
            d.items.push(item(n, Kind::Step, pt(n as f32 * 50.0, 0.0), pt(0.0, 0.0)));
        }
        assert_eq!(d.step_number(3), 3);
        d.items.remove(0);
        assert_eq!((d.step_number(2), d.step_number(3)), (1, 2));
    }

    #[test]
    fn rect_is_picked_by_its_edge_only() {
        let r = item(1, Kind::Rect, pt(10.0, 10.0), pt(110.0, 60.0));
        assert!(r.hit(pt(10.0, 30.0), 3.0));
        assert!(!r.hit(pt(60.0, 35.0), 3.0));
    }

    #[test]
    fn arrow_pick_follows_the_line() {
        let a = item(1, Kind::Arrow, pt(0.0, 0.0), pt(100.0, 100.0));
        assert!(a.hit(pt(50.0, 52.0), 3.0));
        assert!(!a.hit(pt(80.0, 20.0), 3.0));
        assert!(!a.hit(pt(120.0, 120.0), 3.0));
    }

    #[test]
    fn topmost_item_wins() {
        let mut d = Doc::default();
        d.items.push(item(1, Kind::Blur, pt(0.0, 0.0), pt(50.0, 50.0)));
        d.items.push(item(2, Kind::Highlight, pt(0.0, 0.0), pt(50.0, 50.0)));
        assert_eq!(d.pick(pt(20.0, 20.0), 2.0), Some(2));
    }

    #[test]
    fn undo_and_redo_restore_exact_states() {
        let (mut h, mut d) = (History::default(), Doc::default());
        let empty = d.clone();
        h.record(d.clone());
        d.items.push(item(1, Kind::Line, pt(0.0, 0.0), pt(9.0, 9.0)));
        let one = d.clone();
        assert!(h.undo(&mut d) && d == empty);
        assert!(h.redo(&mut d) && d == one);
        assert!(!h.redo(&mut d));
        assert!(h.undo(&mut d));
        h.record(d.clone());
        assert!(!h.can_redo());
    }

    #[test]
    fn output_size_uses_crop_and_scale() {
        let mut d = Doc::default();
        assert_eq!(d.out_size(200, 100), (200, 100));
        d.crop = Some(Rc { x: 10.0, y: 10.0, w: 80.0, h: 40.0 });
        d.scale = 50;
        assert_eq!(d.out_size(200, 100), (40, 20));
    }

    #[test]
    fn saved_document_loads_back() {
        let mut d = Doc::default();
        let mut i = item(1, Kind::Callout, pt(1.0, 2.0), pt(30.0, 40.0));
        i.text = "ที่นี่ กดปุ่มนี้".into();
        d.items.push(i);
        let s = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<Doc>(&s).unwrap(), d);
    }
}
