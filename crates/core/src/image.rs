use std::{fs, io, path::Path};

/// Opaque 32-bit BGRA image, rows top to bottom, no padding.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

fn bad(e: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

/// Write to a temporary neighbour first, so a crash never leaves half a file under the real name.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".part");
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)
}

impl Image {
    pub fn new(w: u32, h: u32) -> Self {
        Self { w, h, px: vec![255; w as usize * h as usize * 4] }
    }

    /// Clamp a rectangle to the image. Returns x, y, w, h.
    pub fn clip(&self, x: i32, y: i32, w: i32, h: i32) -> Option<(u32, u32, u32, u32)> {
        let x0 = x.clamp(0, self.w as i32);
        let y0 = y.clamp(0, self.h as i32);
        let x1 = x.saturating_add(w).clamp(0, self.w as i32);
        let y1 = y.saturating_add(h).clamp(0, self.h as i32);
        (x1 > x0 && y1 > y0).then(|| (x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
    }

    pub fn crop(&self, x: i32, y: i32, w: i32, h: i32) -> Option<Image> {
        let (x, y, w, h) = self.clip(x, y, w, h)?;
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for row in y..y + h {
            let s = (row as usize * self.w as usize + x as usize) * 4;
            px.extend_from_slice(&self.px[s..s + w as usize * 4]);
        }
        Some(Image { w, h, px })
    }

    fn rgb(&self) -> Vec<u8> {
        self.px.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect()
    }

    pub fn encode_png(&self) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(self.px.len() / 6);
        let mut e = png::Encoder::new(&mut out, self.w, self.h);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.set_compression(png::Compression::Fast);
        e.set_filter(png::FilterType::Up);
        let mut w = e.write_header().map_err(bad)?;
        w.write_image_data(&self.rgb()).map_err(bad)?;
        w.finish().map_err(bad)?;
        Ok(out)
    }

    pub fn save_png(&self, path: &Path) -> io::Result<()> {
        write_atomic(path, &self.encode_png()?)
    }

    pub fn save_jpg(&self, path: &Path, quality: u8) -> io::Result<()> {
        let (w, h) = (u16::try_from(self.w).map_err(bad)?, u16::try_from(self.h).map_err(bad)?);
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, quality)
            .encode(&self.rgb(), w, h, jpeg_encoder::ColorType::Rgb)
            .map_err(bad)?;
        write_atomic(path, &out)
    }

    pub fn load_png(path: &Path) -> io::Result<Image> {
        let mut d = png::Decoder::new(io::BufReader::new(fs::File::open(path)?));
        d.set_transformations(png::Transformations::normalize_to_color8());
        let mut r = d.read_info().map_err(bad)?;
        let mut buf = vec![0; r.output_buffer_size()];
        let info = r.next_frame(&mut buf).map_err(bad)?;
        let src = &buf[..info.buffer_size()];
        // Screenshots are opaque; a transparent PNG opened by hand is flattened on white.
        let over = |c: u8, a: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
        let px = match info.color_type {
            png::ColorType::Rgb => src.chunks_exact(3).flat_map(|p| [p[2], p[1], p[0], 255]).collect(),
            png::ColorType::Rgba => src
                .chunks_exact(4)
                .flat_map(|p| [over(p[2], p[3]), over(p[1], p[3]), over(p[0], p[3]), 255])
                .collect(),
            png::ColorType::Grayscale => src.iter().flat_map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::GrayscaleAlpha => src
                .chunks_exact(2)
                .flat_map(|p| {
                    let g = over(p[0], p[1]);
                    [g, g, g, 255]
                })
                .collect(),
            png::ColorType::Indexed => return Err(bad("indexed PNG was not expanded")),
        };
        Ok(Image { w: info.width, h: info.height, px })
    }

