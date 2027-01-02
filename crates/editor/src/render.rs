//! Draws the picture and its annotations. The window and the exported file use this same code,
//! so what is copied or saved always matches what is on screen.
use jab_core::{
    doc::{Doc, Item, Kind, Rc},
    image::Image,
};
use std::collections::HashMap;
use windows::{
    core::*,
    Win32::{
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Imaging::*,
        },
        System::Com::*,
    },
};
use windows_numerics::{Matrix3x2, Vector2};

pub const PAD: f32 = 10.0;

pub fn v(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}
pub fn rf(r: Rc) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }
}
pub fn color(rgb: u32) -> D2D1_COLOR_F {
    let c = |s: u32| ((rgb >> s) & 255) as f32 / 255.0;
    D2D1_COLOR_F { r: c(16), g: c(8), b: c(0), a: 1.0 }
}
/// Black or white, whichever reads better on this colour.
pub fn ink_on(rgb: u32) -> u32 {
    let l = ((rgb >> 16) & 255) * 299 + ((rgb >> 8) & 255) * 587 + (rgb & 255) * 114;
    if l > 160_000 { 0x111111 } else { 0xFFFFFF }
}
pub fn view_matrix(zoom: f32, dx: f32, dy: f32) -> Matrix3x2 {
    Matrix3x2 { M11: zoom, M12: 0.0, M21: 0.0, M22: zoom, M31: dx, M32: dy }
}

#[derive(Clone)]
pub struct Gfx {
    pub d2d: ID2D1Factory,
    pub dw: IDWriteFactory,
    pub round: ID2D1StrokeStyle,
}

/// Blur and highlight areas are computed from the original pixels and kept until they change.
#[derive(Default)]
pub struct Patches(HashMap<u32, ([u32; 6], ID2D1Bitmap)>);

fn target_props() -> D2D1_RENDER_TARGET_PROPERTIES {
    D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        ..Default::default()
    }
}

pub fn bitmap(rt: &ID2D1RenderTarget, img: &Image) -> Result<ID2D1Bitmap> {
    let p = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    unsafe { rt.CreateBitmap(D2D_SIZE_U { width: img.w, height: img.h }, Some(img.px.as_ptr() as _), img.w * 4, &p) }
}

