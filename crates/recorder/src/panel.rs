//! What to record, asked before each recording. Only draws and says where things are; `main` acts.
use jab_core::{lang::tr, settings::Settings, win};
use windows::{
    core::w,
    Win32::{Foundation::RECT, Graphics::Gdi::*},
};

pub const W: i32 = 468;
pub const H: i32 = 440;
const PAD: i32 = 22;
const ROW: i32 = 60;
const ROWS: i32 = 58;
const OPTIONS: i32 = ROWS + ROW * 3 + 14;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What {
    Microphone,
    Speaker,
    Camera,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Turn(What),
    Device(What),
    Volume(What),
    Fps(u32),
    Countdown(u32),
    Pointer,
    Clicks,
    Cancel,
    Go,
}

/// Name lists per kind: id and name.
#[derive(Default, Clone)]
pub struct Devices {
    pub microphones: Vec<(String, String)>,
    pub speakers: Vec<(String, String)>,
    pub cameras: Vec<(String, String)>,
    /// Names of the microphone and speaker Windows uses.
    pub usual: [String; 2],
}
impl Devices {
    pub fn of(&self, w: What) -> &[(String, String)] {
        match w {
            What::Microphone => &self.microphones,
            What::Speaker => &self.speakers,
            What::Camera => &self.cameras,
        }
    }
}
pub fn setting(s: &mut Settings, w: What) -> (&mut bool, &mut String) {
    match w {
        What::Microphone => (&mut s.record_microphone, &mut s.microphone),
        What::Speaker => (&mut s.record_system_audio, &mut s.speaker),
        What::Camera => (&mut s.record_camera, &mut s.camera),
    }
}

pub struct Look<'a> {
    pub cfg: &'a Settings,
    /// `None` while still looking for them.
    pub devices: Option<&'a Devices>,
    pub levels: [f32; 2],
    /// The microphone is on but gives nothing.
    pub quiet: bool,
    pub size: (i32, i32),
    pub hover: Option<Hit>,
}

/// Loudness to a share of the bar: 60 dB from end to end.
pub fn share(peak: f32) -> f32 {
    ((20.0 * peak.max(1e-6).log10() + 60.0) / 60.0).clamp(0.0, 1.0)
}
pub const LOUDEST: u32 = 200;
/// Volume for a mouse position on a slider.
pub fn volume_at(r: RECT, x: i32) -> u32 {
    let v = ((x - r.left - 6) * LOUDEST as i32 / (r.right - r.left - 12).max(1)).clamp(0, LOUDEST as i32) as u32;
    // Full loudness is easy to find again.
    if v.abs_diff(100) < 8 { 100 } else { v }
}

unsafe fn switch(dc: HDC, x: i32, y: i32, on: bool) -> RECT {
    let r = RECT { left: x, top: y, right: x + 38, bottom: y + 22 };
    win::tile(dc, r, 11, if on { win::WHITE } else { 0x3A3A3A });
    let k = if on { r.right - 19 } else { r.left + 3 };
    win::tile(dc, RECT { left: k, top: y + 3, right: k + 16, bottom: y + 19 }, 8, if on { win::BLACK } else { win::SOFT });
    r
}

