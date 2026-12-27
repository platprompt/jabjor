//! Screen to MP4: Windows.Graphics.Capture for the picture, Media Foundation for encoding.
use crate::audio::{to_pcm, Track, BLOCK};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed},
        Arc, Mutex,
    },
    thread::{sleep, JoinHandle},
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
    pub tracks: Vec<Arc<Mutex<Track>>>,
    /// The moment recording begins, `i64::MAX` until it comes. The job is handed over earlier, when a
    /// countdown starts, so everything is ready by then.
    pub epoch: Arc<AtomicI64>,
}

#[derive(Default)]
pub struct Control {
    pub stop: AtomicBool,
    /// Throw the recording away once stopped.
    pub discard: AtomicBool,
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

struct Writer {
    sink: IMFSinkWriter,
    video: u32,
    audio: u32,
}
/// Made on one thread and used on another, which Media Foundation allows.
unsafe impl Send for Writer {}

/// Pictures the encoder may be behind before new ones are left out.
const BEHIND: u64 = 40;
/// Graphics memory for pictures taken before the video file is ready.
const EARLY_BYTES: usize = 384 << 20;

/// Sound is always there, silent if need be, so the microphone can be turned on halfway through.
unsafe fn writer(path: &Path, dev: &ID3D11Device, w: u32, h: u32, fps: u32) -> Result<Writer> {
    let mut token = 0;
    let mut manager = None;
    MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
    let manager = manager.ok_or(Error::from(E_POINTER))?;
    manager.ResetDevice(dev, token)?;

    let mut attrs = None;
    MFCreateAttributes(&mut attrs, 4)?;
    let attrs = attrs.ok_or(Error::from(E_POINTER))?;
    attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
    attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager)?;
    // Left on, a write waits for the other stream to catch up. Picture and sound come from the same
    // loop, so after a hiccup that wait would never end.
    attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
    // Written in self-contained pieces, so a crash or power cut loses seconds and not the recording.
    attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_FMPEG4)?;
    let url = jab_core::win::wide(path);
    let sink = MFCreateSinkWriterFromURL(PCWSTR(url.as_ptr()), None, &attrs)?;

    let video = sink.AddStream(&jab_media::h264(w, h, (fps, 1))?)?;
    sink.SetInputMediaType(video, &jab_media::picture(&MFVideoFormat_NV12, w, h, (fps, 1))?, None)?;
    let audio = sink.AddStream(&jab_media::aac()?)?;
    sink.SetInputMediaType(audio, &jab_media::pcm()?, None)?;
    sink.BeginWriting()?;
    Ok(Writer { sink, video, audio })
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

type Warm = JoinHandle<Option<Writer>>;

/// What takes long, begun before the area is known. Loading the graphics card's encoder takes from
/// half a second to four, so that happens on its own thread and nothing here waits for it.
pub struct Ready {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    shared: IDirect3DDevice,
    warm: Option<Warm>,
    temp: PathBuf,
}
impl Drop for Ready {
    fn drop(&mut self) {
        if let Some(w) = self.warm.take() {
            drop(w.join());
        }
        let _ = std::fs::remove_file(&self.temp);
    }
}

pub fn prepare() -> Result<Ready> {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
        let (mut dev, mut ctx) = (None, None);
        D3D11CreateDevice(
            None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx),
        )?;
        let (dev, ctx) = (dev.ok_or(Error::from(E_POINTER))?, ctx.ok_or(Error::from(E_POINTER))?);
        let _ = dev.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        let shared: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dev.cast::<IDXGIDevice>()?)?.cast()?;
        let temp = std::env::temp_dir().join(format!("jabjor-{}.mp4", std::process::id()));
        // A small throwaway writer, kept open, makes the real one quick to create.
        let (d, t) = (dev.clone(), temp.clone());
        let warm = std::thread::spawn(move || {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL).ok()?;
            // Clear what a cancelled recorder left behind. A file still in use refuses, which is fine.
            for f in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
                let n = f.file_name().to_string_lossy().into_owned();
                if n.starts_with("jabjor-") && n.ends_with(".mp4") {
                    let _ = std::fs::remove_file(f.path());
                }
            }
            writer(&t, &d, 640, 360, 30).ok()
        });
        // The first use of screen capture loads a good deal too.
        let _ = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>();
        Ok(Ready { dev, ctx, shared, warm: Some(warm), temp })
    }
}

const SHORTEST_MS: u64 = 300;
const BLOCK_100NS: i64 = 100_000;

