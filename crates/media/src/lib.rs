//! Finished videos: reading frames, cutting stretches out, GIF, and rescuing interrupted recordings.
//! Times are in 100 ns units, as Windows counts them.
mod gif;
pub use gif::gif;

use jab_core::{image::Image, win};
use std::{io, path::Path};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Media::MediaFoundation::*,
        System::Com::{StructuredStorage::PROPVARIANT, *},
    },
};

pub const SECOND: i64 = 10_000_000;
/// A stretch of time, start and end.
pub type Span = (i64, i64);

fn none() -> Error {
    Error::from(E_POINTER)
}
/// Text for a failure that did not come from Windows.
fn fault(e: impl std::fmt::Display) -> Error {
    Error::new(E_FAIL, e.to_string())
}

pub fn start() -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL)
    }
}

pub const fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

/// H.264 at about 7.5 Mbit/s for 1080p30, where small text stays readable, with its colours labelled.
pub fn h264(w: u32, h: u32, fps: (u32, u32)) -> Result<IMFMediaType> {
    unsafe {
        let t = picture(&MFVideoFormat_H264, w, h, fps)?;
        let bits = w as u64 * h as u64 * fps.0 as u64 / fps.1.max(1) as u64 * 12 / 100;
        t.SetUINT32(&MF_MT_AVG_BITRATE, bits.clamp(1_500_000, 40_000_000) as u32)?;
        t.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        Ok(t)
    }
}
pub fn picture(kind: &GUID, w: u32, h: u32, fps: (u32, u32)) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, kind)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(fps.0, fps.1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        Ok(t)
    }
}
pub const RATE: u32 = 48_000;
fn sound(kind: &GUID, bytes_per_second: u32) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, kind)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_second)?;
        Ok(t)
    }
}
pub fn aac() -> Result<IMFMediaType> {
    sound(&MFAudioFormat_AAC, 24_000)
}
pub fn pcm() -> Result<IMFMediaType> {
    let t = sound(&MFAudioFormat_PCM, RATE * 4)?;
    unsafe { t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)? };
    Ok(t)
}

pub fn put(sink: &IMFSinkWriter, stream: u32, buf: &IMFMediaBuffer, at: i64, len: i64) -> Result<()> {
    unsafe {
        let s = MFCreateSample()?;
        s.AddBuffer(buf)?;
        s.SetSampleTime(at)?;
        s.SetSampleDuration(len)?;
        sink.WriteSample(stream, &s)
    }
}
fn status(sink: &IMFSinkWriter, stream: u32) -> MF_SINK_WRITER_STATISTICS {
    let mut s = MF_SINK_WRITER_STATISTICS { cb: size_of::<MF_SINK_WRITER_STATISTICS>() as u32, ..Default::default() };
    let _ = unsafe { sink.GetStatistics(stream, &mut s) };
    s
}
/// Samples handed over that the encoder has not finished.
pub fn waiting(sink: &IMFSinkWriter, stream: u32) -> u64 {
    let s = status(sink, stream);
    s.qwNumSamplesReceived.saturating_sub(s.qwNumSamplesEncoded)
}
/// Give the writer time, so a long video does not pile up in memory. Ends when nothing moves:
/// the writer is then waiting for the other stream, and only going on helps.
fn room(sink: &IMFSinkWriter, stream: u32, most: u64) {
    let (mut last, mut still) = (0, 0);
    while still < 10 {
        let s = status(sink, stream);
        let behind = s.qwNumSamplesReceived.saturating_sub(s.qwNumSamplesEncoded.max(s.qwNumSamplesProcessed));
        if behind < most {
            break;
        }
        still = if behind == last { still + 1 } else { 0 };
        last = behind;
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}
pub fn buffer(b: &[u8]) -> Result<IMFMediaBuffer> {
    unsafe {
        let buf = MFCreateMemoryBuffer(b.len() as u32)?;
        let mut p = std::ptr::null_mut();
        buf.Lock(&mut p, None, None)?;
        std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len());
        buf.Unlock()?;
        buf.SetCurrentLength(b.len() as u32)?;
        Ok(buf)
    }
}

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const ANY: u32 = MF_SOURCE_READER_ANY_STREAM.0 as u32;
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;

