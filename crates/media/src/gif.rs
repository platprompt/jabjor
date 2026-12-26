//! GIF through the encoder built into Windows. Only the part that changed is stored for each picture,
//! which keeps recordings of a mostly still screen small.
use crate::{after_cuts, fault, is_cut, tidy, Frames, Span, SECOND};
use jab_core::{image::Image, win};
use std::path::Path;
use windows::{
    core::*,
    Win32::{
        Foundation::GENERIC_WRITE,
        Graphics::Imaging::*,
        System::{
            Com::{StructuredStorage::{CAUB, PROPVARIANT}, *},
            Variant::*,
        },
    },
};

/// Smallest box holding every pixel that differs.
fn changed(a: &Image, b: &Image) -> Option<(u32, u32, u32, u32)> {
    let w = a.w as usize * 4;
    let rows = || a.px.chunks_exact(w).zip(b.px.chunks_exact(w));
    let top = rows().position(|(p, q)| p != q)?;
    let bottom = rows().rposition(|(p, q)| p != q)?;
    let (mut left, mut right) = (a.w as usize, 0);
    for (p, q) in rows().skip(top).take(bottom - top + 1) {
        let pixels = || p.chunks_exact(4).zip(q.chunks_exact(4));
        if let Some(x) = pixels().position(|(p, q)| p != q) {
            left = left.min(x);
            right = right.max(pixels().rposition(|(p, q)| p != q).unwrap_or(x));
        }
    }
    Some((left as u32, top as u32, (right - left + 1) as u32, (bottom - top + 1) as u32))
}

fn bytes(kind: VARENUM, b: &mut [u8]) -> PROPVARIANT {
    let mut v = PROPVARIANT::default();
    unsafe {
        let i = &mut v.Anonymous.Anonymous;
        i.vt = VARENUM(kind.0 | VT_VECTOR.0);
        i.Anonymous.caub = CAUB { cElems: b.len() as u32, pElems: b.as_mut_ptr() };
    }
    v
}

struct Out {
    f: IWICImagingFactory,
    e: IWICBitmapEncoder,
}
impl Out {
    unsafe fn frame(&self, img: &Image, at: (u32, u32), hundredths: u16) -> Result<()> {
        let src = self.f.CreateBitmapFromMemory(img.w, img.h, &GUID_WICPixelFormat32bppBGR, img.w * 4, &img.px)?;
        let pal = self.f.CreatePalette()?;
        pal.InitializeFromBitmap(&src, 256, false)?;
        // No speckles: flat screen colours look better and pack far smaller without them.
        let few = self.f.CreateFormatConverter()?;
        few.Initialize(&src, &GUID_WICPixelFormat8bppIndexed, WICBitmapDitherTypeNone, &pal, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut frame = None;
        self.e.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(|| fault("no frame"))?;
        frame.Initialize(None)?;
        frame.SetSize(img.w, img.h)?;
        let mut fmt = GUID_WICPixelFormat8bppIndexed;
        frame.SetPixelFormat(&mut fmt)?;
        frame.SetPalette(&pal)?;
        let m = frame.GetMetadataQueryWriter()?;
        for (k, v) in [(w!("/imgdesc/Left"), at.0 as u16), (w!("/imgdesc/Top"), at.1 as u16), (w!("/grctlext/Delay"), hundredths)] {
            m.SetMetadataByName(k, &PROPVARIANT::from(v))?;
        }
        frame.WriteSource(&few, std::ptr::null())?;
        frame.Commit()
    }
}

/// Write the stretches not cut as a GIF that repeats, at most `fps` pictures a second and `width` wide.
pub fn gif(from: &Path, to: &Path, cuts: &[Span], fps: u32, width: u32, tell: &dyn Fn(f32) -> bool) -> Result<bool> {
    unsafe {
        let v = Frames::open(from)?;
        let cuts = tidy(cuts, v.info.len);
        let w = width.min(v.info.w).max(2);
        let h = (v.info.h as u64 * w as u64 / v.info.w.max(1) as u64).max(1) as u32;

        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let file = f.CreateStream()?;
        let p = win::wide(to);
        file.InitializeFromFilename(PCWSTR(p.as_ptr()), GENERIC_WRITE.0)?;
        let e = f.CreateEncoder(&GUID_ContainerFormatGif, std::ptr::null())?;
        e.Initialize(&file, WICBitmapEncoderNoCache)?;
        let m = e.GetMetadataQueryWriter()?;
        let mut name = *b"NETSCAPE2.0";
        let mut forever = [3u8, 1, 0, 0, 0];
        for (k, b) in [(w!("/appext/Application"), &mut name[..]), (w!("/appext/Data"), &mut forever[..])] {
            // The memory is ours, so the value must not free it.
            let v = std::mem::ManuallyDrop::new(bytes(VT_UI1, b));
            m.SetMetadataByName(k, &*v)?;
        }
        for (k, n) in [(w!("/logscrdesc/Width"), w), (w!("/logscrdesc/Height"), h)] {
            m.SetMetadataByName(k, &PROPVARIANT::from(n as u16))?;
        }
        let out = Out { f, e };

        let step = SECOND / fps.clamp(1, 30) as i64;
        let total = after_cuts(&cuts, v.info.len);
        // A picture is written once the next different one shows how long it stays.
        let mut on_screen: Option<Image> = None;
        let mut wait: Option<(Image, (u32, u32), i64)> = None;
        let mut due = 0;
        while let Some(raw) = v.next()? {
            if is_cut(&cuts, raw.at + v.info.frame() / 2) {
                continue;
            }
            let t = after_cuts(&cuts, raw.at);
            if t + v.info.frame() / 2 < due {
                continue;
            }
            due += step;
            if !tell((t as f32 / total.max(1) as f32).min(1.0)) {
                return Ok(false);
            }
            let img = raw.image().resize(w, h);
            let part = match &on_screen {
                None => Some((0, 0, w, h)),
                Some(old) => changed(old, &img),
            };
            let Some((x, y, pw, ph)) = part else { continue };
            if let Some((i, at, since)) = wait.take() {
                out.frame(&i, at, hundredths(since, t))?;
            }
            let piece = img.crop(x as i32, y as i32, pw as i32, ph as i32).ok_or_else(|| fault("empty frame"))?;
            wait = Some((piece, (x, y), t));
            on_screen = Some(img);
        }
        let Some((i, at, since)) = wait else { return Err(fault("nothing is left of the video")) };
        out.frame(&i, at, hundredths(since, total.max(since + step)))?;
        out.e.Commit()?;
        Ok(true)
    }
}
/// Rounded from the absolute times, so the small errors never add up.
fn hundredths(a: i64, b: i64) -> u16 {
    ((b / 100_000) - (a / 100_000)).clamp(2, 6000) as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_changed_box_is_stored() {
        let a = Image::new(20, 10);
        let mut b = a.clone();
        for (x, y) in [(3, 2), (9, 6)] {
            b.px[(y * 20 + x) * 4] = 0;
        }
        assert_eq!(changed(&a, &b), Some((3, 2, 7, 5)));
        assert_eq!(changed(&a, &a.clone()), None);
    }
}