pub unsafe fn draw(dc: HDC, l: &Look) -> Vec<(RECT, Hit)> {
    let mut hots = vec![];
    let (font, small, bold, big) = (win::ui_font(14, false), win::ui_font(13, false), win::ui_font(14, true), win::ui_font(17, true));
    let over = |h: Hit| l.hover == Some(h);
    win::fill(dc, RECT { left: 0, top: 0, right: W, bottom: H }, win::BLACK);
    let head = RECT { left: PAD, top: 10, right: W - PAD, bottom: 52 };
    win::text(dc, big, tr("Record video", "อัดวิดีโอ"), head, win::WHITE, DT_LEFT);
    win::text(dc, font, &format!("{} × {}", l.size.0, l.size.1), head, win::SOFT, DT_RIGHT);

    let rows = [
        (What::Microphone, tr("Microphone", "ไมโครโฟน"), l.cfg.record_microphone, &l.cfg.microphone, l.cfg.microphone_volume),
        (What::Speaker, tr("Computer sound", "เสียงจากเครื่อง"), l.cfg.record_system_audio, &l.cfg.speaker, l.cfg.speaker_volume),
        (What::Camera, tr("Camera", "กล้อง"), l.cfg.record_camera, &l.cfg.camera, 0),
    ];
    for (n, (what, name, on, id, volume)) in rows.into_iter().enumerate() {
        let y = ROWS + ROW * n as i32;
        let list = l.devices.map(|d| d.of(what));
        let any = list.is_none_or(|d| !d.is_empty());
        let on = on && any;
        let ink = if on { win::WHITE } else { win::SOFT };
        let s = switch(dc, PAD, y + 6, on);
        if any {
            hots.push((RECT { left: s.left - 6, top: y, right: 240, bottom: y + 28 }, Hit::Turn(what)));
        }
        win::text(dc, bold, name, RECT { left: 74, top: y + 4, right: 240, bottom: y + 28 }, ink, DT_LEFT);

        // Device in use. The one Windows uses is named too, so nobody has to guess.
        let usual = l.devices.and_then(|d| d.usual.get(n)).filter(|u| !u.is_empty());
        let label = match list {
            None => tr("Looking for devices", "กำลังหาอุปกรณ์").to_string(),
            Some([]) => tr("None found", "ไม่พบอุปกรณ์").into(),
            Some(d) => match d.iter().find(|d| d.0 == *id) {
                Some(d) => d.1.clone(),
                None if what == What::Camera => d[0].1.clone(),
                None => usual.cloned().unwrap_or_else(|| tr("Same as Windows", "ตามที่ Windows ใช้อยู่").into()),
            },
        };
        let wide = if what == What::Camera { W - PAD } else { 286 };
        let r = RECT { left: 66, top: y + 28, right: wide, bottom: y + 54 };
        if over(Hit::Device(what)) {
            win::tile(dc, r, 6, win::RAISED);
        }
        let cut = (win::text_width(dc, small, &label)).min(r.right - r.left - 30);
        win::text(dc, small, &label, RECT { left: 74, right: 74 + cut + 2, ..r }, if on { 0xD0D0D0 } else { 0x808080 }, DT_LEFT | DT_END_ELLIPSIS);
        if list.is_some_and(|d| !d.is_empty()) {
            // A small arrow: there is a list behind this.
            let (x, m) = (74 + cut + 9, (r.top + r.bottom) / 2);
            for k in 0..4 {
                win::fill(dc, RECT { left: x + k, right: x + 8 - k, top: m - 1 + k, bottom: m + k }, win::SOFT);
            }
            hots.push((r, Hit::Device(what)));
        }

        if what != What::Camera {
            // Loudness on the slider, and under it a line that moves with the sound.
            let r = RECT { left: 300, top: y + 28, right: 406, bottom: y + 55 };
            let (a, b, m) = (r.left + 6, r.right - 6, y + 38);
            win::tile(dc, RECT { left: a, right: b, top: m - 2, bottom: m + 2 }, 2, 0x4A4A4A);
            let k = a + (b - a) * volume.min(LOUDEST) as i32 / LOUDEST as i32;
            win::tile(dc, RECT { left: k - 9, right: k + 9, top: m - 9, bottom: m + 9 }, 9, win::BLACK);
            win::tile(dc, RECT { left: k - 7, right: k + 7, top: m - 7, bottom: m + 7 }, 7, ink);
            let to = a + ((b - a) as f32 * if on { share(l.levels[n]) } else { 0.0 }) as i32;
            win::fill(dc, RECT { left: a, right: b, top: y + 50, bottom: y + 52 }, win::RAISED);
            win::fill(dc, RECT { left: a, right: to, top: y + 50, bottom: y + 52 }, win::WHITE);
            win::text(dc, small, &format!("{volume}%"), RECT { left: r.right, right: W - PAD, bottom: y + 48, ..r }, ink, DT_RIGHT);
            hots.push((r, Hit::Volume(what)));
        }
        if what == What::Microphone && on && l.quiet {
            win::text(dc, small, tr("No sound yet. Is it muted?", "ยังไม่มีเสียงเข้า ปิดไมค์อยู่ไหม"), RECT { left: 200, top: y + 4, right: W - PAD, bottom: y + 28 }, win::WHITE, DT_RIGHT);
        }
    }

    win::fill(dc, RECT { left: PAD, right: W - PAD, top: OPTIONS - 9, bottom: OPTIONS - 8 }, win::RAISED);
    let mut choice = |y: i32, name: &str, set: &[(String, bool, Hit)]| {
        win::text(dc, font, name, RECT { left: PAD, top: y, right: 260, bottom: y + 32 }, win::WHITE, DT_LEFT);
        let mut x = W - PAD - set.len() as i32 * 58;
        win::tile(dc, RECT { left: x, right: W - PAD, top: y + 1, bottom: y + 31 }, 7, win::RAISED);
        for (t, on, hit) in set {
            let r = RECT { left: x, right: x + 58, top: y + 1, bottom: y + 31 };
            if *on {
                win::tile(dc, RECT { left: r.left + 2, right: r.right - 2, top: r.top + 2, bottom: r.bottom - 2 }, 6, win::WHITE);
            }
            win::text(dc, if *on { bold } else { font }, t, r, if *on { win::BLACK } else { win::WHITE }, DT_CENTER);
            hots.push((r, *hit));
            x += 58;
        }
    };
    choice(OPTIONS, tr("Frames per second", "เฟรมต่อวินาที"), &[30, 60].map(|f| (f.to_string(), (l.cfg.record_fps > 45) == (f == 60), Hit::Fps(f))));
    choice(OPTIONS + 38, tr("Countdown", "นับถอยหลัง"), &[0, 3, 5].map(|c| {
        (if c == 0 { tr("Off", "ปิด").into() } else { format!("{c} {}", tr("s", "วิ")) }, l.cfg.record_countdown == c, Hit::Countdown(c))
    }));
    let y = OPTIONS + 78;
    for (x, name, on, hit) in [
        (PAD, tr("Mouse pointer", "เคอร์เซอร์เมาส์"), l.cfg.record_cursor, Hit::Pointer),
        (W / 2 + 10, tr("Show clicks", "โชว์จุดที่คลิก"), l.cfg.record_clicks, Hit::Clicks),
    ] {
        switch(dc, x, y + 5, on);
        win::text(dc, font, name, RECT { left: x + 50, top: y, right: x + 200, bottom: y + 32 }, win::WHITE, DT_LEFT);
        hots.push((RECT { left: x - 6, top: y, right: x + 190, bottom: y + 32 }, hit));
    }

    let y = H - 62;
    let r = RECT { left: PAD, right: PAD + 128, top: y, bottom: y + 42 };
    win::tile(dc, r, 9, if over(Hit::Cancel) { 0x3A3A3A } else { win::RAISED });
    win::text(dc, bold, tr("Cancel", "ยกเลิก"), r, win::WHITE, DT_CENTER);
    hots.push((r, Hit::Cancel));
    let r = RECT { left: PAD + 138, right: W - PAD, top: y, bottom: y + 42 };
    win::tile(dc, r, 9, win::WHITE);
    let (t, key) = (tr("Record", "เริ่มอัด"), "Enter");
    let (tw, kw) = (win::text_width(dc, bold, t), win::text_width(dc, small, key));
    let (x, m) = ((r.left + r.right - tw - kw - 32) / 2, (r.top + r.bottom) / 2);
    win::tile(dc, RECT { left: x, right: x + 12, top: m - 6, bottom: m + 6 }, 6, win::LIVE);
    win::text(dc, bold, t, RECT { left: x + 20, ..r }, win::BLACK, DT_LEFT);
    win::text(dc, small, key, RECT { left: x + 32 + tw, ..r }, 0x6A6A6A, DT_LEFT);
    hots.push((r, Hit::Go));
    for f in [font, small, bold, big] {
        let _ = DeleteObject(f.into());
    }
    hots
}

