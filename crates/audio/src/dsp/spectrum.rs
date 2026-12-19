//! The live picture of the sound (32 bars) for the Equalizer page.

use std::collections::VecDeque;
use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const SIZE: usize = 1024;
pub const BANDS: usize = 32;
pub const FLOOR_DB: f32 = -80.0;
const FRAME_MS: f32 = 1000.0 / 30.0;
/// A second of pictures waiting is played at normal speed. The plan's 12 and a 0.5 floor drained such a second in
/// 22 of 30 calls, so the backlog scale is wider and the slow-down floor milder.
const QUEUED: f32 = 30.0;
const MAX_QUEUED: usize = 60;

/// Bands are spread evenly on a log scale from 40 Hz to 16 kHz.
pub fn band_edge_hz(b: usize) -> f32 {
    40.0 * 400f32.powf(b as f32 / BANDS as f32)
}

pub fn band_center_hz(b: usize) -> f32 {
    40.0 * 400f32.powf((b as f32 + 0.5) / BANDS as f32)
}

/// In-place radix-2 FFT; the length must be a power of two.
pub fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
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
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        for s in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (wr, wi) = ((ang * k as f64).cos() as f32, (ang * k as f64).sin() as f32);
                let (a, b) = (s + k, s + k + len / 2);
                let tr = re[b] * wr - im[b] * wi;
                let ti = re[b] * wi + im[b] * wr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

/// Turns the last `SIZE` samples into `BANDS` levels (dB), about 30 times a second.
pub struct Spectrum {
    ring: [f32; SIZE],
    at: usize,
    since: usize,
    rate: usize,
    re: [f32; SIZE],
    im: [f32; SIZE],
    pub bands: [f32; BANDS],
}

impl Default for Spectrum {
    fn default() -> Self {
        Self::new()
    }
}

impl Spectrum {
    pub fn new() -> Self {
        Self {
            ring: [0.0; SIZE],
            at: 0,
            since: 0,
            rate: 44_100,
            re: [0.0; SIZE],
            im: [0.0; SIZE],
            bands: [FLOOR_DB; BANDS],
        }
    }

    pub fn configure(&mut self, sample_rate: u32) {
        self.rate = sample_rate as usize;
    }

    /// One mono sample. True when `bands` were just refreshed.
    pub fn feed(&mut self, x: f32) -> bool {
        self.ring[self.at] = x;
        self.at = (self.at + 1) % SIZE;
        self.since += 1;
        if self.since < self.rate / 30 {
            return false;
        }
        self.since = 0;
        self.compute();
        true
    }

    fn compute(&mut self) {
        for i in 0..SIZE {
            // Hann window, so a tone shows as one narrow peak instead of smearing over every band
            let w = 0.5 - 0.5 * (2.0 * PI * i as f32 / SIZE as f32).cos();
            self.re[i] = self.ring[(self.at + i) % SIZE] * w;
            self.im[i] = 0.0;
        }
        fft(&mut self.re, &mut self.im);
        let bin = |hz: f32| (hz * SIZE as f32 / self.rate as f32) as usize;
        for b in 0..BANDS {
            let lo = bin(band_edge_hz(b)).clamp(1, SIZE / 2 - 1);
            let hi = bin(band_edge_hz(b + 1)).clamp(lo, SIZE / 2 - 1);
            let peak = (lo..=hi).map(|k| self.re[k].hypot(self.im[k])).fold(0.0, f32::max);
            // a full-scale tone reads 0 dB
            self.bands[b] = (20.0 * (peak / (SIZE as f32 / 4.0) + 1e-6).log10()).max(FLOOR_DB);
        }
    }
}

struct Reader {
    ring: rtrb::Consumer<f32>,
    spectrum: Spectrum,
    frames: VecDeque<[f32; BANDS]>,
    owed: f32,
}

struct Inner {
    listening: AtomicBool,
    writer: Mutex<rtrb::Producer<f32>>,
    reader: Mutex<Reader>,
}

/// Audio side `push`es mono samples; the screen asks `next` once per drawn frame.
#[derive(Clone)]
pub struct SpectrumTap(Arc<Inner>);

impl Default for SpectrumTap {
    fn default() -> Self {
        Self::new(44_100)
    }
}