fn open(path: &Path) -> Result<IMFSourceReader> {
    unsafe {
        let p = win::wide(path);
        let r = MFCreateSourceReaderFromURL(PCWSTR(p.as_ptr()), None)?;
        r.SetStreamSelection(ALL, false)?;
        Ok(r)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Info {
    pub w: u32,
    pub h: u32,
    pub fps: (u32, u32),
    pub len: i64,
    pub sound: bool,
}
impl Info {
    pub fn frame(&self) -> i64 {
        SECOND * self.fps.1.max(1) as i64 / self.fps.0.max(1) as i64
    }
}

pub fn info(path: &Path) -> Result<Info> {
    details(&open(path)?)
}
fn details(r: &IMFSourceReader) -> Result<Info> {
    unsafe {
        let t = r.GetNativeMediaType(VIDEO, 0)?;
        let (size, rate) = (t.GetUINT64(&MF_MT_FRAME_SIZE)?, t.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(pair(30, 1)));
        let len = r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
        let len = u64::try_from(&len)? as i64;
        Ok(Info { w: (size >> 32) as u32, h: size as u32, fps: ((rate >> 32) as u32, rate as u32), len, sound: r.GetNativeMediaType(AUDIO, 0).is_ok() })
    }
}

/// One decoded picture in the video's own colours: brightness first, then colour at half size, tightly packed.
pub struct Raw {
    pub at: i64,
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
    hd: bool,
}
impl Raw {
    pub fn image(&self) -> Image {
        let (w, h) = (self.w as usize, self.h as usize);
        let mut img = Image::new(self.w, self.h);
        // Red from V, green from U and V, blue from U; scaled by 1024.
        let (rv, gu, gv, bu) = if self.hd { (1836, 218, 546, 2163) } else { (1634, 401, 832, 2066) };
        let (light, tint) = self.px.split_at(w * h);
        for (y, row) in img.px.chunks_exact_mut(w * 4).enumerate() {
            let (light, tint) = (&light[y * w..][..w], &tint[y / 2 * w..][..w]);
            for (x, p) in row.chunks_exact_mut(4).enumerate() {
                let l = (light[x] as i32 - 16) * 1192 + 512;
                let (u, v) = (tint[x & !1] as i32 - 128, tint[x | 1] as i32 - 128);
                let c = |v: i32| (v >> 10).clamp(0, 255) as u8;
                p[..3].copy_from_slice(&[c(l + bu * u), c(l - gu * u - gv * v), c(l + rv * v)]);
            }
        }
        img
    }
}

/// Decoded pictures of one video, in order, from any place in it.
pub struct Frames {
    r: IMFSourceReader,
    pub info: Info,
}
impl Frames {
    pub fn open(path: &Path) -> Result<Frames> {
        let r = open(path)?;
        let info = details(&r)?;
        unsafe { select_picture(&r)? };
        Ok(Frames { r, info })
    }
    pub fn seek(&self, at: i64) -> Result<()> {
        unsafe { self.r.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(at.clamp(0, self.info.len))) }
    }
    pub fn next(&self) -> Result<Option<Raw>> {
        unsafe {
            loop {
                let (mut flags, mut at, mut s) = (0, 0, None);
                self.r.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut at), Some(&mut s))?;
                if let Some(s) = s {
                    return raw(&self.r, &s, at, &self.info).map(Some);
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    return Ok(None);
                }
            }
        }
    }
    /// The picture on show at a moment.
    pub fn at(&self, t: i64) -> Result<Raw> {
        self.seek(t)?;
        let mut last = None;
        while let Some(f) = self.next()? {
            // Half a frame of slack: times in the file are rounded.
            let done = f.at + self.info.frame() / 2 >= t;
            if f.at <= t + self.info.frame() / 2 || last.is_none() {
                last = Some(f);
            }
            if done {
                break;
            }
        }
        last.ok_or_else(|| fault("no picture at this time"))
    }
}

unsafe fn select_picture(r: &IMFSourceReader) -> Result<()> {
    r.SetStreamSelection(VIDEO, true)?;
    let t = MFCreateMediaType()?;
    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
    r.SetCurrentMediaType(VIDEO, None, &t)
}