/// A picture on its way to the encoder.
struct Shot {
    picture: ID3D11Texture2D,
    /// Counted from the start of the video.
    number: i64,
    /// The same picture as the one before; copied only when its turn comes.
    again: bool,
}
/// Pictures and sound that the video file has not taken yet.
#[derive(Default)]
struct Queue {
    shots: VecDeque<Shot>,
    /// Pictures in `shots` that take memory of their own.
    held: usize,
    sound: VecDeque<Vec<u8>>,
    blocks: i64,
}
impl Queue {
    fn picture(&mut self, picture: ID3D11Texture2D, number: i64, again: bool) {
        self.held += !again as usize;
        self.shots.push_back(Shot { picture, number, again });
    }
    /// Hand over what there is, pictures only as fast as the encoder takes them. `all` waits for that.
    unsafe fn feed(&mut self, out: &Writer, dev: &ID3D11Device, ctx: &ID3D11DeviceContext, (w, h): (u32, u32), frame_len: i64, all: bool) -> Result<()> {
        // Sound first: the writer holds pictures back while it waits for sound of the same moment.
        while let Some(b) = self.sound.pop_front() {
            jab_media::put(&out.sink, out.audio, &jab_media::buffer(&b)?, self.blocks * BLOCK_100NS, BLOCK_100NS)?;
            self.blocks += 1;
        }
        let (mut last, mut still) = (0, 0);
        while !self.shots.is_empty() {
            let behind = jab_media::waiting(&out.sink, out.video);
            if behind > BEHIND && still < 250 {
                if !all {
                    break;
                }
                // Nothing moved for half a second: only going on helps.
                still = if behind == last { still + 1 } else { 0 };
                last = behind;
                sleep(Duration::from_millis(2));
                continue;
            }
            let Some(s) = self.shots.pop_front() else { break };
            self.held -= !s.again as usize;
            let picture = if s.again {
                let t = texture(dev, w, h, DXGI_FORMAT_NV12)?;
                ctx.CopyResource(&t, &s.picture);
                t
            } else {
                s.picture
            };
            let buf = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &picture, 0, false)?;
            buf.SetCurrentLength(w * h * 3 / 2)?;
            jab_media::put(&out.sink, out.video, &buf, s.number * frame_len, frame_len)?;
        }
        Ok(())
    }
}

/// The real writer, and the throwaway one that has to stay open beside it.
type Opening = JoinHandle<Result<(Writer, Option<Writer>)>>;

fn opened(o: Opening) -> Result<(Writer, Option<Writer>)> {
    o.join().unwrap_or_else(|_| Err(Error::new(E_FAIL, "the video file could not be created")))
}

/// Records from `job.epoch` until `ctl.stop`. Returns once the file is complete.
pub fn record(mut ready: Ready, job: &Job, ctl: &Control, path: &Path) -> Result<()> {
    let (w, h) = ((job.rect.right - job.rect.left) as u32, (job.rect.bottom - job.rect.top) as u32);
    let (warm, dev, to, fps) = (ready.warm.take(), ready.dev.clone(), path.to_path_buf(), job.fps);
    let mut opening = Some(std::thread::spawn(move || unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
        let warm = warm.and_then(|w| w.join().ok()).flatten();
        Ok((writer(&to, &dev, w, h, fps)?, warm))
    }));
    let r = unsafe { run(&ready, job, ctl, (w, h), &mut opening) };
    // Ended early: whoever cleans up needs the file to be closed.
    if let Some(o) = opening.take() {
        drop(opened(o));
    }
    r
}

