//! WASAPI loopback capture and live Music features.

use std::sync::{Mutex, OnceLock};
use std::thread;
#[cfg(not(windows))]
use std::time::Duration;

use ambilight_core::music::MusicFeatures;

const FFT_N: usize = 512;
const SILENCE_HOLD_MS: u32 = 220;

#[derive(Clone, Copy, Debug, Default)]
struct Shared {
    features: MusicFeatures,
    running: bool,
}

fn shared() -> &'static Mutex<Shared> {
    static S: OnceLock<Mutex<Shared>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Shared::default()))
}

pub fn start_loopback() {
    let mut g = shared().lock().unwrap_or_else(|e| e.into_inner());
    if g.running {
        return;
    }
    g.running = true;
    drop(g);
    thread::Builder::new()
        .name("al-wasapi-loopback".into())
        .spawn(|| {
            #[cfg(windows)]
            win::run();
            #[cfg(not(windows))]
            stub_run();
        })
        .ok();
}

pub fn snapshot() -> MusicFeatures {
    shared()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .features
}

fn publish(features: MusicFeatures) {
    shared().lock().unwrap_or_else(|e| e.into_inner()).features = features;
}

#[cfg(not(windows))]
fn stub_run() {
    loop {
        publish(MusicFeatures {
            silent: true,
            ..MusicFeatures::default()
        });
        thread::sleep(Duration::from_millis(40));
    }
}

struct Analyzer {
    ring: [f32; FFT_N],
    write: usize,
    filled: usize,
    sample_rate: u32,
    bass_avg: f32,
    beat: f32,
    smooth: MusicFeatures,
    silent_ms: u32,
}

impl Analyzer {
    fn new(sample_rate: u32) -> Self {
        Self {
            ring: [0.0; FFT_N],
            write: 0,
            filled: 0,
            sample_rate: sample_rate.max(8000),
            bass_avg: 0.04,
            beat: 0.0,
            smooth: MusicFeatures {
                silent: true,
                ..MusicFeatures::default()
            },
            silent_ms: SILENCE_HOLD_MS,
        }
    }

    fn set_rate(&mut self, sample_rate: u32) {
        self.sample_rate = sample_rate.max(8000);
    }

    fn push_mono(&mut self, sample: f32) {
        self.ring[self.write] = sample;
        self.write = (self.write + 1) % FFT_N;
        self.filled = (self.filled + 1).min(FFT_N);
    }

    fn push_pcm(&mut self, samples: &[f32], channels: usize) {
        let ch = channels.max(1);
        let frames = samples.len() / ch;
        for i in 0..frames {
            let mut m = 0.0f32;
            for c in 0..ch {
                m += samples[i * ch + c];
            }
            self.push_mono(m / ch as f32);
        }
    }

    fn decay_empty(&mut self, dt_ms: u32) -> MusicFeatures {
        self.smooth.energy *= 0.82;
        self.smooth.bass *= 0.82;
        self.smooth.mid *= 0.82;
        self.smooth.treble *= 0.82;
        self.beat *= 0.72;
        self.smooth.beat = self.beat;
        self.silent_ms = self.silent_ms.saturating_add(dt_ms);
        if self.silent_ms >= SILENCE_HOLD_MS || self.smooth.energy < 0.012 {
            self.smooth = MusicFeatures {
                silent: true,
                ..MusicFeatures::default()
            };
            self.beat = 0.0;
        } else {
            self.smooth.silent = false;
        }
        self.smooth
    }