unsafe fn raw(r: &IMFSourceReader, s: &IMFSample, at: i64, info: &Info) -> Result<Raw> {
    let t = r.GetCurrentMediaType(VIDEO)?;
    // Decoders round the height up to a whole block; the extra rows are not part of the picture.
    let full = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
    let (fw, fh) = ((full >> 32) as usize, full as u32 as usize);
    let hd = match t.GetUINT32(&MF_MT_YUV_MATRIX).or_else(|_| r.GetNativeMediaType(VIDEO, 0)?.GetUINT32(&MF_MT_YUV_MATRIX)) {
        Ok(m) => m == MFVideoTransferMatrix_BT709.0 as u32,
        Err(_) => info.h >= 720,
    };
    let (w, h) = (info.w as usize & !1, info.h as usize & !1);
    let b = s.ConvertToContiguousBuffer()?;
    let (mut p, mut n) = (std::ptr::null_mut(), 0);
    b.Lock(&mut p, None, Some(&mut n))?;
    let n = n as usize;
    let pitch = if fh > 0 { n * 2 / (fh * 3) } else { 0 };
    let ok = !p.is_null() && pitch >= w && fw >= w && fh >= h;
    let px = if ok {
        let all = std::slice::from_raw_parts(p, n);
        let light = (0..h).map(|y| y * pitch);
        let tint = (0..h / 2).map(|y| (fh + y) * pitch);
        let mut px = Vec::with_capacity(w * h * 3 / 2);
        light.chain(tint).for_each(|o| px.extend_from_slice(&all[o..o + w]));
        px
    } else {
        vec![]
    };
    b.Unlock()?;
    if !ok {
        return Err(fault("unexpected picture layout"));
    }
    Ok(Raw { at, w: w as u32, h: h as u32, px, hd })
}

fn writer(path: &Path) -> Result<IMFSinkWriter> {
    unsafe {
        let mut a = None;
        MFCreateAttributes(&mut a, 2)?;
        let a = a.ok_or_else(none)?;
        a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        // Its own waiting can last for ever when one stream runs ahead of the other. See `room`.
        a.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        let p = win::wide(path);
        MFCreateSinkWriterFromURL(PCWSTR(p.as_ptr()), None, &a)
    }
}

/// Copy picture and sound as they are into an ordinary MP4. Reads as far as the file is whole,
/// which is how a recording that was cut off is rescued.
pub fn repack(from: &Path, to: &Path) -> Result<()> {
    unsafe {
        let r = open(from)?;
        let w = writer(to)?;
        let mut map = vec![];
        let mut n = 0;
        while let Ok(t) = r.GetNativeMediaType(n, 0) {
            r.SetStreamSelection(n, true)?;
            r.SetCurrentMediaType(n, None, &t)?;
            let s = w.AddStream(&t)?;
            w.SetInputMediaType(s, &t, None)?;
            map.push(s);
            n += 1;
        }
        w.BeginWriting()?;
        let (mut open, mut wrote) = (map.len(), 0u64);
        while open > 0 {
            let (mut i, mut flags, mut s) = (0, 0, None);
            if let Err(e) = r.ReadSample(ANY, 0, Some(&mut i), Some(&mut flags), None, Some(&mut s)) {
                if wrote == 0 {
                    return Err(e);
                }
                jab_core::log::write(&format!("video is whole only up to a point: {e}"));
                break;
            }
            if let (Some(s), Some(&to)) = (s, map.get(i as usize)) {
                // Packed samples are small, a few KB each.
                room(&w, to, 1500);
                w.WriteSample(to, &s)?;
                wrote += 1;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                open -= 1;
            }
        }
        if wrote == 0 {
            return Err(fault("the video is empty"));
        }
        w.Finalize()
    }
}

/// Sorted, joined where they touch, and kept inside the video.
pub fn tidy(cuts: &[Span], len: i64) -> Vec<Span> {
    let mut v: Vec<Span> = cuts.iter().map(|c| (c.0.clamp(0, len), c.1.clamp(0, len))).filter(|c| c.1 > c.0).collect();
    v.sort();
    let mut out: Vec<Span> = vec![];
    for c in v {
        match out.last_mut() {
            Some(l) if c.0 <= l.1 => l.1 = l.1.max(c.1),
            _ => out.push(c),
        }
    }
    out
}
/// Where a moment lands once the cuts are gone. A moment inside a cut lands where the cut was.
pub fn after_cuts(cuts: &[Span], t: i64) -> i64 {
    t - cuts.iter().map(|c| (t.min(c.1) - c.0).max(0)).sum::<i64>()
}
pub fn is_cut(cuts: &[Span], t: i64) -> bool {
    cuts.iter().any(|c| t >= c.0 && t < c.1)
}