impl SpectrumTap {
    pub fn new(sample_rate: u32) -> Self {
        let (writer, ring) = rtrb::RingBuffer::new(sample_rate as usize * 4);
        let mut spectrum = Spectrum::new();
        spectrum.configure(sample_rate);
        Self(Arc::new(Inner {
            listening: AtomicBool::new(false),
            writer: Mutex::new(writer),
            reader: Mutex::new(Reader {
                ring,
                spectrum,
                frames: VecDeque::new(),
                owed: 0.0,
            }),
        }))
    }

    /// Output stage: the real device rate. Starts the reader over, so call it before playing, not mid-song.
    pub fn configure(&self, sample_rate: u32) {
        let (writer, ring) = rtrb::RingBuffer::new(sample_rate as usize * 4);
        let (Ok(mut w), Ok(mut r)) = (self.0.writer.lock(), self.0.reader.lock()) else {
            return;
        };
        *w = writer;
        r.ring = ring;
        r.spectrum.configure(sample_rate);
        r.frames.clear();
        r.owed = 0.0;
    }

    pub fn set_listening(&self, on: bool) {
        self.0.listening.store(on, Ordering::Relaxed);
    }

    pub fn listening(&self) -> bool {
        self.0.listening.load(Ordering::Relaxed)
    }

    /// Audio thread: the mono mix, only kept while listening. Never blocks; what does not fit is dropped.
    pub fn push(&self, mono: &[f32]) {
        if !self.listening() {
            return;
        }
        let Ok(mut w) = self.0.writer.try_lock() else { return };
        for &x in mono {
            if w.push(x).is_err() {
                break;
            }
        }
    }

    /// Screen, once per drawn frame: the picture due after `elapsed_ms`, or None if none is due.
    pub fn next(&self, elapsed_ms: f32) -> Option<[f32; BANDS]> {
        let mut r = self.0.reader.lock().ok()?;
        let r = &mut *r;
        while let Ok(x) = r.ring.pop() {
            if r.spectrum.feed(x) {
                if r.frames.len() == MAX_QUEUED {
                    r.frames.pop_front();
                }
                r.frames.push_back(r.spectrum.bands);
            }
        }
        if r.frames.is_empty() {
            r.owed = 0.0;
            return None;
        }
        // 30 pictures per second of music; quicker when a backlog builds, slower when it runs low
        r.owed += elapsed_ms / FRAME_MS * (r.frames.len() as f32 / QUEUED).clamp(0.9, 2.0);
        let mut out = None;
        while r.owed >= 1.0 && !r.frames.is_empty() {
            out = r.frames.pop_front();
            r.owed -= 1.0;
        }
        out
    }

    pub fn clear(&self) {
        if let Ok(mut r) = self.0.reader.lock() {
            while r.ring.pop().is_ok() {}
            r.frames.clear();
            r.owed = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::sine;

    #[test]
    fn a_tone_shows_in_its_band() {
        let mut s = Spectrum::new();
        s.configure(44_100);
        for v in sine(1000.0, 1.0, 44_100, 1, 0.9) {
            s.feed(v);
        }
        let loud = (0..BANDS).max_by(|a, b| s.bands[*a].total_cmp(&s.bands[*b])).unwrap();
        assert!((850.0..=1200.0).contains(&band_center_hz(loud)));
    }

    #[test]
    fn the_tap_hands_out_thirty_pictures_a_second() {
        let tap = SpectrumTap::new(48_000);
        tap.set_listening(true);
        tap.push(&sine(1000.0, 1.0, 48_000, 1, 0.5));
        let n = (0..30).filter(|_| tap.next(33.4).is_some()).count();
        assert!((25..=35).contains(&n), "{n}");
    }

    #[test]
    fn configure_moves_a_default_tap_to_the_device_rate() {
        let tap = SpectrumTap::default();
        tap.configure(48_000);
        let r = tap.0.reader.lock().unwrap();
        assert_eq!(r.spectrum.rate, 48_000);
        assert_eq!(tap.0.writer.lock().unwrap().buffer().capacity(), 48_000 * 4);
        assert_eq!(r.ring.buffer().capacity(), 48_000 * 4);
    }

    #[test]
    fn nothing_is_kept_unless_listening() {
        let tap = SpectrumTap::new(48_000);
        tap.push(&sine(1000.0, 1.0, 48_000, 1, 0.5));
        assert!(tap.next(33.4).is_none());
    }
}
