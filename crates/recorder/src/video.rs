//! Screen to MP4: Windows.Graphics.Capture for the picture, Media Foundation for encoding.
use crate::audio::{to_pcm, Source, BLOCK, RATE};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        Arc,
    },
    thread::sleep,
    time::Duration,
};
use windows::{
    core::*,
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIDevice},
            Gdi::HMONITOR,
        },
        Media::MediaFoundation::*,
        System::{
            Performance::*,
            WinRT::{Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop, *},
        },
    },
};

pub struct Job {
    pub monitor: isize,
    /// Relative to the monitor, even width and height.
    pub rect: RECT,
    pub fps: u32,
    pub cursor: bool,
    pub system_audio: bool,
    pub microphone: bool,
}

#[derive(Default)]
pub struct Control {
    pub stop: AtomicBool,
    pub paused: AtomicBool,
    /// Set once the first picture has arrived.
    pub started: AtomicBool,
    /// Recorded time so far, pauses excluded.
    pub active_ms: AtomicU64,
}

/// Performance counter in 100 ns units, the clock WASAPI stamps its packets with.
pub fn now() -> i64 {
    unsafe {
        let (mut c, mut f) = (0, 0);
        let _ = QueryPerformanceCounter(&mut c);
        let _ = QueryPerformanceFrequency(&mut f);
        (c as i128 * 10_000_000 / f as i128) as i64
    }
}

const fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

struct Writer {
    sink: IMFSinkWriter,
    video: u32,
    audio: Option<u32>,
}

unsafe fn writer(path: &Path, dev: &ID3D11Device, w: u32, h: u32, fps: u32, audio: bool) -> Result<Writer> {
    let mut token = 0;
    let mut manager = None;
    MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
    let manager = manager.ok_or(Error::from(E_POINTER))?;
    manager.ResetDevice(dev, token)?;

    let mut attrs = None;
    MFCreateAttributes(&mut attrs, 3)?;
    let attrs = attrs.ok_or(Error::from(E_POINTER))?;
    attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
    attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager)?;
    let url = jab_core::win::wide(path);
    let sink = MFCreateSinkWriterFromURL(PCWSTR(url.as_ptr()), None, &attrs)?;

    // About 7.5 Mbit/s at 1080p30: small text stays readable.
    let bits = (w as u64 * h as u64 * fps as u64 * 12 / 100).clamp(1_500_000, 40_000_000) as u32;
    let kind = |sub: &GUID| -> Result<IMFMediaType> {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        Ok(t)
    };
    let out = kind(&MFVideoFormat_H264)?;
    out.SetUINT32(&MF_MT_AVG_BITRATE, bits)?;
    out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
    out.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
    out.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
    out.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
    out.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
    let video = sink.AddStream(&out)?;
    sink.SetInputMediaType(video, &kind(&MFVideoFormat_NV12)?, None)?;

    let audio = if audio {
        let kind = |sub: &GUID, bytes_per_sec: u32| -> Result<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, sub)?;
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_sec)?;
            Ok(t)
        };
        let s = sink.AddStream(&kind(&MFAudioFormat_AAC, 24_000)?)?;
        let pcm = kind(&MFAudioFormat_PCM, RATE as u32 * 4)?;
        pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        sink.SetInputMediaType(s, &pcm, None)?;
        Some(s)
    } else {
        None
    };
    sink.BeginWriting()?;
    Ok(Writer { sink, video, audio })
}

impl Writer {
    unsafe fn put(&self, stream: u32, buf: &IMFMediaBuffer, at: i64, len: i64) -> Result<()> {
        let s = MFCreateSample()?;
        s.AddBuffer(buf)?;
        s.SetSampleTime(at)?;
        s.SetSampleDuration(len)?;
        self.sink.WriteSample(stream, &s)
    }
}

