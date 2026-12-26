//! Captures system sound and the microphone, each on its own thread, onto one shared timeline.
use crate::video::now;
use jab_core::log;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering::Relaxed},
        Arc, Mutex,
    },
    thread::{sleep, JoinHandle},
    time::Duration,
};
use windows::{
    core::*,
    Win32::{Devices::FunctionDiscovery::PKEY_Device_FriendlyName, Media::Audio::*, System::Com::*},
};

pub const RATE: u64 = 48_000;
/// 10 ms of stereo sound.
pub const BLOCK: usize = 480;
/// Smaller gaps between packets are clock jitter, not silence.
const JITTER: u64 = RATE * 30 / 1000;

/// Sound placed by time. `pos` counts frames since recording began.
#[derive(Default)]
pub struct Track {
    data: VecDeque<[f32; 2]>,
    read: u64,
}
impl Track {
    /// Put a packet that was captured at frame `at`. Silence before it is filled in, because
    /// Windows sends nothing at all while no program is playing sound. What overlaps is dropped:
    /// a sound card whose clock runs fast would otherwise fall further behind the picture every minute.
    pub fn put(&mut self, at: u64, frames: impl Iterator<Item = [f32; 2]>) {
        let end = self.read + self.data.len() as u64;
        if at > end + JITTER {
            // Never more than 10 s: the mixer has long passed anything older.
            let gap = (at - end).min(RATE * 10);
            self.data.extend(std::iter::repeat_n([0.0; 2], gap as usize));
        }
        let early = if end > at + JITTER { end - at } else { 0 };
        self.data.extend(frames.skip(early as usize));
    }
    /// Add the next block into `out`; silence where nothing arrived.
    pub fn mix(&mut self, out: &mut [[f32; 2]; BLOCK]) {
        for o in out.iter_mut() {
            if let Some(s) = self.data.pop_front() {
                o[0] += s[0];
                o[1] += s[1];
            }
        }
        self.read += BLOCK as u64;
    }
}

pub fn to_pcm(b: &[[f32; 2]; BLOCK]) -> Vec<u8> {
    b.iter().flatten().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect()
}

/// What the user can change while a source runs.
pub struct Knobs {
    /// Off closes the device, so Windows stops showing the microphone as in use.
    pub on: AtomicBool,
    /// Loudness in percent.
    pub gain: AtomicU32,
    /// Device to listen to; empty follows the one Windows uses.
    device: Mutex<String>,
    changed: AtomicBool,
    /// Loudest sound since last asked, as f32 bits.
    peak: AtomicU32,
    /// When the source last gave any sound at all, or was turned on.
    heard: AtomicI64,
}
impl Knobs {
    pub fn choose(&self, device: &str) {
        *self.device.lock().unwrap() = device.into();
        self.heard.store(now(), Relaxed);
        self.changed.store(true, Relaxed);
    }
    pub fn turn(&self, on: bool) {
        self.heard.store(now(), Relaxed);
        self.peak.store(0, Relaxed);
        self.on.store(on, Relaxed);
    }
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak.swap(0, Relaxed))
    }
    /// Turned on, yet nothing but silence for this many seconds: muted, unplugged or the wrong one.
    pub fn silent_for(&self, seconds: i64) -> bool {
        self.on.load(Relaxed) && now() - self.heard.load(Relaxed) > seconds * 10_000_000
    }
}
/// Quieter than any working microphone in a silent room.
const NOTHING: f32 = 0.0004;