    fn analyze(&mut self, dt_ms: u32) -> MusicFeatures {
        if self.filled < 64 {
            return self.decay_empty(dt_ms);
        }
        let mut re = [0.0f32; FFT_N];
        let mut im = [0.0f32; FFT_N];
        let mut sum_sq = 0.0f32;
        for i in 0..FFT_N {
            let idx = (self.write + i) % FFT_N;
            let w = 0.5 - 0.5 * ((i as f32) * std::f32::consts::TAU / (FFT_N as f32 - 1.0)).cos();
            let s = self.ring[idx];
            re[i] = s * w;
            sum_sq += s * s;
        }
        fft_radix2(&mut re, &mut im);
        let rms = (sum_sq / FFT_N as f32).sqrt();
        let bin_hz = self.sample_rate as f32 / FFT_N as f32;
        let mut bass = 0.0f32;
        let mut mid = 0.0f32;
        let mut treble = 0.0f32;
        let mut nb = 0.0f32;
        let mut nm = 0.0f32;
        let mut nt = 0.0f32;
        for k in 1..(FFT_N / 2) {
            let hz = k as f32 * bin_hz;
            let mag = (re[k] * re[k] + im[k] * im[k]).sqrt() / (FFT_N as f32 * 0.25);
            if hz < 180.0 {
                bass += mag;
                nb += 1.0;
            } else if hz < 2000.0 {
                mid += mag;
                nm += 1.0;
            } else if hz < 8000.0 {
                treble += mag;
                nt += 1.0;
            }
        }
        let bass = (bass / nb.max(1.0) * 3.4).clamp(0.0, 1.0);
        let mid = (mid / nm.max(1.0) * 4.2).clamp(0.0, 1.0);
        let treble = (treble / nt.max(1.0) * 5.0).clamp(0.0, 1.0);
        let energy = (rms * 3.4).clamp(0.0, 1.0);
        self.bass_avg = self.bass_avg * 0.90 + bass * 0.10;
        if bass > self.bass_avg * 1.32 && bass > 0.10 {
            self.beat = 1.0;
        } else {
            self.beat *= 0.68;
        }
        let a = 0.38;
        self.smooth.energy = self.smooth.energy + (energy - self.smooth.energy) * a;
        self.smooth.bass = self.smooth.bass + (bass - self.smooth.bass) * a;
        self.smooth.mid = self.smooth.mid + (mid - self.smooth.mid) * a;
        self.smooth.treble = self.smooth.treble + (treble - self.smooth.treble) * a;
        self.smooth.beat = self.beat;
        if energy < 0.014 && bass < 0.03 && mid < 0.03 && treble < 0.03 {
            self.silent_ms = self.silent_ms.saturating_add(dt_ms);
        } else {
            self.silent_ms = 0;
        }
        self.smooth.silent = self.silent_ms >= SILENCE_HOLD_MS;
        if self.smooth.silent {
            self.smooth.energy = 0.0;
            self.smooth.bass = 0.0;
            self.smooth.mid = 0.0;
            self.smooth.treble = 0.0;
            self.smooth.beat = 0.0;
            self.beat = 0.0;
        }
        self.smooth
    }
}

fn fft_radix2(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two() && im.len() == n);
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f32::consts::TAU / len as f32;
        let (wlen_re, wlen_im) = (ang.cos(), ang.sin());
        let mut i = 0;
        while i < n {
            let mut w_re = 1.0f32;
            let mut w_im = 0.0f32;
            for k in 0..(len / 2) {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let v_re = re[i + k + len / 2] * w_re - im[i + k + len / 2] * w_im;
                let v_im = re[i + k + len / 2] * w_im + im[i + k + len / 2] * w_re;
                re[i + k] = u_re + v_re;
                im[i + k] = u_im + v_im;
                re[i + k + len / 2] = u_re - v_re;
                im[i + k + len / 2] = u_im - v_im;
                let next_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_re;
            }
            i += len;
        }
        len <<= 1;
    }
}

#[cfg(test)]
fn features_from_pcm(samples: &[f32], channels: usize, sample_rate: u32) -> MusicFeatures {
    if samples.is_empty() {
        return MusicFeatures {
            silent: true,
            ..MusicFeatures::default()
        };
    }
    let mut a = Analyzer::new(sample_rate);
    a.push_pcm(samples, channels);
    a.analyze(12)
}