/// Write a copy without the cut stretches, exact to the frame. `tell` gets the share done and may
/// return false to give up.
pub fn cut(from: &Path, to: &Path, cuts: &[Span], tell: &dyn Fn(f32) -> bool) -> Result<bool> {
    unsafe {
        let r = open(from)?;
        let info = details(&r)?;
        let cuts = tidy(cuts, info.len);
        let total = after_cuts(&cuts, info.len);
        if total < info.frame() {
            return Err(fault("nothing is left of the video"));
        }
        select_picture(&r)?;
        let sink = writer(to)?;
        let (w, h) = (info.w & !1, info.h & !1);
        let video = sink.AddStream(&h264(w, h, info.fps)?)?;
        let nv12 = picture(&MFVideoFormat_NV12, w, h, info.fps)?;
        // Same labels in and out, so the numbers pass through unchanged.
        nv12.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        nv12.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        sink.SetInputMediaType(video, &nv12, None)?;
        let audio = if info.sound {
            r.SetStreamSelection(AUDIO, true)?;
            r.SetCurrentMediaType(AUDIO, None, &pcm()?)?;
            let s = sink.AddStream(&aac()?)?;
            sink.SetInputMediaType(s, &pcm()?, None)?;
            Some(s)
        } else {
            None
        };
        sink.BeginWriting()?;
        let frame = info.frame();
        let mut open = 1 + audio.is_some() as u32;
        let mut frames = 0i64;
        while open > 0 {
            let (mut i, mut flags, mut at, mut s) = (0, 0, 0, None);
            r.ReadSample(ANY, 0, Some(&mut i), Some(&mut flags), Some(&mut at), Some(&mut s))?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                open -= 1;
            }
            let Some(s) = s else { continue };
            let kind = r.GetCurrentMediaType(i)?.GetMajorType()?;
            if kind == MFMediaType_Video {
                // A frame stays when its middle does, so a cut takes whole frames at both ends.
                if !is_cut(&cuts, at + frame / 2) {
                    let f = raw(&r, &s, at, &info)?;
                    let t = after_cuts(&cuts, at).max(frames * frame / 2);
                    room(&sink, video, 30);
                    put(&sink, video, &buffer(&f.px)?, t, frame)?;
                    frames += 1;
                }
                if !tell((at as f32 / info.len.max(1) as f32).min(1.0)) {
                    drop(sink);
                    return Ok(false);
                }
            } else if let Some(stream) = audio {
                let b = s.ConvertToContiguousBuffer()?;
                let (mut p, mut n) = (std::ptr::null_mut(), 0);
                b.Lock(&mut p, None, Some(&mut n))?;
                let all = std::slice::from_raw_parts(p, n as usize & !3).to_vec();
                b.Unlock()?;
                let time = |k: usize| at + (k / 4) as i64 * SECOND / RATE as i64;
                // Runs of sound between cuts.
                let mut k = 0;
                while k < all.len() {
                    let gone = is_cut(&cuts, time(k));
                    let mut e = k;
                    while e < all.len() && is_cut(&cuts, time(e)) == gone {
                        e += 4;
                    }
                    if !gone {
                        put(&sink, stream, &buffer(&all[k..e])?, after_cuts(&cuts, time(k)), time(e) - time(k))?;
                    }
                    k = e;
                }
            }
        }
        sink.Finalize()?;
        Ok(true)
    }
}

/// Finish recordings that were cut off: `rec-<name>.mp4` becomes `<name>.mp4`. A file still being
/// written is locked and left alone. Returns how many were saved.
pub fn rescue(root: &Path) -> usize {
    let files = std::fs::read_dir(root).into_iter().flatten().flatten().flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten());
    let mut saved = 0;
    for f in files {
        let from = f.path();
        let name = f.file_name().to_string_lossy().into_owned();
        if name.starts_with("part-") && name.ends_with(".mp4") && free(&from) {
            // Half of a second copy; the recording it was made from is still there.
            let _ = std::fs::remove_file(&from);
            continue;
        }
        let Some(last) = name.strip_prefix("rec-").filter(|n| n.ends_with(".mp4")) else { continue };
        if !free(&from) {
            continue;
        }
        let to = from.with_file_name(last);
        match finish(&from, &to) {
            Ok(()) => saved += 1,
            Err(e) => jab_core::log::write(&format!("could not rescue {name}: {e}")),
        }
    }
    saved
}
fn free(p: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(p).is_ok()
}