/// Converts screen colours to video colours on the graphics card. Done here rather than left to
/// Media Foundation, which picks the BT.601 matrix for small pictures and shifts every colour.
struct Converter {
    dev: ID3D11VideoDevice,
    ctx: ID3D11VideoContext,
    list: ID3D11VideoProcessorEnumerator,
    vp: ID3D11VideoProcessor,
    input: ID3D11VideoProcessorInputView,
}
impl Converter {
    unsafe fn new(dev: &ID3D11Device, ctx: &ID3D11DeviceContext, from: &ID3D11Texture2D, w: u32, h: u32, fps: u32) -> Result<Converter> {
        let (dev, ctx): (ID3D11VideoDevice, ID3D11VideoContext) = (dev.cast()?, ctx.cast()?);
        let rate = DXGI_RATIONAL { Numerator: fps, Denominator: 1 };
        let list = dev.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: w,
            InputHeight: h,
            OutputFrameRate: rate,
            OutputWidth: w,
            OutputHeight: h,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_QUALITY,
        })?;
        let vp = dev.CreateVideoProcessor(&list, 0)?;
        let c1: ID3D11VideoContext1 = ctx.cast()?;
        c1.VideoProcessorSetStreamColorSpace1(&vp, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
        c1.VideoProcessorSetOutputColorSpace1(&vp, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
        ctx.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
        let d = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
        let mut input = None;
        dev.CreateVideoProcessorInputView(from, &list, &d, Some(&mut input))?;
        Ok(Converter { dev, ctx, list, vp, input: input.ok_or(Error::from(E_POINTER))? })
    }
    unsafe fn run(&self, to: &ID3D11Texture2D) -> Result<()> {
        let d = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() };
        let mut view = None;
        self.dev.CreateVideoProcessorOutputView(to, &self.list, &d, Some(&mut view))?;
        let view = view.ok_or(Error::from(E_POINTER))?;
        let mut s = [D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: std::mem::ManuallyDrop::new(Some(self.input.clone())),
            ..Default::default()
        }];
        let r = self.ctx.VideoProcessorBlt(&self.vp, &view, 0, &s);
        std::mem::ManuallyDrop::drop(&mut s[0].pInputSurface);
        r
    }
}

fn texture(dev: &ID3D11Device, w: u32, h: u32, format: DXGI_FORMAT) -> Result<ID3D11Texture2D> {
    let d = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        ..Default::default()
    };
    let mut t = None;
    unsafe { dev.CreateTexture2D(&d, None, Some(&mut t))? };
    t.ok_or(Error::from(E_POINTER))
}

/// Everything slow, done before the area is known. Loading the graphics card's encoder takes from
/// half a second to four; a small throwaway writer kept open makes the real one quick to create.
pub struct Ready {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    shared: IDirect3DDevice,
    _warm: Option<Writer>,
    temp: std::path::PathBuf,
}
impl Drop for Ready {
    fn drop(&mut self) {
        self._warm = None;
        let _ = std::fs::remove_file(&self.temp);
    }
}

pub fn prepare() -> Result<Ready> {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let (mut dev, mut ctx) = (None, None);
        D3D11CreateDevice(
            None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx),
        )?;
        let (dev, ctx) = (dev.ok_or(Error::from(E_POINTER))?, ctx.ok_or(Error::from(E_POINTER))?);
        let _ = dev.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        let shared: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dev.cast::<IDXGIDevice>()?)?.cast()?;
        // Clear what a cancelled recorder left behind. A file still in use refuses, which is fine.
        for f in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
            let n = f.file_name().to_string_lossy().into_owned();
            if n.starts_with("jabjor-") && n.ends_with(".mp4") {
                let _ = std::fs::remove_file(f.path());
            }
        }
        let temp = std::env::temp_dir().join(format!("jabjor-{}.mp4", std::process::id()));
        let _warm = writer(&temp, &dev, 640, 360, 30, true).ok();
        Ok(Ready { dev, ctx, shared, _warm, temp })
    }
}

