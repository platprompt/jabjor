//! Captures system sound and the microphone, each on its own thread, onto one shared timeline.
use jab_core::log;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex,
    },
    thread::{sleep, JoinHandle},
    time::Duration,
};
use windows::{
    core::*,
    Win32::{Media::Audio::*, System::Com::*},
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
    /// Windows sends nothing at all while no program is playing sound.
    pub fn put(&mut self, at: u64, frames: impl Iterator<Item = [f32; 2]>) {
        let end = self.read + self.data.len() as u64;
        if at > end + JITTER {
            // Never more than 10 s: the mixer has long passed anything older.
            let gap = (at - end).min(RATE * 10);
            self.data.extend(std::iter::repeat_n([0.0; 2], gap as usize));
        }
        self.data.extend(frames);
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

pub struct Source {
    pub track: Arc<Mutex<Track>>,
    thread: JoinHandle<()>,
}
impl Source {
    /// `epoch` is the recording start in 100 ns performance-counter units.
    pub fn start(loopback: bool, epoch: i64, stop: Arc<AtomicBool>) -> Source {
        let track = Arc::new(Mutex::new(Track::default()));
        let t = track.clone();
        let thread = std::thread::spawn(move || {
            let name = if loopback { "system sound" } else { "microphone" };
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let mut told = false;
            while !stop.load(Relaxed) {
                // Ends when the device goes away, e.g. a headset is unplugged. Then follow the new default.
                if let Err(e) = unsafe { listen(loopback, epoch, &stop, &t) } {
                    if !std::mem::replace(&mut told, true) {
                        log::write(&format!("{name}: {e}"));
                    }
                    sleep(Duration::from_millis(500));
                }
            }
        });
        Source { track, thread }
    }
    pub fn join(self) {
        let _ = self.thread.join();
    }
}

unsafe fn listen(loopback: bool, epoch: i64, stop: &AtomicBool, track: &Mutex<Track>) -> Result<()> {
    let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let dev = devices.GetDefaultAudioEndpoint(if loopback { eRender } else { eCapture }, eConsole)?;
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
    while !stop.load(Relaxed) {
        sleep(Duration::from_millis(10));
        while cap.GetNextPacketSize()? > 0 {
            let (mut p, mut n, mut fl, mut qpc) = (std::ptr::null_mut(), 0u32, 0u32, 0u64);
            cap.GetBuffer(&mut p, &mut n, &mut fl, None, Some(&mut qpc))?;
            let at = qpc as i64 - epoch;
            if at >= 0 {
                let silent = fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                let s = std::slice::from_raw_parts(p as *const [f32; 2], n as usize);
                let at = at as u64 * RATE / 10_000_000;
                track.lock().unwrap().put(at, s.iter().map(|x| if silent { [0.0; 2] } else { *x }));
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
    fn two_loud_sources_clip_instead_of_wrapping() {
        let pcm = to_pcm(&[[1.7, -1.7]; BLOCK]);
        assert_eq!(i16::from_le_bytes([pcm[0], pcm[1]]), 32767);
        assert_eq!(i16::from_le_bytes([pcm[2], pcm[3]]), -32767);
    }
}