/// Line icons every Windows 10 and 11 has.
pub unsafe fn icon_font(px: i32) -> HFONT {
    CreateFontW(-px, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, w!("Segoe MDL2 Assets"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loudness_and_level_scales() {
        assert_eq!((share(1.0), share(0.0)), (1.0, 0.0));
        assert!((share(0.0316) - 0.5).abs() < 0.01, "half the bar is 30 dB down");
        let r = RECT { left: 300, right: 412, top: 0, bottom: 20 };
        assert_eq!((volume_at(r, 0), volume_at(r, 356), volume_at(r, 999)), (0, 100, 200));
    }

    /// Set JAB_LOOK to a folder to keep the pictures.
    #[test]
    fn every_control_can_be_clicked_and_none_overlap() {
        let names = |n: &[&str]| n.iter().map(|s| (s.to_string(), s.to_string())).collect::<Vec<_>>();
        let d = Devices { microphones: names(&["Desk microphone with a rather long name (USB Audio)"]), speakers: names(&["Speakers"]), cameras: names(&["Webcam"]), usual: ["Desk microphone".into(), "Speakers".into()] };
        let on = Settings { record_microphone: true, record_camera: true, microphone: d.microphones[0].0.clone(), record_clicks: true, ..Default::default() };
        let shapes = [(&on, Some(&d), true), (&on, None, false), (&on, Some(&Devices::default()), false)];
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &win::dib_info(W, H), DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            SelectObject(dc, bmp.into());
            for (n, (cfg, devices, quiet)) in shapes.into_iter().enumerate() {
                let hots = draw(dc, &Look { cfg, devices, levels: [0.05, 0.3], quiet, size: (1280, 720), hover: None });
                assert_eq!(hots.len(), [17, 14, 11][n], "{hots:?}");
                for (i, a) in hots.iter().enumerate() {
                    assert!(a.0.left >= 0 && a.0.right <= W && a.0.bottom <= H);
                    for b in &hots[i + 1..] {
                        let apart = a.0.right <= b.0.left || b.0.right <= a.0.left || a.0.bottom <= b.0.top || b.0.bottom <= a.0.top;
                        assert!(apart, "{:?} and {:?}", a, b);
                    }
                }
                if let Some(dir) = std::env::var_os("JAB_LOOK") {
                    let _ = GdiFlush();
                    let mut i = jab_core::image::Image { w: W as u32, h: H as u32, px: std::slice::from_raw_parts(bits as *const u8, (W * H * 4) as usize).to_vec() };
                    i.px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
                    i.save_png(&std::path::Path::new(&dir).join(format!("panel{n}.png"))).unwrap();
                }
            }
        }
    }
}