/// Records until `ctl.stop`. Returns once the file is complete.
pub fn record(ready: &Ready, job: &Job, ctl: &Control, path: &Path) -> Result<()> {
    unsafe {
        let begun = std::time::Instant::now();
        let (dev, ctx, shared) = (&ready.dev, &ready.ctx, &ready.shared);
        let (w, h) = ((job.rect.right - job.rect.left) as u32, (job.rect.bottom - job.rect.top) as u32);

        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = interop.CreateForMonitor(HMONITOR(job.monitor as _))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(shared, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, item.Size()?)?;
        let session = pool.CreateCaptureSession(&item)?;
        let _ = session.SetIsCursorCaptureEnabled(job.cursor);
        let _ = session.SetIsBorderRequired(false);

        let out = writer(path, dev, w, h, job.fps, job.system_audio || job.microphone)?;
        let latest = texture(dev, w, h, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        let convert = Converter::new(dev, ctx, &latest, w, h, job.fps)?;
        session.StartCapture()?;

        let crop = D3D11_BOX {
            left: job.rect.left as u32, top: job.rect.top as u32, front: 0,
            right: job.rect.right as u32, bottom: job.rect.bottom as u32, back: 1,
        };
        // Copy the newest frame, dropping older ones. The screen sends frames only when it changes.
        let refresh = || -> Result<bool> {
            let mut new = None;
            while let Ok(f) = pool.TryGetNextFrame() {
                new = Some(f);
            }
            let Some(f) = new else { return Ok(false) };
            let t: ID3D11Texture2D = f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            t.GetDesc(&mut d);
            if d.Width >= crop.right && d.Height >= crop.bottom {
                ctx.CopySubresourceRegion(&latest, 0, 0, 0, 0, &t, 0, Some(&crop));
            }
            Ok(true)
        };
        let t0 = now();
        while !refresh()? {
            if now() - t0 > 30_000_000 {
                return Err(Error::new(E_FAIL, "หน้าจอไม่ส่งภาพมาให้อัด"));
            }
            sleep(Duration::from_millis(5));
        }

        // Time zero for picture and sound.
        let epoch = now();
        ctl.started.store(true, Relaxed);
        jab_core::log::write(&format!("{w}x{h} started {} ms after the area was chosen", begun.elapsed().as_millis()));
        let stop_audio = Arc::new(AtomicBool::new(false));
        let mut sources = vec![];
        for (on, loopback) in [(job.system_audio, true), (job.microphone, false)] {
            if on {
                sources.push(Source::start(loopback, epoch, stop_audio.clone()));
            }
        }

        const BLOCK_100NS: i64 = 100_000;
        let frame_len = 10_000_000 / job.fps as i64;
        let (mut frames, mut blocks_seen, mut blocks_out) = (0i64, 0i64, 0i64);
        // Paused spans in real time since the epoch.
        let mut pauses: Vec<(i64, i64)> = vec![];
        let was_paused = |p: &[(i64, i64)], t: i64| p.iter().any(|&(a, b)| t >= a && t < b);

        let mut sound = |until: i64, pauses: &[(i64, i64)]| -> Result<()> {
            let Some(stream) = out.audio else { return Ok(()) };
            while (blocks_seen + 1) * BLOCK_100NS <= until {
                let mut b = [[0.0; 2]; BLOCK];
                for s in &sources {
                    s.track.lock().unwrap().mix(&mut b);
                }
                if !was_paused(pauses, blocks_seen * BLOCK_100NS) {
                    let pcm = to_pcm(&b);
                    let buf = MFCreateMemoryBuffer(pcm.len() as u32)?;
                    let mut p = std::ptr::null_mut();
                    buf.Lock(&mut p, None, None)?;
                    std::ptr::copy_nonoverlapping(pcm.as_ptr(), p, pcm.len());
                    buf.Unlock()?;
                    buf.SetCurrentLength(pcm.len() as u32)?;
                    out.put(stream, &buf, blocks_out * BLOCK_100NS, BLOCK_100NS)?;
                    blocks_out += 1;
                }
                blocks_seen += 1;
            }
            Ok(())
        };

        let end = loop {
            let t = now() - epoch;
            let stopping = ctl.stop.load(Relaxed);
            let paused = ctl.paused.load(Relaxed);
            match pauses.last_mut() {
                Some(p) if p.1 == i64::MAX => {
                    if !paused {
                        p.1 = t;
                    }
                }
                _ if paused => pauses.push((t, i64::MAX)),
                _ => {}
            }
            let away: i64 = pauses.iter().map(|&(a, b)| b.min(t) - a).sum();
            let active = t - away;
            ctl.active_ms.store((active / 10_000) as u64, Relaxed);
            refresh()?;
            // Constant frame rate: repeat the last picture whenever the screen was still or we ran late.
            while frames * frame_len <= active && !paused {
                let f = texture(dev, w, h, DXGI_FORMAT_NV12)?;
                convert.run(&f)?;
                let buf = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &f, 0, false)?;
                buf.SetCurrentLength(w * h * 3 / 2)?;
                out.put(out.video, &buf, frames * frame_len, frame_len)?;
                frames += 1;
            }
            // Sound packets arrive late, so mix a little behind the picture.
            sound(t - 2_000_000, &pauses)?;
            if stopping {
                break t;
            }
            let next = if paused { 200_000 } else { (frames * frame_len - active).clamp(10_000, 200_000) };
            sleep(Duration::from_micros(next as u64 / 10));
        };
        let _ = session.Close();
        let _ = pool.Close();
        if out.audio.is_some() {
            sleep(Duration::from_millis(200));
        }
        sound(end, &pauses)?;
        stop_audio.store(true, Relaxed);
        let done = out.sink.Finalize();
        sources.into_iter().for_each(Source::join);
        drop(out);
        done
    }
}