impl Gfx {
    pub fn new() -> Result<Gfx> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let round = d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 1.0,
                    ..Default::default()
                },
                None,
            )?;
            Ok(Gfx { d2d, dw: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?, round })
        }
    }

    pub fn window_target(&self, h: windows::Win32::Foundation::HWND, w: u32, hgt: u32) -> Result<ID2D1HwndRenderTarget> {
        let mut p = target_props();
        p.pixelFormat.alphaMode = D2D1_ALPHA_MODE_IGNORE;
        // Measured on an RTX 3080: drawing on the CPU takes 5 ms a frame against 3 ms, but the first
        // frame is 7 times faster, memory is 28 MB instead of 73, the process ends in 0.1 s instead
        // of 4, and a graphics driver reset cannot freeze the window.
        p.r#type = D2D1_RENDER_TARGET_TYPE_SOFTWARE;
        unsafe {
            self.d2d.CreateHwndRenderTarget(
                &p,
                &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd: h,
                    pixelSize: D2D_SIZE_U { width: w.max(1), height: hgt.max(1) },
                    presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                },
            )
        }
    }

    pub fn layout(&self, text: &str, size: f32, bold: bool, max_w: f32) -> Result<IDWriteTextLayout> {
        unsafe {
            let weight = if bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
            let f = self.dw.CreateTextFormat(jab_core::win::ui_face(), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size.max(1.0), w!("th-TH"))?;
            let t: Vec<u16> = text.encode_utf16().collect();
            self.dw.CreateTextLayout(&t, &f, max_w.max(1.0), 100_000.0)
        }
    }

    pub fn measure(&self, text: &str, size: f32, bold: bool, max_w: f32) -> (f32, f32) {
        let mut m = DWRITE_TEXT_METRICS::default();
        if let Ok(l) = self.layout(text, size, bold, max_w) {
            let _ = unsafe { l.GetMetrics(&mut m) };
        }
        (m.widthIncludingTrailingWhitespace, m.height)
    }

    pub fn polygon(&self, pts: &[Vector2]) -> Result<ID2D1PathGeometry> {
        unsafe {
            let g = self.d2d.CreatePathGeometry()?;
            let s = g.Open()?;
            s.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
            s.AddLines(&pts[1..]);
            s.EndFigure(D2D1_FIGURE_END_CLOSED);
            s.Close()?;
            Ok(g)
        }
    }

    pub fn line(&self, rt: &ID2D1RenderTarget, a: Vector2, b: Vector2, brush: &ID2D1SolidColorBrush, w: f32) {
        unsafe { rt.DrawLine(a, b, brush, w, &self.round) }
    }

    pub fn arrow(&self, rt: &ID2D1RenderTarget, a: Vector2, b: Vector2, brush: &ID2D1SolidColorBrush, w: f32) -> Result<()> {
        let (dx, dy) = (b.X - a.X, b.Y - a.Y);
        let len = dx.hypot(dy);
        if len < 0.5 {
            return Ok(());
        }
        let (ux, uy) = (dx / len, dy / len);
        let head = (w * 3.6 + 6.0).min(len * 0.8);
        let half = head * 0.52;
        let at = |along: f32, side: f32| v(a.X + ux * along - uy * side, a.Y + uy * along + ux * side);
        let neck = len - head * 0.86;
        // The shaft widens towards the head, which reads as direction even when small.
        let g = self.polygon(&[
            at(0.0, w * 0.22),
            at(neck, w * 0.5),
            at(len - head, half),
            at(len, 0.0),
            at(len - head, -half),
            at(neck, -w * 0.5),
            at(0.0, -w * 0.22),
        ])?;
        unsafe {
            rt.FillGeometry(&g, brush, None);
            rt.DrawGeometry(&g, brush, w * 0.18, &self.round);
        }
        Ok(())
    }

    fn patch(&self, rt: &ID2D1RenderTarget, img: &Image, i: &Item, patches: &mut Patches) -> Result<Option<(ID2D1Bitmap, Rc)>> {
        let r = i.rect();
        let (x, y) = (r.x.floor() as i32, r.y.floor() as i32);
        let (x1, y1) = ((r.x + r.w).ceil() as i32, (r.y + r.h).ceil() as i32);
        let Some(c) = img.clip(x, y, x1 - x, y1 - y) else { return Ok(None) };
        let area = Rc { x: c.0 as f32, y: c.1 as f32, w: c.2 as f32, h: c.3 as f32 };
        let key = [c.0, c.1, c.2, c.3, i.color, i.width.to_bits()];
        if let Some((k, b)) = patches.0.get(&i.id) {
            if *k == key {
                return Ok(Some((b.clone(), area)));
            }
        }
        let Some(src) = img.crop(c.0 as i32, c.1 as i32, c.2 as i32, c.3 as i32) else { return Ok(None) };
        let done = if i.kind == Kind::Blur { src.obscure(i.width as u32) } else { src.multiply(i.color) };
        let b = bitmap(rt, &done)?;
        patches.0.insert(i.id, (key, b.clone()));
        Ok(Some((b, area)))
    }

    /// `rt` must already carry the image-to-target transform. `editing` is drawn without its text.
    pub fn items(&self, rt: &ID2D1RenderTarget, img: &Image, doc: &Doc, patches: &mut Patches, editing: Option<u32>) -> Result<()> {
        unsafe {
            let brush = rt.CreateSolidColorBrush(&color(0), None)?;
            for i in &doc.items {
                brush.SetColor(&color(i.color));
                let r = i.rect();
                match i.kind {
                    Kind::Blur | Kind::Highlight => {
                        if let Some((b, area)) = self.patch(rt, img, i, patches)? {
                            rt.DrawBitmap(&b, Some(&rf(area)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                        }
                    }
                    Kind::Line => self.line(rt, v(i.a.x, i.a.y), v(i.b.x, i.b.y), &brush, i.width),
                    Kind::Arrow => self.arrow(rt, v(i.a.x, i.a.y), v(i.b.x, i.b.y), &brush, i.width)?,
                    Kind::Rect => {
                        let k = (i.width * 0.9).min(r.w.min(r.h) / 2.0);
                        rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(r), radiusX: k, radiusY: k }, &brush, i.width, None);
                    }
                    Kind::Ellipse => {
                        let c = r.center();
                        rt.DrawEllipse(&D2D1_ELLIPSE { point: v(c.x, c.y), radiusX: r.w / 2.0, radiusY: r.h / 2.0 }, &brush, i.width, None);
                    }
                    Kind::Step => {
                        let k = i.step_radius();
                        let e = D2D1_ELLIPSE { point: v(i.a.x, i.a.y), radiusX: k, radiusY: k };
                        rt.FillEllipse(&e, &brush);
                        brush.SetColor(&color(ink_on(i.color)));
                        let ring = (k * 0.11).max(1.5);
                        rt.DrawEllipse(&D2D1_ELLIPSE { radiusX: k - ring, radiusY: k - ring, ..e }, &brush, ring, None);
                        let l = self.layout(&doc.step_number(i.id).to_string(), i.font, true, k * 4.0)?;
                        let mut m = DWRITE_TEXT_METRICS::default();
                        l.GetMetrics(&mut m)?;
                        rt.DrawTextLayout(v(i.a.x - m.width / 2.0, i.a.y - m.height / 2.0), &l, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
                    }
                    Kind::Text => {
                        if editing != Some(i.id) {
                            let l = self.layout(&i.text, i.font, true, 100_000.0)?;
                            rt.DrawTextLayout(v(i.a.x, i.a.y), &l, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
                        }
                    }
                    Kind::Callout => {
                        let (c, tip) = (r.center(), i.tip);
                        let (dx, dy) = (tip.x - c.x, tip.y - c.y);
                        let len = dx.hypot(dy);
                        if len > 1.0 && !r.has(tip) {
                            let half = (r.w.min(r.h) * 0.22).clamp(4.0, 40.0);
                            let (nx, ny) = (-dy / len * half, dx / len * half);
                            let g = self.polygon(&[v(c.x + nx, c.y + ny), v(tip.x, tip.y), v(c.x - nx, c.y - ny)])?;
                            rt.FillGeometry(&g, &brush, None);
                        }
                        let k = (r.h * 0.18).clamp(4.0, 16.0);
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(r), radiusX: k, radiusY: k }, &brush);
                        if editing != Some(i.id) {
                            brush.SetColor(&color(ink_on(i.color)));
                            let l = self.layout(&i.text, i.font, true, (r.w - PAD * 2.0).max(i.font))?;
                            l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                            let mut m = DWRITE_TEXT_METRICS::default();
                            l.GetMetrics(&mut m)?;
                            rt.DrawTextLayout(v(r.x + PAD, r.y + (r.h - m.height) / 2.0), &l, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Flatten to a finished picture: crop, annotations and output size applied.
    pub fn export(&self, img: &Image, doc: &Doc) -> Result<Image> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let view = doc.view(img.w, img.h);
            let (w, h) = ((view.w.round() as u32).max(1), (view.h.round() as u32).max(1));
            let bmp = wic.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let rt = self.d2d.CreateWicBitmapRenderTarget(&bmp, &target_props())?;
            rt.BeginDraw();
            // Room added around the picture is white.
            rt.Clear(Some(&color(0xFFFFFF)));
            rt.SetTransform(&view_matrix(1.0, -view.x.round(), -view.y.round()));
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let base = bitmap(&rt, img)?;
            rt.DrawBitmap(&base, None, 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
            let drawn = self.items(&rt, img, doc, &mut Patches::default(), None);
            rt.EndDraw(None, None)?;
            drawn?;
            let mut out = Image::new(w, h);
            bmp.CopyPixels(std::ptr::null(), w * 4, &mut out.px)?;
            out.px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
            let (ow, oh) = doc.out_size(img.w, img.h);
            Ok(out.resize(ow, oh))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jab_core::doc::pt;

    fn setup() -> Gfx {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        Gfx::new().unwrap()
    }
    fn item(kind: Kind, a: (f32, f32), b: (f32, f32), text: &str) -> Item {
        Item { id: 1, kind, a: pt(a.0, a.1), b: pt(b.0, b.1), tip: pt(10.0, 190.0), color: 0xE5383B, width: 6.0, font: 24.0, text: text.into() }
    }
    fn at(i: &Image, x: u32, y: u32) -> [u8; 3] {
        let n = ((y * i.w + x) * 4) as usize;
        [i.px[n + 2], i.px[n + 1], i.px[n]]
    }

    #[test]
    fn untouched_picture_exports_unchanged() {
        let mut img = Image::new(120, 80);
        for (n, p) in img.px.chunks_exact_mut(4).enumerate() {
            p[0] = n as u8;
            p[2] = (n / 120) as u8;
        }
        assert_eq!(setup().export(&img, &Doc::default()).unwrap(), img);
    }

    #[test]
    fn room_added_around_the_picture_is_white_and_can_be_drawn_on() {
        let mut img = Image::new(40, 30);
        img.px.chunks_exact_mut(4).for_each(|p| p.copy_from_slice(&[10, 20, 30, 255]));
        let mut i = item(Kind::Line, (-15.0, -8.0), (30.0, -8.0), "");
        i.width = 4.0;
        let o = setup().export(&img, &Doc { crop: Some(Rc { x: -20.0, y: -15.0, w: 80.0, h: 50.0 }), items: vec![i], ..Default::default() }).unwrap();
        assert_eq!((o.w, o.h), (80, 50));
        for (x, y, want) in [(2, 2, [255; 3]), (20, 15, [30, 20, 10]), (59, 44, [30, 20, 10]), (60, 44, [255; 3]), (59, 45, [255; 3]), (30, 7, [0xE5, 0x38, 0x3B])] {
            assert_eq!(at(&o, x, y), want, "at {x}, {y}");
        }
    }

    #[test]
    fn every_tool_draws_something() {
        let (g, img) = (setup(), Image::new(300, 200));
        for k in [Kind::Arrow, Kind::Line, Kind::Rect, Kind::Ellipse, Kind::Text, Kind::Callout, Kind::Step, Kind::Highlight] {
            let d = Doc { items: vec![item(k, (60.0, 50.0), (220.0, 120.0), "กดปุ่มนี้")], ..Default::default() };
            let o = g.export(&img, &d).unwrap();
            assert!(o.px.iter().zip(&img.px).any(|(a, b)| a != b), "{k:?} drew nothing");
            assert_eq!(at(&o, 299, 0), [255, 255, 255], "{k:?} drew outside its area");
        }
    }

    #[test]
    fn blur_hides_and_stays_inside_its_box() {
        let mut img = Image::new(100, 100);
        for (n, p) in img.px.chunks_exact_mut(4).enumerate() {
            p[..3].fill(if n % 2 == 0 { 0 } else { 255 });
        }
        let mut i = item(Kind::Blur, (20.0, 20.0), (84.0, 84.0), "");
        i.width = 16.0;
        let o = setup().export(&img, &Doc { items: vec![i], ..Default::default() }).unwrap();
        assert!((110..=145).contains(&at(&o, 50, 50)[0]));
        assert_eq!(at(&o, 10, 10), at(&img, 10, 10));
    }

    #[test]
    fn crop_and_scale_apply_together() {
        let d = Doc { crop: Some(Rc { x: 50.0, y: 50.0, w: 100.0, h: 60.0 }), scale: 50, items: vec![item(Kind::Highlight, (50.0, 50.0), (150.0, 110.0), "")], ..Default::default() };
        let o = setup().export(&Image::new(300, 200), &d).unwrap();
        assert_eq!((o.w, o.h), (50, 30));
        assert_eq!(at(&o, 25, 15), [0xE5, 0x38, 0x3B]);
    }

    #[test]
    fn thai_marks_do_not_widen_text() {
        // Vowels and tone marks sit above the consonant, so they add no width when shaped correctly.
        let g = setup();
        let w = |s| g.measure(s, 40.0, true, 9999.0).0;
        assert!((w("ที่") - w("ท")).abs() < 0.5);
    }
}