#[cfg(windows)]
mod win {
    use super::{publish, Analyzer};
    use ambilight_core::music::MusicFeatures;
    use std::thread;
    use std::time::Duration;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    const REFTIMES_PER_MS: i64 = 10_000;

    pub fn run() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        loop {
            if let Err(err) = unsafe { capture_loop() } {
                tracing::warn!("WASAPI loopback: {err}");
                publish(MusicFeatures {
                    silent: true,
                    ..MusicFeatures::default()
                });
                thread::sleep(Duration::from_millis(400));
            }
        }
    }

    unsafe fn capture_loop() -> windows::core::Result<()> {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let mix = client.GetMixFormat()?;
        if mix.is_null() {
            return Err(windows::core::Error::from_win32());
        }
        let fmt = *mix;
        let channels = fmt.nChannels.max(1) as usize;
        let bits = fmt.wBitsPerSample;
        let tag = fmt.wFormatTag;
        let sample_rate = fmt.nSamplesPerSec.max(8000);
        let is_float = tag == 3 || (tag == 0xFFFE && bits == 32);
        let init = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            40 * REFTIMES_PER_MS,
            0,
            mix,
            None,
        );
        CoTaskMemFree(Some(mix as *const _ as *const _));
        init?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let mut analyzer = Analyzer::new(sample_rate);
        analyzer.set_rate(sample_rate);
        loop {
            thread::sleep(Duration::from_millis(12));
            let mut packet = capture.GetNextPacketSize()?;
            let mut pcm = Vec::new();
            while packet > 0 {
                let mut data = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                if !data.is_null() && frames > 0 && flags & 0x2 == 0 {
                    decode_frames(data, frames as usize, channels, bits, is_float, &mut pcm);
                }
                capture.ReleaseBuffer(frames)?;
                packet = capture.GetNextPacketSize()?;
            }
            if pcm.is_empty() {
                publish(analyzer.decay_empty(12));
            } else {
                analyzer.push_pcm(&pcm, channels);
                publish(analyzer.analyze(12));
            }
        }
    }

    unsafe fn decode_frames(
        data: *mut u8,
        frames: usize,
        channels: usize,
        bits: u16,
        is_float: bool,
        out: &mut Vec<f32>,
    ) {
        let count = frames.saturating_mul(channels);
        if is_float && bits == 32 {
            let src = data as *const f32;
            for i in 0..count {
                out.push(*src.add(i));
            }
        } else if bits == 16 {
            let src = data as *const i16;
            for i in 0..count {
                out.push(*src.add(i) as f32 / 32768.0);
            }
        } else if bits == 32 {
            let src = data as *const i32;
            for i in 0..count {
                out.push(*src.add(i) as f32 / 2147483648.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, rate: u32, n: usize, amp: f32) -> Vec<f32> {
        (0..n)
            .map(|i| (std::f32::consts::TAU * freq * i as f32 / rate as f32).sin() * amp)
            .collect()
    }

    #[test]
    fn pcm_energy_tracks_level() {
        let quiet = vec![0.01f32; 512];
        let loud = vec![0.6f32; 512];
        let a = features_from_pcm(&quiet, 1, 48000);
        let b = features_from_pcm(&loud, 1, 48000);
        assert!(b.energy > a.energy);
        assert!(!b.silent);
    }

    #[test]
    fn fft_separates_bass_and_treble() {
        let bass = sine(80.0, 48000, 1024, 0.55);
        let treble = sine(6000.0, 48000, 1024, 0.55);
        let b = features_from_pcm(&bass, 1, 48000);
        let t = features_from_pcm(&treble, 1, 48000);
        assert!(b.bass > b.treble, "80 Hz should land in bass, got bass={} treble={}", b.bass, b.treble);
        assert!(t.treble > t.bass, "6 kHz should land in treble, got bass={} treble={}", t.bass, t.treble);
    }
}