pub struct Source {
    pub track: Arc<Mutex<Track>>,
    pub knobs: Arc<Knobs>,
    thread: JoinHandle<()>,
}
impl Source {
    /// Starts listening at once so the level can be shown. Sound is kept from `epoch` on, the start of
    /// the recording in 100 ns performance-counter units, which is `i64::MAX` until then.
    pub fn start(loopback: bool, on: bool, device: &str, gain: u32, epoch: Arc<AtomicI64>, stop: Arc<AtomicBool>) -> Source {
        let track = Arc::new(Mutex::new(Track::default()));
        let knobs = Arc::new(Knobs {
            on: on.into(),
            gain: gain.into(),
            device: Mutex::new(device.into()),
            changed: false.into(),
            peak: 0.into(),
            heard: now().into(),
        });
        let (t, k) = (track.clone(), knobs.clone());
        let thread = std::thread::spawn(move || {
            let name = if loopback { "system sound" } else { "microphone" };
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let mut told = false;
            while !stop.load(Relaxed) {
                if !k.on.load(Relaxed) {
                    sleep(Duration::from_millis(20));
                    continue;
                }
                // Ends when the device goes away or another one is chosen.
                if let Err(e) = unsafe { listen(loopback, &epoch, &stop, &t, &k) } {
                    if !std::mem::replace(&mut told, true) {
                        log::write(&format!("{name}: {e}"));
                    }
                    sleep(Duration::from_millis(300));
                }
            }
        });
        Source { track, knobs, thread }
    }
    pub fn join(self) {
        let _ = self.thread.join();
    }
}

unsafe fn device_id(d: &IMMDevice) -> Result<String> {
    let id = d.GetId()?;
    let s = id.to_string().unwrap_or_default();
    CoTaskMemFree(Some(id.0 as _));
    Ok(s)
}

/// Devices in use now: id and name.
pub fn devices(loopback: bool) -> Vec<(String, String)> {
    let list = || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let found = all.EnumAudioEndpoints(if loopback { eRender } else { eCapture }, DEVICE_STATE_ACTIVE)?;
        let mut v = vec![];
        for n in 0..found.GetCount()? {
            let d = found.Item(n)?;
            let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?.to_string();
            v.push((device_id(&d)?, name));
        }
        Ok::<_, Error>(v)
    };
    list().unwrap_or_else(|e| {
        log::write(&format!("sound devices: {e}"));
        vec![]
    })
}

/// Name of the device Windows uses.
pub fn usual(loopback: bool) -> String {
    let name = || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let d = all.GetDefaultAudioEndpoint(if loopback { eRender } else { eCapture }, eConsole)?;
        Ok::<_, Error>(d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?.to_string())
    };
    name().unwrap_or_default()
}

