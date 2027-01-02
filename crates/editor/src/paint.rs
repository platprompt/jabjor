//! Paints the whole window and records where each clickable thing is.
//! The app itself has no colour: what is chosen is inverted, and only the picture and the inks are coloured.
use crate::{app::*, clip::{self, Goal}, render::*};
use jab_core::{lang::{self, tr}, doc::*, image::Image, win};
use windows::{
    core::Result,
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
};
use windows_numerics::Vector2;

pub struct Theme {
    pub bar: u32,
    canvas: u32,
    dot: u32,
    pub line: u32,
    hover: u32,
    text: u32,
    pub muted: u32,
    off: u32,
}
pub fn theme(dark: bool) -> &'static Theme {
    if dark {
        &Theme { bar: 0x000000, canvas: 0x101010, dot: 0x454545, line: 0x262626, hover: 0x222222, text: 0xFFFFFF, muted: 0x969696, off: 0x555555 }
    } else {
        &Theme { bar: 0xFFFFFF, canvas: 0xF3F3F3, dot: 0xBDBDBD, line: 0xE2E2E2, hover: 0xECECEC, text: 0x000000, muted: 0x666666, off: 0xB4B4B4 }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy)]
enum Glyph {
    Tool(Tool),
    Undo,
    Redo,
    Bin,
    Folder,
    Side,
    Shade,
    Fit,
    Dropper,
    Play,
    Pause,
}

struct Ui<'a> {
    rt: &'a ID2D1RenderTarget,
    gfx: &'a Gfx,
    t: &'static Theme,
    b: ID2D1SolidColorBrush,
    s: f32,
    mouse: Pt,
    hots: Vec<(Rc, Act)>,
}

fn r(x: f32, y: f32, w: f32, h: f32) -> Rc {
    Rc { x, y, w, h }
}