    /// Area-average when shrinking, bilinear when growing.
    pub fn resize(&self, nw: u32, nh: u32) -> Image {
        let (nw, nh) = (nw.max(1), nh.max(1));
        if (nw, nh) == (self.w, self.h) {
            return self.clone();
        }
        let span = |n: u32, src: u32| -> Vec<Vec<(usize, f32)>> {
            let r = src as f32 / n as f32;
            (0..n)
                .map(|i| {
                    if r > 1.0 {
                        let (a, b) = (i as f32 * r, ((i + 1) as f32 * r).min(src as f32));
                        (a as usize..(b.ceil() as usize).min(src as usize))
                            .map(|s| (s, ((s + 1) as f32).min(b) - (s as f32).max(a)))
                            .filter(|x| x.1 > 0.0)
                            .collect()
                    } else {
                        let c = ((i as f32 + 0.5) * r - 0.5).clamp(0.0, src as f32 - 1.0);
                        let s = c as usize;
                        vec![(s, 1.0 - c.fract()), ((s + 1).min(src as usize - 1), c.fract())]
                    }
                })
                .collect()
        };
        let (xs, ys) = (span(nw, self.w), span(nh, self.h));
        let mut mid = vec![0f32; nw as usize * self.h as usize * 3];
        for y in 0..self.h as usize {
            let row = &self.px[y * self.w as usize * 4..];
            for (x, k) in xs.iter().enumerate() {
                let t: f32 = k.iter().map(|k| k.1).sum();
                for c in 0..3 {
                    mid[(y * nw as usize + x) * 3 + c] =
                        k.iter().map(|&(s, f)| row[s * 4 + c] as f32 * f).sum::<f32>() / t;
                }
            }
        }
        let mut out = Image::new(nw, nh);
        for (y, k) in ys.iter().enumerate() {
            let t: f32 = k.iter().map(|k| k.1).sum();
            for x in 0..nw as usize {
                for c in 0..3 {
                    let v: f32 = k.iter().map(|&(s, f)| mid[(s * nw as usize + x) * 3 + c] * f).sum();
                    out.px[(y * nw as usize + x) * 4 + c] = (v / t).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        out
    }

    /// Replace detail with block averages, then soften. The averages are all that is left, so
    /// text underneath cannot be recovered by sharpening.
    pub fn obscure(&self, block: u32) -> Image {
        let b = block.max(8);
        let small = self.resize(self.w.div_ceil(b), self.h.div_ceil(b));
        small.resize(self.w, self.h)
    }

    /// Marker-pen effect: dark text stays dark, light background takes the colour.
    pub fn multiply(&self, rgb: u32) -> Image {
        let k = [rgb & 255, (rgb >> 8) & 255, (rgb >> 16) & 255];
        let mut o = self.clone();
        for p in o.px.chunks_exact_mut(4) {
            for c in 0..3 {
                p[c] = (p[c] as u32 * k[c] / 255) as u8;
            }
        }
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Image {
        let mut i = Image::new(40, 30);
        for (n, p) in i.px.chunks_exact_mut(4).enumerate() {
            p[0] = (n % 251) as u8;
            p[1] = (n % 13 * 9) as u8;
            p[2] = if n % 2 == 0 { 0 } else { 255 };
        }
        i
    }

    #[test]
    fn png_round_trip_is_lossless() {
        let p = std::env::temp_dir().join(format!("sm-test-{}.png", std::process::id()));
        sample().save_png(&p).unwrap();
        let back = Image::load_png(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        assert_eq!(back, sample());
    }

    #[test]
    fn crop_clamps_to_the_image() {
        let c = sample().crop(-5, -5, 15, 10).unwrap();
        assert_eq!((c.w, c.h), (10, 5));
        assert_eq!(c.px[..4], sample().px[..4]);
        assert!(sample().crop(40, 0, 5, 5).is_none());
    }

    #[test]
    fn resize_keeps_flat_colour_and_size() {
        let mut i = Image::new(33, 17);
        i.px.chunks_exact_mut(4).for_each(|p| p.copy_from_slice(&[10, 20, 30, 255]));
        for (w, h) in [(10, 5), (66, 40), (1, 1)] {
            let r = i.resize(w, h);
            assert_eq!((r.w, r.h), (w, h));
            assert!(r.px.chunks_exact(4).all(|p| p == [10, 20, 30, 255]));
        }
    }

    #[test]
    fn obscure_removes_pixel_detail() {
        // One-pixel black and white columns must collapse to an even grey.
        let mut i = Image::new(64, 64);
        for (n, p) in i.px.chunks_exact_mut(4).enumerate() {
            let v = if n % 2 == 0 { 0 } else { 255 };
            p[..3].fill(v);
        }
        let o = i.obscure(16);
        assert!(o.px.chunks_exact(4).all(|p| (120..=135).contains(&p[0])));
    }

    #[test]
    fn multiply_keeps_black_and_tints_white() {
        let mut i = Image::new(2, 1);
        i.px[..3].fill(0);
        let m = i.multiply(0xFFE500);
        assert_eq!(m.px[..3], [0, 0, 0]);
        assert_eq!(m.px[4..7], [0x00, 0xE5, 0xFF]);
    }
}