/// Turn the recorder's working file into the finished video. The working file goes only once the
/// finished one is in place; without room for a second copy it is used as it is.
pub fn finish(from: &Path, to: &Path) -> io::Result<()> {
    let part = to.with_file_name(format!("part-{}", to.file_name().unwrap_or_default().to_string_lossy()));
    let ok = repack(from, &part);
    if let Err(e) = &ok {
        jab_core::log::write(&format!("video kept in its working form: {e}"));
        let _ = std::fs::remove_file(&part);
        // Only something that opens deserves its place in the library.
        info(from).map_err(|e| io::Error::other(e.to_string()))?;
        return std::fs::rename(from, to);
    }
    std::fs::rename(&part, to)?;
    let _ = std::fs::remove_file(from);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_are_joined_and_kept_inside() {
        assert_eq!(tidy(&[(50, 70), (-5, 10), (60, 90), (95, 95), (99, 140)], 100), [(0, 10), (50, 90), (99, 100)]);
    }
    #[test]
    fn times_move_up_by_what_was_cut_before_them() {
        let c = [(10, 20), (50, 60)];
        assert_eq!([5, 15, 30, 55, 80].map(|t| after_cuts(&c, t)), [5, 10, 20, 40, 60]);
    }

    /// Two seconds: red, then blue, with a tone.
    fn sample(p: &Path) {
        start().unwrap();
        let (w, h, fps) = (320usize, 180usize, 30);
        let s = writer(p).unwrap();
        unsafe {
            let v = s.AddStream(&h264(w as u32, h as u32, (fps, 1)).unwrap()).unwrap();
            s.SetInputMediaType(v, &picture(&MFVideoFormat_NV12, w as u32, h as u32, (fps, 1)).unwrap(), None).unwrap();
            let a = s.AddStream(&aac().unwrap()).unwrap();
            s.SetInputMediaType(a, &pcm().unwrap(), None).unwrap();
            s.BeginWriting().unwrap();
            for n in 0..60 {
                // BT.709 for (229, 56, 59) and (30, 136, 229).
                let (y, u, vv) = if n < 30 { (90, 113, 204) } else { (118, 183, 80) };
                let mut px = vec![y; w * h];
                px.extend([u, vv].repeat(w * h / 4));
                let at = n * SECOND / fps as i64;
                put(&s, v, &buffer(&px).unwrap(), at, SECOND / fps as i64).unwrap();
                let tone: Vec<u8> = (0..1600).flat_map(|k| { let x = ((n * 1600 + k) as f32 * 0.13).sin() * 8000.0; [x as i16, x as i16] }).flat_map(i16::to_le_bytes).collect();
                put(&s, a, &buffer(&tone).unwrap(), at, SECOND / fps as i64).unwrap();
            }
            s.Finalize().unwrap();
        }
    }
    fn near(i: &Image, want: [u8; 3]) -> bool {
        let p = &i.px[(i.w as usize * (i.h as usize / 2) + i.w as usize / 2) * 4..][..3];
        p.iter().zip([want[2], want[1], want[0]]).all(|(a, b)| a.abs_diff(b) < 10)
    }
    const RED: [u8; 3] = [229, 56, 59];
    const BLUE: [u8; 3] = [30, 136, 229];

    #[test]
    fn cutting_removes_exactly_the_chosen_stretch() {
        let d = std::env::temp_dir().join(format!("jab-media-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (a, b, g) = (d.join("a.mp4"), d.join("b.mp4"), d.join("g.gif"));
        sample(&a);
        let f = Frames::open(&a).unwrap();
        assert_eq!((f.info.w, f.info.h, f.info.fps, f.info.sound), (320, 180, (30, 1), true));
        assert!(near(&f.at(SECOND / 2).unwrap().image(), RED), "colours survive reading");
        assert!(near(&f.at(SECOND - SECOND / 30).unwrap().image(), RED), "last red frame");
        assert!(near(&f.at(SECOND).unwrap().image(), BLUE), "first blue frame");
        assert!(near(&f.at(SECOND * 2).unwrap().image(), BLUE), "the very end still has a picture");

        // Half a second out of the red part: blue now starts at 0.5 s.
        assert!(cut(&a, &b, &[(SECOND / 4, SECOND * 3 / 4)], &|_| true).unwrap());
        let c = Frames::open(&b).unwrap();
        assert!((c.info.len - SECOND * 3 / 2).abs() < SECOND / 20, "{}", c.info.len);
        assert!(c.info.sound);
        assert!(near(&c.at(SECOND / 2 - SECOND / 30).unwrap().image(), RED));
        assert!(near(&c.at(SECOND / 2 + SECOND / 30).unwrap().image(), BLUE));
        assert!(!cut(&a, &d.join("c.mp4"), &[], &|x| x < 0.3).unwrap(), "can be given up");
        assert!(cut(&a, &d.join("e.mp4"), &[(0, SECOND * 3)], &|_| true).is_err(), "nothing left is an error");

        assert!(gif(&a, &g, &[(0, SECOND / 2)], 10, 160, &|_| true).unwrap());
        let n = std::fs::read(&g).unwrap();
        assert!(n.starts_with(b"GIF89a") && n.windows(11).any(|w| w == b"NETSCAPE2.0"), "repeats");
        assert_eq!((n[6], n[8]), (160, 90));
        if let Some(dir) = std::env::var_os("JAB_LOOK") {
            for p in [&a, &b, &g] {
                std::fs::copy(p, Path::new(&dir).join(p.file_name().unwrap())).unwrap();
            }
        }
        drop((f, c));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