impl Ui<'_> {
    fn ink(&self, c: u32) -> &ID2D1SolidColorBrush {
        unsafe { self.b.SetColor(&color(c)) };
        &self.b
    }
    fn fill(&self, a: Rc, c: u32, radius: f32) {
        let k = (radius * self.s).min(a.w / 2.0).min(a.h / 2.0);
        unsafe { self.rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(a), radiusX: k, radiusY: k }, self.ink(c)) }
    }
    fn frame(&self, a: Rc, c: u32, w: f32, radius: f32) {
        let k = (radius * self.s).min(a.w / 2.0).min(a.h / 2.0);
        unsafe { self.rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(a), radiusX: k, radiusY: k }, self.ink(c), w, None) }
    }
    fn text(&self, a: Rc, t: &str, size: f32, bold: bool, c: u32, align: Align) {
        let Ok(l) = self.gfx.layout(t, size * self.s, bold, a.w) else { return };
        unsafe {
            let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = l.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            self.rt.DrawTextLayout(v(a.x, (a.y + (a.h - m.height) / 2.0).round()), &l, self.ink(c), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }
    fn width(&self, t: &str, size: f32, bold: bool) -> f32 {
        self.gfx.measure(t, size * self.s, bold, 9999.0).0
    }
    fn over(&self, a: Rc) -> bool {
        a.has(self.mouse)
    }
    /// Background and content colour of a control.
    fn state(&self, a: Rc, usable: bool, chosen: bool) -> u32 {
        if chosen && usable {
            self.fill(a, self.t.text, 7.0);
            self.t.bar
        } else if !usable {
            self.t.off
        } else {
            if self.over(a) {
                self.fill(a, self.t.hover, 7.0);
            }
            self.t.text
        }
    }
    /// A text button 32 high. Returns the x where the next one starts.
    fn button(&mut self, x: f32, y: f32, t: &str, act: Act, usable: bool, chosen: bool) -> f32 {
        let s = self.s;
        let a = r(x, y, (self.width(t, 13.0, chosen) + 24.0 * s).round(), 32.0 * s);
        let c = self.state(a, usable, chosen);
        self.text(a, t, 13.0, chosen, c, Align::Center);
        if usable {
            self.hots.push((a, act));
        }
        a.x + a.w + 4.0 * s
    }
    /// A square button with a line icon.
    fn tap(&mut self, a: Rc, g: Glyph, act: Act, usable: bool, chosen: bool) {
        let c = self.state(a, usable, chosen);
        let k = 18.0 * self.s;
        self.glyph(g, r((a.x + (a.w - k) / 2.0).round(), (a.y + (a.h - k) / 2.0).round(), k, k), c);
        if usable {
            self.hots.push((a, act));
        }
    }
    fn vline(&self, x: f32, y: f32, h: f32) -> f32 {
        self.fill(r((x + 6.0 * self.s).round(), y, 1.0, h), self.t.line, 0.0);
        x + 13.0 * self.s
    }

    fn glyph(&self, g: Glyph, a: Rc, c: u32) {
        let p = |x: f32, y: f32| v(a.x + x * a.w, a.y + y * a.h);
        let w = 1.6 * self.s;
        let b = self.ink(c).clone();
        let path = |pts: &[(f32, f32)]| pts.windows(2).for_each(|q| self.gfx.line(self.rt, p(q[0].0, q[0].1), p(q[1].0, q[1].1), &b, w));
        let sub = |x: f32, y: f32, x1: f32, y1: f32| r(a.x + x * a.w, a.y + y * a.h, (x1 - x) * a.w, (y1 - y) * a.h);
        let ring = |rx: f32, ry: f32| D2D1_ELLIPSE { point: p(0.5, 0.5), radiusX: a.w * rx, radiusY: a.h * ry };
        match g {
            Glyph::Undo | Glyph::Redo => {
                let m = |x: f32| if matches!(g, Glyph::Undo) { x } else { 1.0 - x };
                path(&[(m(0.32), 0.12), (m(0.08), 0.36), (m(0.32), 0.6)]);
                let mut arc = vec![(m(0.08), 0.36), (m(0.64), 0.36)];
                arc.extend((1..=8).map(|n| {
                    let t = n as f32 * std::f32::consts::PI / 8.0;
                    (m(0.64 + 0.27 * t.sin()), 0.63 - 0.27 * t.cos())
                }));
                arc.push((m(0.36), 0.9));
                path(&arc);
            }
            Glyph::Bin => {
                path(&[(0.08, 0.24), (0.92, 0.24)]);
                path(&[(0.35, 0.22), (0.35, 0.06), (0.65, 0.06), (0.65, 0.22)]);
                path(&[(0.2, 0.26), (0.26, 0.94), (0.74, 0.94), (0.8, 0.26)]);
            }
            Glyph::Folder => path(&[(0.05, 0.16), (0.38, 0.16), (0.5, 0.3), (0.95, 0.3), (0.95, 0.86), (0.05, 0.86), (0.05, 0.16)]),
            Glyph::Side => {
                self.frame(sub(0.05, 0.12, 0.95, 0.88), c, w, 3.0);
                self.fill(sub(0.62, 0.12, 0.95, 0.88), c, 2.0);
            }
            Glyph::Shade => unsafe {
                self.rt.DrawEllipse(&ring(0.42, 0.42), &b, w, None);
                self.rt.PushAxisAlignedClip(&rf(sub(0.5, 0.0, 1.0, 1.0)), D2D1_ANTIALIAS_MODE_ALIASED);
                self.rt.FillEllipse(&ring(0.42, 0.42), &b);
                self.rt.PopAxisAlignedClip();
            },
            Glyph::Fit => {
                for (x, y, dx, dy) in [(0.08, 0.08, 0.24, 0.24), (0.92, 0.08, -0.24, 0.24), (0.08, 0.92, 0.24, -0.24), (0.92, 0.92, -0.24, -0.24)] {
                    path(&[(x + dx, y), (x, y), (x, y + dy)]);
                }
            }
            Glyph::Dropper => {
                path(&[(0.56, 0.3), (0.16, 0.7), (0.08, 0.92), (0.3, 0.84), (0.7, 0.44)]);
                path(&[(0.46, 0.2), (0.8, 0.54)]);
                path(&[(0.6, 0.32), (0.78, 0.12), (0.88, 0.12), (0.88, 0.22), (0.68, 0.42)]);
            }
            Glyph::Play => {
                if let Ok(g) = self.gfx.polygon(&[p(0.22, 0.08), p(0.92, 0.5), p(0.22, 0.92)]) {
                    unsafe { self.rt.FillGeometry(&g, &b, None) }
                }
            }
            Glyph::Pause => {
                for x in [0.18, 0.58] {
                    self.fill(sub(x, 0.1, x + 0.24, 0.9), c, 1.5);
                }
            }
            Glyph::Tool(t) => match t {
                Tool::Select => path(&[(0.18, 0.08), (0.86, 0.5), (0.53, 0.58), (0.36, 0.9), (0.18, 0.08)]),
                Tool::Crop => {
                    path(&[(0.24, 0.0), (0.24, 0.76), (1.0, 0.76)]);
                    path(&[(0.0, 0.24), (0.76, 0.24), (0.76, 1.0)]);
                }
                Tool::Draw(k) => match k {
                    Kind::Arrow => {
                        path(&[(0.1, 0.9), (0.9, 0.1)]);
                        path(&[(0.36, 0.1), (0.9, 0.1), (0.9, 0.64)]);
                    }
                    Kind::Line => path(&[(0.08, 0.92), (0.92, 0.08)]),
                    Kind::Rect => self.frame(sub(0.05, 0.14, 0.95, 0.86), c, w, 2.5),
                    Kind::Ellipse => unsafe { self.rt.DrawEllipse(&ring(0.46, 0.37), &b, w, None) },
                    Kind::Text => {
                        path(&[(0.12, 0.26), (0.12, 0.1), (0.88, 0.1), (0.88, 0.26)]);
                        path(&[(0.5, 0.1), (0.5, 0.92)]);
                        path(&[(0.34, 0.92), (0.66, 0.92)]);
                    }
                    Kind::Callout => path(&[(0.06, 0.1), (0.94, 0.1), (0.94, 0.7), (0.46, 0.7), (0.22, 0.95), (0.22, 0.7), (0.06, 0.7), (0.06, 0.1)]),
                    Kind::Step => {
                        unsafe { self.rt.DrawEllipse(&ring(0.46, 0.46), &b, w, None) }
                        path(&[(0.4, 0.36), (0.53, 0.26), (0.53, 0.74)]);
                    }
                    Kind::Highlight => {
                        path(&[(0.34, 0.5), (0.7, 0.04), (0.94, 0.22), (0.6, 0.7), (0.34, 0.5)]);
                        path(&[(0.34, 0.5), (0.24, 0.74), (0.6, 0.7)]);
                        path(&[(0.04, 0.96), (0.96, 0.96)]);
                    }
                    // Dots that fade away to the right.
                    Kind::Blur => {
                        for n in 0..16 {
                            let (x, y) = ((n % 4) as f32, (n / 4) as f32);
                            let k = (1.9 - x * 0.42) * self.s;
                            let e = D2D1_ELLIPSE { point: p(0.11 + x * 0.26, 0.11 + y * 0.26), radiusX: k, radiusY: k };
                            unsafe { self.rt.FillEllipse(&e, &b) }
                        }
                    }
                },
            },
        }
    }

    fn mark(&self, a: Rc, c: u32) {
        let b = self.ink(c).clone();
        let p = |x: f32, y: f32| v(a.x + x * a.w, a.y + y * a.h);
        for m in win::MARK {
            self.gfx.line(self.rt, p(m[0], m[1]), p(m[2], m[3]), &b, win::MARK_STROKE * a.w);
        }
        let k = win::MARK_STROKE * 0.62 * a.w;
        for d in win::MARK_DOTS {
            unsafe { self.rt.FillEllipse(&D2D1_ELLIPSE { point: p(d[0], d[1]), radiusX: k, radiusY: k }, &b) }
        }
    }

    /// Name and shortcut of the icon under the mouse.
    fn tip(&self, size: (f32, f32)) {
        let s = self.s;
        let Some((a, act)) = self.hots.iter().rfind(|h| h.0.has(self.mouse)) else { return };
        let (name, key) = match act {
            Act::Tool(t) => match TOOLS.iter().find(|x| x.2 == *t) {
                Some(x) => (tr(x.0[0], x.0[1]), x.1.to_string()),
                None => return,
            },
            Act::Undo => (tr("Undo", "ย้อนกลับ"), "Ctrl Z".into()),
            Act::Redo => (tr("Redo", "ทำซ้ำ"), "Ctrl Y".into()),
            Act::Copy => (tr("Copy", "คัดลอก"), "Ctrl C".into()),
            Act::Pick => (tr("Take a colour from the picture", "ดูดสีจากภาพ"), "I".into()),
            Act::Play => (tr("Play or pause", "เล่นหรือพัก"), "Space".into()),
            Act::CutOut => (tr("Remove the chosen part", "ตัดช่วงที่เลือกทิ้ง"), "Del".into()),
            Act::SaveFrame => (tr("Save this frame as a picture", "บันทึกเฟรมนี้เป็นภาพ"), "F".into()),
            Act::SaveAs => (tr("Save as a file", "บันทึกเป็นไฟล์"), "Ctrl S".into()),
            Act::Delete => (tr("Delete this", "ลบชิ้นนี้"), "Del".into()),
            Act::Fit => (tr("Fit", "พอดีจอ"), "Ctrl 0".into()),
            Act::Actual => (tr("Actual size", "ขนาดจริง"), "Ctrl 1".into()),
            Act::Library => (tr("Show or hide the library", "ซ่อนหรือแสดงคลังภาพ"), "Tab".into()),
            Act::Theme => (tr("Dark or light", "สลับมืดกับสว่าง"), String::new()),
            Act::Language => (tr("Change to Thai", "เปลี่ยนเป็นอังกฤษ"), String::new()),
            Act::Folder => (tr("Open picture folder", "เปิดโฟลเดอร์ภาพ"), String::new()),
            Act::SizeMenu => (tr("Size when exported", "ย่อหรือขยายตอนส่งออก"), String::new()),
            _ => return,
        };
        let (nw, kw) = (self.width(name, 12.5, true), if key.is_empty() { 0.0 } else { self.width(&key, 12.5, false) + 10.0 * s });
        let (w, h) = (nw + kw + 22.0 * s, 28.0 * s);
        let (x, y) = if a.x < LEFT * s && a.y >= TOP * s && a.y + a.h < size.1 - FOOT * s {
            (a.x + a.w + 10.0 * s, a.y + (a.h - h) / 2.0)
        } else if a.y < size.1 / 2.0 {
            (a.x + (a.w - w) / 2.0, a.y + a.h + 8.0 * s)
        } else {
            (a.x + (a.w - w) / 2.0, a.y - h - 8.0 * s)
        };
        let b = r(x.clamp(6.0 * s, size.0 - w - 6.0 * s).round(), y.round(), w, h);
        self.frame(b.grow(1.0), self.t.bar, 2.0, 7.0);
        self.fill(b, self.t.text, 6.0);
        self.text(r(b.x + 11.0 * s, b.y, nw + 2.0, h), name, 12.5, true, self.t.bar, Align::Left);
        self.text(r(b.x + 11.0 * s + nw + 10.0 * s, b.y, kw, h), &key, 12.5, false, self.t.off, Align::Left);
    }
}

impl App {
    pub fn paint(&mut self, h: windows::Win32::Foundation::HWND) -> Result<()> {
        if self.rt.is_none() {
            self.rt = Some(self.gfx.window_target(h, self.size.0 as u32, self.size.1 as u32)?);
            self.base = None;
            self.patches = Patches::default();
            self.thumbs.values_mut().for_each(|t| t.bmp = None);
            if let Some(c) = &mut self.clip {
                c.shown.fill(None);
            }
        }
        let rt: ID2D1RenderTarget = windows::core::Interface::cast(self.rt.as_ref().expect("made above"))?;
        unsafe {
            rt.BeginDraw();
            rt.SetTransform(&view_matrix(1.0, 0.0, 0.0));
            // Grey smoothing everywhere, so letters carry no colour fringes.
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.Clear(Some(&color(theme(self.dark).canvas)));
        }
        let drawn = self.draw(&rt);
        if let Err(e) = unsafe { rt.EndDraw(None, None) } {
            // The graphics device was reset (driver update, sleep, remote desktop). Start over.
            jab_core::log::write(&format!("display reset, redrawing: {e}"));
            self.rt = None;
            return Err(e);
        }
        drawn
    }

    fn draw(&mut self, rt: &ID2D1RenderTarget) -> Result<()> {
        let (s, t, size) = (self.s, theme(self.dark), self.size);
        self.draw_canvas(rt, t)?;
        let b = unsafe { rt.CreateSolidColorBrush(&color(0), None)? };
        let gfx = self.gfx.clone();
        let mut ui = Ui { rt, gfx: &gfx, t, b, s, mouse: self.mouse, hots: vec![] };
        let (w, h) = size;
        let c = self.canvas();
        let open = self.img.is_some();
        let video = self.clip.as_ref();
        let ready = open || video.is_some_and(|c| c.job.is_none());
        let (undo, redo) = video.map_or((self.hist.can_undo(), self.hist.can_redo()), |c| (c.can_undo(), c.can_redo()));

        // Frame: one flat shade around the canvas, separated by hairlines.
        ui.fill(r(0.0, 0.0, w, c.y), t.bar, 0.0);
        ui.fill(r(0.0, c.y, c.x, h - c.y), t.bar, 0.0);
        ui.fill(r(0.0, c.y + c.h, w, h - c.y - c.h), t.bar, 0.0);
        ui.fill(r(c.x - 1.0, c.y - 1.0, w, 1.0), t.line, 0.0);
        ui.fill(r(c.x - 1.0, c.y - 1.0, 1.0, c.h + 2.0), t.line, 0.0);
        ui.fill(r(c.x - 1.0, c.y + c.h, w, 1.0), t.line, 0.0);

        // Top
        let y = 10.0 * s;
        ui.mark(r(8.0 * s, 6.0 * s, 40.0 * s, 40.0 * s), t.text);
        ui.text(r(56.0 * s, 0.0, 80.0 * s, TOP * s - 2.0), "JabJor", 17.0, true, t.text, Align::Left);
        let x = 56.0 * s + ui.width("JabJor", 17.0, true) + 14.0 * s;
        let x = ui.button(x, y, tr("New capture", "แคปใหม่"), Act::NewCapture, true, false);
        if open {
            let x = ui.vline(x, y + 4.0 * s, 24.0 * s) + 4.0 * s;
            self.draw_props(&mut ui, x, y);
        }
        let copy = ui.width(tr("Copy", "คัดลอก"), 13.0, true) + 24.0 * s;
        let save = ui.width(tr("Save", "บันทึก"), 13.0, false) + 24.0 * s;
        let mut x = w - copy - 12.0 * s;
        ui.button(x, y, tr("Copy", "คัดลอก"), Act::Copy, ready, true);
        x -= save + 4.0 * s;
        ui.button(x, y, tr("Save", "บันทึก"), Act::SaveAs, ready, false);
        x = ui.vline(x - 17.0 * s, y + 4.0 * s, 24.0 * s) - 13.0 * s;
        ui.tap(r(x - 38.0 * s, y, 34.0 * s, 32.0 * s), Glyph::Redo, Act::Redo, redo, false);
        ui.tap(r(x - 74.0 * s, y, 34.0 * s, 32.0 * s), Glyph::Undo, Act::Undo, undo, false);

        // Tools
        let gaps = GROUPS.len() as f32 * 11.0 * s;
        let row = (42.0 * s).min((c.h - 16.0 * s - gaps) / TOOLS.len() as f32);
        let mut ty = c.y + 8.0 * s;
        for (n, (_, _, tool)) in TOOLS.iter().enumerate() {
            ui.tap(r(8.0 * s, ty, 40.0 * s, row - 4.0 * s), Glyph::Tool(*tool), Act::Tool(*tool), open, self.tool == *tool);
            ty += row;
            if GROUPS.contains(&n) {
                ui.fill(r(18.0 * s, (ty + 3.0 * s).round(), 20.0 * s, 1.0), t.line, 0.0);
                ty += 11.0 * s;
            }
        }

        self.draw_foot(&mut ui, c, open);
        self.draw_library(&mut ui)?;
        if self.clip.is_some() {
            self.draw_time(&mut ui);
        }
        if self.clip.is_some() {
            self.draw_toast(rt, t)?;
        }
        if self.picking {
            // The colour under the mouse, large enough to judge.
            if let Some(k) = self.color_at(self.mouse) {
                let (x, y) = (self.mouse.x + 18.0 * s, self.mouse.y + 18.0 * s);
                let a = r(x.min(w - 128.0 * s).round(), y.min(h - 46.0 * s).round(), 120.0 * s, 36.0 * s);
                ui.frame(a.grow(1.0), t.bar, 2.0, 9.0);
                ui.fill(a, t.text, 8.0);
                ui.fill(r(a.x + 6.0 * s, a.y + 6.0 * s, 24.0 * s, 24.0 * s), k, 5.0);
                ui.text(r(a.x + 38.0 * s, a.y, 80.0 * s, a.h), &format!("#{k:06X}"), 13.0, true, t.bar, Align::Left);
            }
        }
        ui.tip(size);
        self.hots = std::mem::take(&mut ui.hots);
        Ok(())
    }

    fn draw_foot(&self, ui: &mut Ui, c: Rc, open: bool) {
        let (s, t, w) = (self.s, ui.t, self.size.0);
        let (fy, fh) = (c.y + c.h + 1.0, FOOT * s - 1.0);
        let side = 30.0 * s;
        let mut x = w - side - 8.0 * s;
        ui.tap(r(x, fy + 2.0 * s, side, fh - 4.0 * s), Glyph::Side, Act::Library, true, false);
        x -= side;
        ui.tap(r(x, fy + 2.0 * s, side, fh - 4.0 * s), Glyph::Shade, Act::Theme, true, false);
        x -= side;
        let a = r(x, fy + 2.0 * s, side, fh - 4.0 * s);
        let ink = ui.state(a, true, false);
        ui.text(a, tr("EN", "TH"), 12.0, true, ink, Align::Center);
        ui.hots.push((a, Act::Language));
        if let Some(c) = &self.clip {
            let i = &c.info;
            let size = format!("{} × {}", i.w, i.h);
            let a = r(LEFT * s, fy, ui.width(&size, 12.5, true) + 24.0 * s, fh);
            ui.text(a, &size, 12.5, true, t.text, Align::Center);
            let tip = match (&c.sel, c.here_is_cut()) {
                (Some(_), _) => tr("Drag the ends to adjust, Delete cuts it out", "ลากปลายสองข้างเพื่อปรับ กด Delete เพื่อตัดทิ้ง"),
                (_, true) => tr("This part is cut out. The original file keeps it", "ช่วงนี้ถูกตัดออก แต่ยังอยู่ในไฟล์ต้นฉบับ"),
                _ => tr("Drag on the film strip to choose a part", "ลากบนแถบด้านล่างเพื่อเลือกช่วงที่จะตัด"),
            };
            let tx = a.x + a.w + 8.0 * s;
            ui.text(r(tx, fy, (x - tx - 8.0 * s).max(1.0), fh), tip, 12.5, false, t.muted, Align::Left);
            return;
        }
        let Some(i) = &self.img else { return };
        x -= side;
        ui.tap(r(x, fy + 2.0 * s, side, fh - 4.0 * s), Glyph::Fit, Act::Fit, true, false);
        for (label, act, bw) in [("+", Act::ZoomIn, 26.0), ("", Act::Actual, 50.0), ("−", Act::ZoomOut, 26.0)] {
            x -= bw * s;
            let a = r(x, fy + 2.0 * s, bw * s, fh - 4.0 * s);
            let c = ui.state(a, true, false);
            let pct = format!("{:.0}%", self.scale() * 100.0);
            ui.text(a, if label.is_empty() { &pct } else { label }, 12.5, false, c, Align::Center);
            ui.hots.push((a, act));
        }

        let (ow, oh) = self.doc.out_size(i.w, i.h);
        let mut size = format!("{ow} × {oh}");
        if self.doc.scale != 100 {
            size += &format!("  ({}%)", self.doc.scale);
        }
        let a = r(LEFT * s, fy + 2.0 * s, ui.width(&size, 12.5, true) + 24.0 * s, fh - 4.0 * s);
        let ink = ui.state(a, true, false);
        ui.text(a, &size, 12.5, true, ink, Align::Center);
        ui.hots.push((a, Act::SizeMenu));

        // While something is being drawn, its size. Otherwise how to use the tool in hand.
        let live = match &self.drag {
            Drag::Item { id, .. } | Drag::New { id, .. } => self.doc.get(*id).filter(|i| i.kind != Kind::Step).map(|i| i.rect()),
            Drag::Edge { now, .. } => Some(*now),
            _ if self.tool == Tool::Crop => Some(Rc::of(self.crop.0, self.crop.1)),
            _ => None,
        };
        let tip = match (live, self.active_kind()) {
            _ if !open => String::new(),
            (Some(q), _) if self.tool == Tool::Crop => format!("{:.0} × {:.0}   {}", q.w, q.h, tr("Drag to choose what to keep, then press Enter", "ลากเลือกส่วนที่เก็บ แล้วกด Enter")),
            (Some(q), _) => format!("{:.0} × {:.0}", q.w, q.h),
            _ if matches!(self.drag, Drag::None) && self.hold_at(self.mouse).is_none() && self.edge_at(self.mouse).is_some() => {
                tr("Drag the edge in to cut the picture, out to give it room", "ลากขอบเข้าเพื่อตัดภาพ ลากออกเพื่อขยายพื้นที่").into()
            }
            (_, Some(k)) if self.sel.is_none() => match k {
                Kind::Callout => tr("Press where it should point, then drag to place the box", "กดที่จุดที่อยากชี้ แล้วลากไปวางกล่อง"),
                Kind::Step => tr("Click each spot, the numbers count up", "คลิกทีละจุด ตัวเลขเรียงให้เอง"),
                Kind::Text => tr("Click where you want to type", "คลิกตำแหน่งที่จะพิมพ์"),
                Kind::Arrow | Kind::Line => tr("Drag to draw, hold Shift to keep it straight", "ลากเพื่อวาด กด Shift ค้างให้ตรงแนว"),
                _ => tr("Drag to draw", "ลากเพื่อวาด"),
            }
            .into(),
            (_, Some(Kind::Rect | Kind::Ellipse)) => tr("Drag a white square to resize, the line to move, Delete to remove", "ลากจุดขาวเพื่อปรับขนาด ลากเส้นเพื่อย้าย กด Delete เพื่อลบ").into(),
            (_, Some(_)) => tr("Drag a white square to resize, elsewhere to move, Delete to remove", "ลากจุดขาวเพื่อปรับขนาด ลากที่อื่นเพื่อย้าย กด Delete เพื่อลบ").into(),
            _ => tr("Click a drawing to edit it, Ctrl and wheel to zoom", "คลิกชิ้นที่วาดไว้เพื่อแก้ Ctrl กับล้อเมาส์เพื่อซูม").into(),
        };
        let tx = a.x + a.w + 8.0 * s;
        ui.text(r(tx, fy, (x - tx - 8.0 * s).max(1.0), fh), &tip, 12.5, false, t.muted, Align::Left);
    }

    fn draw_props(&self, ui: &mut Ui, mut x: f32, y: f32) {
        let (s, t) = (self.s, ui.t);
        if self.tool == Tool::Crop {
            x = ui.button(x, y, tr("Apply crop", "ใช้ส่วนนี้"), Act::CropApply, true, true);
            x = ui.button(x, y, tr("Whole picture", "คืนภาพเต็ม"), Act::CropReset, true, false);
            ui.button(x, y, tr("Cancel", "ยกเลิก"), Act::CropCancel, true, false);
            return;
        }
        ui.tap(r(x, y, 34.0 * s, 32.0 * s), Glyph::Dropper, Act::Pick, true, self.picking);
        x += 38.0 * s;
        let Some(k) = self.active_kind() else { return };
        let (cur, width, font) = self.active_style();
        let mid = y + 16.0 * s;
        if k != Kind::Blur {
            let set: &[u32] = if k == Kind::Highlight { &MARKERS } else { &COLORS };
            // A colour that came from the picture gets a place of its own.
            let own = (!set.contains(&cur)).then_some(cur);
            for &c in own.iter().chain(set) {
                let a = r(x, y + 2.0 * s, 28.0 * s, 28.0 * s);
                let chip = if c == cur { 7.0 } else if ui.over(a) { 5.0 } else { 6.0 };
                if c == cur {
                    ui.frame(a.grow(-3.0 * s), t.text, 1.8 * s, 6.0);
                }
                let chip = a.grow(-chip * s);
                ui.fill(chip, c, if c == cur { 3.0 } else { 4.0 });
                // Black on black and white on white still need an outline.
                if c == 0x111111 || c == 0xFFFFFF {
                    ui.frame(chip, t.off, 1.0, if c == cur { 3.0 } else { 4.0 });
                }
                ui.hots.push((a, Act::Color(c)));
                x += 28.0 * s;
            }
            x = ui.vline(x + 2.0 * s, y + 4.0 * s, 24.0 * s) + 2.0 * s;
        }
        let sized = matches!(k, Kind::Text | Kind::Callout | Kind::Step);
        if sized || k == Kind::Blur {
            let opts: Vec<(String, bool, Act)> = if sized {
                FONTS.iter().map(|&f| (format!("{f:.0}"), f == font, Act::Font(f))).collect()
            } else {
                let names = [tr("Light", "เบลอน้อย"), tr("Medium", "ปานกลาง"), tr("Strong", "มาก")];
                BLURS.iter().zip(names).map(|(&b, n)| (n.into(), b == width, Act::Width(b))).collect()
            };
            for (label, on, act) in opts {
                let a = r(x, y + 2.0 * s, ui.width(&label, 13.0, on) + 20.0 * s, 28.0 * s);
                let c = ui.state(a, true, on);
                ui.text(a, &label, 13.0, on, c, Align::Center);
                ui.hots.push((a, act));
                x += a.w + 2.0 * s;
            }
        } else if k != Kind::Highlight {
            for w in WIDTHS {
                let a = r(x, y + 2.0 * s, 36.0 * s, 28.0 * s);
                let c = ui.state(a, true, w == width);
                let th = (w * 0.65).max(1.6) * s;
                ui.fill(r(a.x + 9.0 * s, mid - th / 2.0, 18.0 * s, th), c, 99.0);
                ui.hots.push((a, Act::Width(w)));
                x += 38.0 * s;
            }
        }
        if self.sel.is_some() && matches!(self.drag, Drag::None) {
            x = ui.vline(x, y + 4.0 * s, 24.0 * s);
            ui.tap(r(x, y, 34.0 * s, 32.0 * s), Glyph::Bin, Act::Delete, true, false);
        }
    }

    fn draw_canvas(&mut self, rt: &ID2D1RenderTarget, t: &'static Theme) -> Result<()> {
        let (s, c) = (self.s, self.canvas());
        unsafe {
            // Dot grid, one small tile repeated.
            let n = (20.0 * s).round().max(8.0) as u32;
            let mut tile = Image::new(n, n);
            let rgb = |p: &mut [u8], c: u32| p[..3].copy_from_slice(&c.to_le_bytes()[..3]);
            tile.px.chunks_exact_mut(4).for_each(|p| rgb(p, t.canvas));
            let d = (s.round() as u32).max(1);
            for q in 0..d * d {
                let at = ((n / 2 + q / d) * n + n / 2 + q % d) as usize * 4;
                rgb(&mut tile.px[at..at + 4], t.dot);
            }
            let wrap = D2D1_BITMAP_BRUSH_PROPERTIES { extendModeX: D2D1_EXTEND_MODE_WRAP, extendModeY: D2D1_EXTEND_MODE_WRAP, interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR };
            rt.FillRectangle(&rf(c), &rt.CreateBitmapBrush(&bitmap(rt, &tile)?, Some(&wrap), None)?);

            let b = rt.CreateSolidColorBrush(&color(0), None)?;
            let words = |t: &str, size: f32, bold: bool, y: f32, ink: u32| -> Result<()> {
                let l = self.gfx.layout(t, size * s, bold, c.w)?;
                l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                b.SetColor(&color(ink));
                rt.DrawTextLayout(v(c.x, y), &l, &b, D2D1_DRAW_TEXT_OPTIONS_NONE);
                Ok(())
            };
            if let Some(k) = self.screen() {
                // Shown until playback starts, and around the picture.
                rt.PushAxisAlignedClip(&rf(c), D2D1_ANTIALIAS_MODE_ALIASED);
                b.SetColor(&color(t.line));
                rt.FillRectangle(&rf(k.grow(1.0)), &b);
                b.SetColor(&color(0));
                rt.FillRectangle(&rf(k), &b);
                rt.PopAxisAlignedClip();
                return Ok(());
            }
            let Some(img) = &self.img else {
                let y = c.y + c.h * 0.4;
                words(&jab_core::keys::hint(&jab_core::settings::Settings::load()), 22.0, true, y, t.text)?;
                words(tr("Or pick one from the library on the right, or drop a PNG or MP4 here", "หรือเลือกจากคลังทางขวา ลากไฟล์ PNG หรือ MP4 มาวางก็ได้"), 14.0, false, y + 42.0 * s, t.muted)?;
                return Ok(());
            };
            if self.base.is_none() {
                self.base = Some(bitmap(rt, img)?);
            }
            let base = self.base.clone().expect("made above");
            let (o, z, view) = (self.origin(), self.scale(), self.view());
            rt.PushAxisAlignedClip(&rf(c), D2D1_ANTIALIAS_MODE_ALIASED);
            // Hairline so a white picture does not melt into a light canvas.
            let edge = Rc::of(self.to_screen(pt(view.x, view.y)), self.to_screen(pt(view.x + view.w, view.y + view.h)));
            b.SetColor(&color(t.line));
            rt.DrawRectangle(&rf(edge.grow(0.5)), &b, 1.0, None);
            rt.SetTransform(&view_matrix(z, o.x, o.y));
            rt.PushAxisAlignedClip(&rf(view), D2D1_ANTIALIAS_MODE_ALIASED);
            if view.with(self.full()) != self.full() {
                b.SetColor(&color(0xFFFFFF));
                rt.FillRectangle(&rf(view), &b);
            }
            let mode = if z >= 1.5 { D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else { D2D1_BITMAP_INTERPOLATION_MODE_LINEAR };
            rt.DrawBitmap(&base, None, 1.0, mode, None);
            let done = self.gfx.items(rt, img, &self.doc, &mut self.patches, self.editing);
            rt.PopAxisAlignedClip();
            rt.SetTransform(&view_matrix(1.0, 0.0, 0.0));

            // White inside black, so handles show on any picture.
            let knob = |p: Pt| {
                let q = r(p.x.round(), p.y.round(), 0.0, 0.0);
                b.SetColor(&color(0));
                rt.FillRectangle(&rf(q.grow(5.5 * s)), &b);
                b.SetColor(&color(0xFFFFFF));
                rt.FillRectangle(&rf(q.grow(4.0 * s)), &b);
            };
            let outline = |q: Rc| {
                b.SetColor(&color(0));
                rt.DrawRectangle(&rf(q), &b, 3.0 * s, None);
                b.SetColor(&color(0xFFFFFF));
                rt.DrawRectangle(&rf(q), &b, 1.2 * s, None);
            };
            let pulled = match self.drag {
                Drag::Edge { now, .. } => Some((pt(now.x, now.y), pt(now.x + now.w, now.y + now.h))),
                _ => None,
            };
            if self.tool != Tool::Crop {
                // Marks just outside the picture: its edges can be pulled.
                let e = pulled.map_or(edge, |k| Rc::of(self.to_screen(k.0), self.to_screen(k.1))).grow(4.0 * s);
                let (w, long) = (3.0 * s, (e.w.min(e.h) / 5.0).clamp(6.0 * s, 26.0 * s));
                b.SetColor(&color(t.muted));
                let mark = |x: f32, y: f32, w: f32, h: f32| rt.FillRectangle(&rf(r(x.round(), y.round(), w, h)), &b);
                let c = e.center();
                for (x, right) in [(e.x, false), (e.x + e.w, true)] {
                    let x = if right { x } else { x - w };
                    mark(x, c.y - long / 2.0, w, long);
                    for (y, low) in [(e.y, false), (e.y + e.h, true)] {
                        let half = long * 0.6;
                        mark(x, if low { y + w - half } else { y - w }, w, half);
                        mark(if right { x + w - half } else { x }, if low { y } else { y - w }, half, w);
                    }
                }
                for y in [e.y - w, e.y + e.h] {
                    mark(c.x - long / 2.0, y, long, w);
                }
            }
            if self.tool == Tool::Crop || pulled.is_some() {
                let (p, q) = pulled.unwrap_or(self.crop);
                let (p, q) = (self.to_screen(p), self.to_screen(q));
                let k = Rc::of(p, q);
                b.SetColor(&D2D1_COLOR_F { a: 0.62, ..color(0) });
                let (r2, b2) = (c.x + c.w, c.y + c.h);
                for a in [
                    r(c.x, c.y, c.w, k.y - c.y),
                    r(c.x, k.y + k.h, c.w, b2 - k.y - k.h),
                    r(c.x, k.y, k.x - c.x, k.h),
                    r(k.x + k.w, k.y, r2 - k.x - k.w, k.h),
                ] {
                    if a.w > 0.0 && a.h > 0.0 {
                        rt.FillRectangle(&rf(a), &b);
                    }
                }
                outline(k);
                if pulled.is_some() {
                    self.draw_toast(rt, t)?;
                    rt.PopAxisAlignedClip();
                    return done;
                }
                b.SetColor(&D2D1_COLOR_F { a: 0.45, ..color(0xFFFFFF) });
                for n in [1.0, 2.0] {
                    let (x, y) = ((k.x + k.w * n / 3.0).round(), (k.y + k.h * n / 3.0).round());
                    rt.FillRectangle(&rf(r(x, k.y, 1.0, k.h)), &b);
                    rt.FillRectangle(&rf(r(k.x, y, k.w, 1.0)), &b);
                }
                for p in [p, q, pt(q.x, p.y), pt(p.x, q.y)] {
                    knob(p);
                }
            } else if let Some(i) = self.sel.and_then(|i| self.doc.get(i)).filter(|_| self.editing.is_none()) {
                if !matches!(i.kind, Kind::Arrow | Kind::Line) {
                    let q = i.bounds();
                    let (p, q) = (self.to_screen(pt(q.x, q.y)), self.to_screen(pt(q.x + q.w, q.y + q.h)));
                    outline(Rc::of(p, q).grow(4.0 * s));
                }
                for (_, p) in self.grips(i) {
                    knob(p);
                }
            }
            self.draw_toast(rt, t)?;
            rt.PopAxisAlignedClip();
            done
        }
    }

    /// A short message over the canvas, or over the controls of a video, which would hide it.
    fn draw_toast(&self, rt: &ID2D1RenderTarget, t: &'static Theme) -> Result<()> {
        let (s, c) = (self.s, self.canvas());
        unsafe {
            let b = rt.CreateSolidColorBrush(&color(0), None)?;
            if let Some((msg, _)) = &self.toast {
                let l = self.gfx.layout(msg, 13.5 * s, true, c.w)?;
                let mut m = DWRITE_TEXT_METRICS::default();
                l.GetMetrics(&mut m)?;
                let (w, h) = (m.width + 32.0 * s, 38.0 * s);
                let up = if self.clip.is_some() { 74.0 } else { 18.0 };
                let a = r((c.x + (c.w - w) / 2.0).round(), (c.y + c.h - h - up * s).round(), w, h);
                let k = 8.0 * s;
                b.SetColor(&color(t.text));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(a), radiusX: k, radiusY: k }, &b);
                b.SetColor(&color(t.bar));
                rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(a), radiusX: k, radiusY: k }, &b, 1.0, None);
                rt.DrawTextLayout(v(a.x + 16.0 * s, a.y + (h - m.height) / 2.0), &l, &b, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        }
        Ok(())
    }

    /// Controls and film strip of a video.
    fn draw_time(&mut self, ui: &mut Ui) {
        let (s, t, c, f) = (self.s, ui.t, self.canvas(), self.film());
        let Some(k) = &self.clip else { return };
        ui.fill(r(c.x, c.y + c.h - TIME * s, c.w, TIME * s), t.bar, 0.0);
        ui.fill(r(c.x, c.y + c.h - TIME * s, c.w, 1.0), t.line, 0.0);
        let y = c.y + c.h - TIME * s + 11.0 * s;
        ui.tap(r(f.x, y, 36.0 * s, 32.0 * s), if k.playing { Glyph::Pause } else { Glyph::Play }, Act::Play, true, false);
        let now = clip::clock(k.at);
        let nw = ui.width("0:00.0", 14.0, true).max(ui.width(&now, 14.0, true));
        ui.text(r(f.x + 46.0 * s, y, nw + 4.0, 32.0 * s), &now, 14.0, true, t.text, Align::Left);
        let all = match k.cuts.is_empty() {
            true => format!("/ {}", clip::clock(k.info.len)),
            false => format!("/ {}   {} {}", clip::clock(k.info.len), clip::clock(k.left()), tr("after cuts", "หลังตัด")),
        };
        let aw = ui.width(&all, 13.0, false);
        ui.text(r(f.x + 54.0 * s + nw, y, aw + 4.0, 32.0 * s), &all, 13.0, false, t.muted, Align::Left);

        // Right side: what can be done now.
        let mut rows: Vec<(String, Act, bool)> = vec![];
        if let Some(j) = &k.job {
            rows.push((tr("Stop", "หยุด").into(), Act::StopJob, false));
            let what = match j.goal {
                Goal::Frame => tr("Saving the frame", "กำลังบันทึกเฟรม").to_string(),
                Goal::Save => format!("{} {}%", tr("Saving", "กำลังบันทึก"), j.percent()),
                Goal::Copy(_) => format!("{} {}%", tr("Preparing the copy", "กำลังเตรียมไฟล์"), j.percent()),
            };
            let x = f.x + f.w - ui.width(tr("Stop", "หยุด"), 13.0, false) - 36.0 * s;
            let ww = ui.width(&what, 13.0, true) + 4.0;
            ui.text(r(x - ww, y, ww, 32.0 * s), &what, 13.0, true, t.text, Align::Left);
        } else {
            rows.push((tr("Save frame", "บันทึกเฟรม").into(), Act::SaveFrame, false));
            if let Some(e) = k.sel {
                rows.push((tr("Keep only this", "เก็บเฉพาะช่วงนี้").into(), Act::KeepOnly, false));
                rows.push((format!("{} {}", tr("Cut out", "ตัดทิ้ง"), clip::clock(e.1 - e.0)), Act::CutOut, true));
            } else if k.here_is_cut() {
                rows.push((tr("Bring back", "เอาช่วงนี้คืน").into(), Act::BringBack, true));
            }
        }
        let wide: f32 = rows.iter().map(|x| ui.width(&x.0, 13.0, x.2) + 28.0 * s).sum();
        let mut x = f.x + f.w - wide + 4.0 * s;
        for (label, act, strong) in rows {
            x = ui.button(x, y, &label, act, true, strong);
        }

        // Film strip. The outline keeps its length readable when the pictures are black.
        ui.fill(f.grow(1.0), t.off, 0.0);
        ui.fill(f, t.canvas, 0.0);
        let n = k.film.len().max(1);
        let cell = f.w / n as f32;
        unsafe { ui.rt.PushAxisAlignedClip(&rf(f), D2D1_ANTIALIAS_MODE_ALIASED) };
        let mut made = vec![];
        for (n, i) in k.film.iter().enumerate() {
            let Some(i) = i else { continue };
            let Some(b) = k.shown[n].clone().or_else(|| bitmap(ui.rt, i).ok()) else { continue };
            // Fill the cell, cutting the sides or the top and bottom.
            let z = (cell / i.w as f32).max(f.h / i.h as f32);
            let (w, h) = (cell / z, f.h / z);
            let from = r((i.w as f32 - w) / 2.0, (i.h as f32 - h) / 2.0, w, h);
            let to = r(f.x + n as f32 * cell, f.y, cell, f.h);
            unsafe { ui.rt.DrawBitmap(&b, Some(&rf(to)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, Some(&rf(from))) };
            made.push((n, b));
        }
        for &(a, b) in &k.cuts {
            // Struck out: covered, with slanted lines.
            let q = r(self.x_of(a), f.y, (self.x_of(b) - self.x_of(a)).max(1.0), f.h);
            unsafe {
                ui.rt.PushAxisAlignedClip(&rf(q), D2D1_ANTIALIAS_MODE_ALIASED);
                let ink = ui.ink(t.bar).clone();
                ink.SetOpacity(0.86);
                ui.rt.FillRectangle(&rf(q), &ink);
                ink.SetOpacity(1.0);
                let ink = ui.ink(t.off).clone();
                let mut x = q.x - q.h;
                while x < q.x + q.w {
                    ui.gfx.line(ui.rt, v(x, q.y + q.h), v(x + q.h, q.y), &ink, 1.2 * s);
                    x += 9.0 * s;
                }
                ui.rt.PopAxisAlignedClip();
            }
        }
        unsafe { ui.rt.PopAxisAlignedClip() };
        let line = |x: f32, half: f32, over: f32| {
            ui.fill(r((x - half).round() - 1.0, f.y - over - 1.0, half * 2.0 + 2.0, f.h + over * 2.0 + 2.0), t.bar, half + 1.0);
            ui.fill(r((x - half).round(), f.y - over, half * 2.0, f.h + over * 2.0), t.text, half);
        };
        if let Some((a, b)) = k.sel {
            let (a, b) = (self.x_of(a), self.x_of(b));
            let q = r(a, f.y, b - a, f.h);
            ui.frame(q, t.bar, 5.0 * s, 0.0);
            ui.frame(q, t.text, 2.5 * s, 0.0);
            for x in [a, b] {
                line(x, 3.0 * s, 3.0 * s);
            }
        }
        line(self.x_of(k.at), 1.0 * s, 7.0 * s);
        if let Some(k) = &mut self.clip {
            for (n, b) in made {
                k.shown[n] = Some(b);
            }
        }
    }

    fn draw_library(&mut self, ui: &mut Ui) -> Result<()> {
        if !self.library {
            return Ok(());
        }
        let (s, t, a, rt) = (self.s, ui.t, self.strip(), ui.rt);
        let list: Vec<_> = self.shown().into_iter().cloned().collect();
        let row = ROW * s;
        let first = (self.scroll / row) as usize;
        let count = (a.h / row) as usize + 2;
        for e in list.iter().skip(first).take(count) {
            if !self.thumbs.contains_key(&e.path) && self.asked.insert(e.path.clone()) {
                let _ = self.ask.send(e.path.clone());
            }
        }
        let top = TOP * s;
        ui.fill(r(a.x, top, a.w, a.y + a.h - top), t.bar, 0.0);
        ui.fill(r(a.x, top, 1.0, a.y + a.h - top), t.line, 0.0);
        let day = self.day.as_ref().map_or(tr("All days", "ทุกวัน").into(), |d| nice_day(d));
        ui.button(a.x + 5.0 * s, top + 6.0 * s, &format!("{day}  ▾"), Act::DayMenu, !self.entries.is_empty(), false);
        ui.tap(r(a.x + a.w - 44.0 * s, top + 6.0 * s, 34.0 * s, 32.0 * s), Glyph::Folder, Act::Folder, true, false);
        unsafe { rt.PushAxisAlignedClip(&rf(a), D2D1_ANTIALIAS_MODE_ALIASED) };
        for (n, e) in list.iter().enumerate().skip(first).take(count) {
            let y = a.y + 4.0 * s + n as f32 * row - self.scroll;
            let b = r((a.x + 16.0 * s).round(), y.round(), THUMB_W * s, THUMB_H * s);
            ui.fill(b, t.canvas, 6.0);
            if let Some(th) = self.thumbs.get_mut(&e.path) {
                if th.bmp.is_none() {
                    th.bmp = th.img.as_ref().and_then(|i| bitmap(rt, i).ok());
                }
                match (&th.bmp, &th.img) {
                    (Some(bmp), Some(i)) => {
                        let z = (b.w / i.w as f32).min(b.h / i.h as f32);
                        let (w, h) = (i.w as f32 * z, i.h as f32 * z);
                        let to = r((b.x + (b.w - w) / 2.0).round(), (b.y + (b.h - h) / 2.0).round(), w, h);
                        unsafe { rt.DrawBitmap(bmp, Some(&rf(to)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) }
                    }
                    _ => ui.text(b, tr("Cannot open", "เปิดไม่ได้"), 12.0, false, t.muted, Align::Center),
                }
            }
            if e.video && self.thumbs.get(&e.path).is_none_or(|t| t.img.is_some()) {
                // A badge, readable on any picture.
                let (c, k) = (b.center(), 7.0 * s);
                ui.fill(r(c.x - 16.0 * s, c.y - 16.0 * s, 32.0 * s, 32.0 * s), t.text, 99.0);
                let play: [Vector2; 3] = [v(c.x - k * 0.7, c.y - k), v(c.x + k, c.y), v(c.x - k * 0.7, c.y + k)];
                if let Ok(g) = self.gfx.polygon(&play) {
                    unsafe { rt.FillGeometry(&g, ui.ink(t.bar), None) }
                }
            }
            let current = self.path.as_deref() == Some(&*e.path);
            if current {
                ui.frame(b.grow(3.0 * s), t.text, 2.0 * s, 6.0);
            } else if ui.over(b) && a.has(self.mouse) {
                ui.frame(b.grow(3.0 * s), t.off, 1.0 * s, 6.0);
            }
            let label = r(b.x, b.y + b.h + 5.0 * s, b.w, 20.0 * s);
            ui.text(label, &e.time, 12.0, current, if current { t.text } else { t.muted }, Align::Left);
            if self.day.is_none() {
                ui.text(label, &nice_day(&e.day), 12.0, false, t.muted, Align::Right);
            }
            let (y0, y1) = (b.y.max(a.y), (b.y + b.h + 24.0 * s).min(a.y + a.h));
            if y1 > y0 {
                ui.hots.push((r(b.x, y0, b.w, y1 - y0), Act::Open(n)));
            }
        }
        unsafe { rt.PopAxisAlignedClip() };
        Ok(())
    }
}

/// 20261225 -> 25 Dec 2026
pub fn nice_day(d: &str) -> String {
    const M: [&str; 12] = ["ม.ค.", "ก.พ.", "มี.ค.", "เม.ย.", "พ.ค.", "มิ.ย.", "ก.ค.", "ส.ค.", "ก.ย.", "ต.ค.", "พ.ย.", "ธ.ค."];
    const E: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let names = if lang::thai_on() { M } else { E };
    let n = |a: usize, b: usize| d.get(a..b).and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
    format!("{} {} {}", n(6, 8), n(4, 6).checked_sub(1).and_then(|m| names.get(m)).unwrap_or(&"?"), n(0, 4))
}