unsafe fn run(ready: &Ready, job: &Job, ctl: &Control, (w, h): (u32, u32), opening: &mut Option<Opening>) -> Result<()> {
    let (dev, ctx, shared) = (&ready.dev, &ready.ctx, &ready.shared);
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    let item: GraphicsCaptureItem = interop.CreateForMonitor(HMONITOR(job.monitor as _))?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(shared, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, item.Size()?)?;
    let session = pool.CreateCaptureSession(&item)?;
    let _ = session.SetIsCursorCaptureEnabled(job.cursor);
    let _ = session.SetIsBorderRequired(false);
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
    // Keep the picture fresh until recording begins.
    let (t0, mut seen) = (now(), false);
    let epoch = loop {
        seen |= refresh()?;
        let epoch = job.epoch.load(Relaxed);
        if epoch == i64::MAX {
            if ctl.stop.load(Relaxed) {
                return Ok(());
            }
        } else if seen {
            break epoch;
        } else if now() - t0.max(epoch) > 100_000_000 {
            return Err(Error::new(E_FAIL, "หน้าจอไม่ส่งภาพมาให้อัด"));
        }
        sleep(Duration::from_millis(5));
    };
    ctl.started.store(true, Relaxed);
    let since = || (now() - epoch) / 10_000;
    jab_core::log::write(&format!("{w}x{h} started, first picture after {} ms", since()));

    let frame_len = 10_000_000 / job.fps as i64;
    let most = EARLY_BYTES / (w * h * 3 / 2) as usize;
    let (mut frames, mut blocks_seen, mut missed) = (0i64, 0i64, 0u32);
    let mut queue = Queue::default();
    let mut out: Option<(Writer, Option<Writer>)> = None;
    // The file has caught up with what happened while it was being made.
    let mut level = false;
    let (mut new, mut before): (bool, Option<ID3D11Texture2D>) = (true, None);
    // Paused spans in real time since the epoch.
    let mut pauses: Vec<(i64, i64)> = vec![];
    let was_paused = |p: &[(i64, i64)], t: i64| p.iter().any(|&(a, b)| t >= a && t < b);

    let mut listen = |until: i64, pauses: &[(i64, i64)], queue: &mut Queue| {
        while (blocks_seen + 1) * BLOCK_100NS <= until {
            let mut b = [[0.0; 2]; BLOCK];
            for t in &job.tracks {
                t.lock().unwrap().mix(&mut b);
            }
            if !was_paused(pauses, blocks_seen * BLOCK_100NS) {
                queue.sound.push_back(to_pcm(&b));
            }
            blocks_seen += 1;
        }
    };

    let end = loop {
        let t = now() - epoch;
        // Stopped within the first moment, paused or not: go on until there is enough for a file
        // that opens. Without a single packet of sound it would not.
        let stopping = ctl.stop.load(Relaxed);
        let short = stopping && ctl.active_ms.load(Relaxed) < SHORTEST_MS;
        let paused = ctl.paused.load(Relaxed) && !short;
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
        if out.is_none() && opening.as_ref().is_some_and(|o| o.is_finished()) {
            out = opening.take().map(opened).transpose()?;
            jab_core::log::write(&format!("video file ready after {} ms", since()));
        }
        new |= refresh()?;
        // Constant frame rate: repeat the last picture whenever the screen was still or we ran late.
        while frames * frame_len <= active && !paused {
            let full = match &out {
                Some((o, _)) if level => jab_media::waiting(&o.sink, o.video) > BEHIND,
                _ => queue.held >= most,
            };
            let again = match &before {
                // The PC cannot keep up: the picture before stays a little longer, sound goes on.
                Some(_) if level && full => {
                    frames += 1;
                    missed += 1;
                    continue;
                }
                Some(p) if !level && (full || !new) => {
                    missed += (full && new) as u32;
                    Some(p.clone())
                }
                _ => None,
            };
            if let Some(p) = again {
                queue.picture(p, frames, true);
            } else {
                let f = texture(dev, w, h, DXGI_FORMAT_NV12)?;
                convert.run(&f)?;
                before = Some(f.clone());
                queue.picture(f, frames, false);
                new = false;
            }
            frames += 1;
            if let Some((o, _)) = &out {
                queue.feed(o, dev, ctx, (w, h), frame_len, false)?;
                level |= queue.shots.is_empty();
            }
        }
        // Sound packets arrive late, so mix a little behind the picture.
        listen(t - 2_000_000, &pauses, &mut queue);
        if let Some((o, _)) = &out {
            queue.feed(o, dev, ctx, (w, h), frame_len, false)?;
        }
        if stopping && !short {
            break t;
        }
        let next = if paused { 200_000 } else { (frames * frame_len - active).clamp(10_000, 200_000) };
        sleep(Duration::from_micros(next as u64 / 10));
    };
    let _ = session.Close();
    let _ = pool.Close();
    sleep(Duration::from_millis(200));
    listen(end, &pauses, &mut queue);
    // Stopped before the file was even ready: it still gets everything.
    if let Some(o) = opening.take() {
        out = Some(opened(o)?);
        jab_core::log::write(&format!("video file ready after {} ms", since()));
    }
    let Some((o, _warm)) = &out else { return Err(Error::from(E_POINTER)) };
    queue.feed(o, dev, ctx, (w, h), frame_len, true)?;
    if missed > 0 {
        jab_core::log::write(&format!("{missed} of {frames} pictures were left out, the PC was too busy"));
    }
    o.sink.Finalize()
}