unsafe fn listen(loopback: bool, epoch: &AtomicI64, stop: &AtomicBool, track: &Mutex<Track>, k: &Knobs) -> Result<()> {
    let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let default = || devices.GetDefaultAudioEndpoint(if loopback { eRender } else { eCapture }, eConsole);
    k.changed.store(false, Relaxed);
    let want = k.device.lock().unwrap().clone();
    let chosen = if want.is_empty() { None } else { devices.GetDevice(&HSTRING::from(&want)).ok().filter(|d| d.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE)) };
    // A chosen device that is unplugged gives way to the one Windows uses.
    let follow = chosen.is_none();
    let dev = match chosen {
        Some(d) => d,
        None => default()?,
    };
    let current = device_id(&dev)?;
    let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
    let f = WAVEFORMATEX {
        wFormatTag: 3, // 32-bit float
        nChannels: 2,
        nSamplesPerSec: RATE as u32,
        nAvgBytesPerSec: RATE as u32 * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    if loopback {
        flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
    }
    client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 5_000_000, 0, &f, None)?;
    let cap: IAudioCaptureClient = client.GetService()?;
    client.Start()?;
    let mut turns = 0u32;
    while !stop.load(Relaxed) && k.on.load(Relaxed) && !k.changed.load(Relaxed) {
        sleep(Duration::from_millis(10));
        turns += 1;
        // Plugging in a headset makes Windows switch; go along instead of recording a silent speaker.
        if follow && turns % 100 == 0 && device_id(&default()?)? != current {
            break;
        }
        while cap.GetNextPacketSize()? > 0 {
            let (mut p, mut n, mut fl, mut qpc) = (std::ptr::null_mut(), 0u32, 0u32, 0u64);
            cap.GetBuffer(&mut p, &mut n, &mut fl, None, Some(&mut qpc))?;
            let silent = fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
            let s = std::slice::from_raw_parts(p as *const [f32; 2], if silent { 0 } else { n as usize });
            let gain = k.gain.load(Relaxed) as f32 / 100.0;
            let loudest = s.iter().flatten().fold(0f32, |a, x| a.max(x.abs()));
            if loudest > NOTHING {
                k.heard.store(now(), Relaxed);
            }
            let top = f32::from_bits(k.peak.load(Relaxed)).max(loudest * gain);
            k.peak.store(top.to_bits(), Relaxed);
            let at = (qpc as i64).saturating_sub(epoch.load(Relaxed));
            if at >= 0 {
                let at = at as u64 * RATE / 10_000_000;
                let mut t = track.lock().unwrap();
                if silent {
                    t.put(at, std::iter::repeat_n([0.0; 2], n as usize));
                } else {
                    t.put(at, s.iter().map(|x| [x[0] * gain, x[1] * gain]));
                }
            }
            cap.ReleaseBuffer(n)?;
        }
    }
    client.Stop()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_filled_so_sound_stays_in_time() {
        let mut t = Track::default();
        t.put(BLOCK as u64 * 5, std::iter::repeat_n([0.5; 2], BLOCK));
        for n in 0..7 {
            let mut b = [[0.0; 2]; BLOCK];
            t.mix(&mut b);
            assert_eq!(b[0][0], if n == 5 { 0.5 } else { 0.0 }, "block {n}");
        }
    }

    #[test]
    fn small_jitter_does_not_insert_clicks() {
        let mut t = Track::default();
        t.put(0, std::iter::repeat_n([0.5; 2], BLOCK));
        t.put(BLOCK as u64 + 40, std::iter::repeat_n([0.5; 2], BLOCK));
        let mut b = [[0.0; 2]; BLOCK];
        t.mix(&mut b);
        t.mix(&mut b);
        assert!(t.data.is_empty() && b.iter().all(|s| s[0] >= 0.5));
    }

    #[test]
    fn a_fast_clock_does_not_pile_up_delay() {
        let mut t = Track::default();
        // Ten minutes from a card that delivers 481 frames for every 480 of real time.
        for n in 0..60_000u64 {
            t.put(n * BLOCK as u64, std::iter::repeat_n([0.5; 2], BLOCK + 1));
            if n >= 20 {
                t.mix(&mut [[0.0; 2]; BLOCK]);
            }
        }
        assert!(t.data.len() as u64 <= 20 * BLOCK as u64 + JITTER + BLOCK as u64, "{}", t.data.len());
    }

    /// Listens to every device for a second. Run by hand: cargo test -p jab-recorder real_devices -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_devices() {
        for loopback in [false, true] {
            for (id, name) in devices(loopback) {
                let stop = Arc::new(AtomicBool::new(false));
                let s = Source::start(loopback, true, &id, 100, Arc::new(now().into()), stop.clone());
                sleep(Duration::from_millis(1200));
                let kept = s.track.lock().unwrap().data.len();
                println!("{name}: kept {kept} frames, peak {:.5}", s.knobs.take_peak());
                if !loopback {
                    assert!(kept > RATE as usize / 2, "{name} delivered nothing");
                }
                stop.store(true, Relaxed);
                s.join();
            }
        }
    }

    #[test]
    fn two_loud_sources_clip_instead_of_wrapping() {
        let pcm = to_pcm(&[[1.7, -1.7]; BLOCK]);
        assert_eq!(i16::from_le_bytes([pcm[0], pcm[1]]), 32767);
        assert_eq!(i16::from_le_bytes([pcm[2], pcm[3]]), -32767);
    }
}
