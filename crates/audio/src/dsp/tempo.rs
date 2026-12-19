//! Speed and pitch, kept apart: a WSOLA time-stretch changes the tempo, then a resampler moves the pitch.
//! Input and output are interleaved stereo.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Adjustable, Async, FixedAsync, Resampler, SincInterpolationParameters, WindowFunction};

const CH: usize = 2;
const CHUNK: usize = 1024;
const MIN_SPEED: f32 = 0.25;
const MAX_SPEED: f32 = 4.0;
/// Ruling: the brief says -6..6 but its own test asks for 12 steps, so the clamp is one octave each way.
const MAX_STEPS: i32 = 12;

/// WSOLA time-stretch: the pitch stays, the tempo follows `t`.
struct Stretch {
    n: usize,
    hs: usize,
    search: usize,
    win: Vec<f32>,
    buf: Vec<f32>,
    /// Absolute frame index of `buf[0]`.
    buf0: usize,
    /// Absolute frames received.
    total: usize,
    /// Nominal input position of the next frame.
    nom: f64,
    /// Start of the natural continuation of the previous frame.
    target: usize,
    started: bool,
    ola: Vec<f32>,
}

impl Stretch {
    fn new(rate: u32) -> Self {
        let n = ((0.030 * rate as f64).round() as usize).max(8) & !1;
        let win = (0..n)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos())
            .collect();
        Self {
            n,
            hs: n / 2,
            search: (0.010 * rate as f64).round() as usize,
            win,
            buf: vec![],
            buf0: 0,
            total: 0,
            nom: 0.0,
            target: 0,
            started: false,
            ola: vec![0.0; n * CH],
        }
    }

    fn reset(&mut self) {
        self.buf.clear();
        self.buf0 = 0;
        self.total = 0;
        self.nom = 0.0;
        self.target = 0;
        self.started = false;
        self.ola.fill(0.0);
    }

    fn abs_end(&self) -> usize {
        self.buf0 + self.buf.len() / CH
    }

    fn frame(&self, abs: usize) -> &[f32] {
        &self.buf[(abs - self.buf0) * CH..]
    }

    fn push(&mut self, input: &[f32], t: f64, out: &mut Vec<f32>) {
        self.buf.extend_from_slice(input);
        self.total += input.len() / CH;
        self.run(t, out, false);
    }

    fn run(&mut self, t: f64, out: &mut Vec<f32>, end: bool) {
        let (n, hs, s) = (self.n, self.hs, self.search);
        if !self.started {
            if end && self.total == 0 {
                return;
            }
            if end {
                self.buf.resize((n.max(self.total) - self.buf0) * CH, 0.0);
            }
            if self.abs_end() < n {
                return;
            }
            out.extend_from_slice(&self.buf[..hs * CH]);
            for i in 0..(n - hs) * CH {
                self.ola[i] = self.buf[hs * CH + i] * self.win[hs + i / CH];
            }
            self.target = hs;
            self.nom = hs as f64 * t;
            self.started = true;
        }
        let mut tgt = vec![0.0f32; hs];
        loop {
            if end && self.nom >= self.total as f64 {
                break;
            }
            let nom = self.nom.round() as usize;
            let need = nom + s + n;
            if end && self.abs_end() < need {
                self.buf.resize((need - self.buf0) * CH, 0.0);
            }
            if self.abs_end() < need {
                return;
            }
            let lo = nom.saturating_sub(s).max(self.buf0);
            let hi = nom + s;
            let f = self.frame(self.target);
            for (i, v) in tgt.iter_mut().enumerate() {
                *v = f[i * CH] + f[i * CH + 1];
            }
            let (mut best, mut best_score) = (nom.max(lo), f32::NEG_INFINITY);
            for c in lo..=hi {
                let f = self.frame(c);
                let (mut dot, mut energy) = (0.0f32, 1e-9f32);
                for (i, tv) in tgt.iter().enumerate() {
                    let m = f[i * CH] + f[i * CH + 1];
                    dot += m * tv;
                    energy += m * m;
                }
                let score = dot / energy.sqrt();
                if score > best_score {
                    (best, best_score) = (c, score);
                }
            }
            let from = (best - self.buf0) * CH;
            for i in 0..n * CH {
                self.ola[i] += self.buf[from + i] * self.win[i / CH];
            }
            out.extend_from_slice(&self.ola[..hs * CH]);
            self.ola.copy_within(hs * CH.., 0);
            self.ola[(n - hs) * CH..].fill(0.0);
            self.target = best + hs;
            self.nom += hs as f64 * t;
            let keep = self.target.min((self.nom.round() as usize).saturating_sub(s));
            let drop = keep.saturating_sub(self.buf0).min(self.buf.len() / CH);
            self.buf.drain(..drop * CH);
            self.buf0 += drop;
        }
        out.extend_from_slice(&self.ola[..(n - hs) * CH]);
    }

    fn finish(&mut self, t: f64, out: &mut Vec<f32>) {
        self.run(t, out, true);
        self.reset();
    }
}

/// Streaming pitch shift: resamples by `1 / pitch_ratio` as if the audio were at `rate * pitch_ratio`.
struct Shift {
    rs: Async<f32>,
    pend: Vec<f32>,
    /// Output frames of start-up delay still to drop.
    skip: usize,
}

impl Shift {
    fn new() -> Self {
        let params = SincInterpolationParameters::new(128, WindowFunction::BlackmanHarris2);
        let rs = Async::new_sinc(1.0, 2.0, &params, CHUNK, CH, FixedAsync::Input).expect("fixed valid parameters");
        let skip = rs.output_delay();
        Self { rs, pend: vec![], skip }
    }

    fn reset(&mut self) {
        self.rs.reset();
        self.pend.clear();
        self.skip = self.rs.output_delay();
    }

    fn drain_chunks(&mut self, out: &mut Vec<f32>) {
        while self.pend.len() / CH >= self.rs.input_frames_next() {
            let n_in = self.rs.input_frames_next();
            let mut o = vec![0.0f32; self.rs.output_frames_max() * CH];
            let src = InterleavedSlice::new(&self.pend[..], CH, n_in).expect("sized above");
            let mut dst = InterleavedSlice::new_mut(&mut o[..], CH, self.rs.output_frames_max()).expect("sized above");
            let (used, made) = self.rs.process_into_buffer(&src, &mut dst, None).expect("sized above");
            self.pend.drain(..used * CH);
            let skip = self.skip.min(made);
            self.skip -= skip;
            out.extend_from_slice(&o[skip * CH..made * CH]);
        }
    }

    fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.pend.extend_from_slice(input);
        self.drain_chunks(out);
    }

    /// Push zeros until the delayed tail has come out.
    fn finish(&mut self, out: &mut Vec<f32>) {
        let pad = self.rs.output_delay() as f64 / self.rs.resample_ratio() + 2.0 * CHUNK as f64;
        self.pend.resize(self.pend.len() + pad as usize * CH, 0.0);
        self.drain_chunks(out);
        self.reset();
    }
}

pub struct Tempo {
    speed: f32,
    steps: i32,
    stretch: Stretch,
    shift: Option<Shift>,
    /// Output frames owed for the input seen since the last flush.
    expected: f64,
    emitted: usize,
    /// Tail drained when the settings went back to neutral; goes out first.
    held: Vec<f32>,
}

impl Tempo {
    pub fn new(rate: u32) -> Self {
        Self {
            speed: 1.0,
            steps: 0,
            stretch: Stretch::new(rate),
            shift: None,
            expected: 0.0,
            emitted: 0,
            held: vec![],
        }
    }

    pub fn set(&mut self, speed: f32, pitch_steps: i32) {
        let was_active = !self.is_neutral();
        let speed = if speed.is_finite() {
            speed.clamp(MIN_SPEED, MAX_SPEED)
        } else {
            1.0
        };
        let (old_speed, old_steps) = (self.speed, self.steps);
        self.speed = speed;
        self.steps = pitch_steps.clamp(-MAX_STEPS, MAX_STEPS);
        if was_active && self.is_neutral() {
            (self.speed, self.steps) = (old_speed, old_steps);
            let mut held = std::mem::take(&mut self.held);
            self.finish(&mut held);
            self.held = held;
            (self.speed, self.steps) = (speed, 0);
        }
        if self.shift.is_none() && self.steps != 0 {
            self.shift = Some(Shift::new());
        }
        let ratio = 1.0 / self.pitch_ratio();
        if let Some(s) = &mut self.shift {
            s.rs.set_resample_ratio(ratio, true).expect("within one octave");
        }
    }

    pub fn is_neutral(&self) -> bool {
        self.speed == 1.0 && self.steps == 0
    }

    /// Input frames per output frame.
    pub fn ratio(&self) -> f64 {
        self.speed as f64
    }

    pub fn reset(&mut self) {
        self.stretch.reset();
        if let Some(s) = &mut self.shift {
            s.reset();
        }
        self.expected = 0.0;
        self.emitted = 0;
        self.held.clear();
    }

    fn pitch_ratio(&self) -> f64 {
        2f64.powf(self.steps as f64 / 12.0)
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        out.append(&mut self.held);
        if self.is_neutral() {
            out.extend_from_slice(input);
            return;
        }
        self.expected += (input.len() / CH) as f64 / self.speed as f64;
        let mut mid = vec![];
        self.stretch
            .push(input, self.speed as f64 / self.pitch_ratio(), &mut mid);
        let before = out.len();
        self.route(&mid, out);
        self.emitted += (out.len() - before) / CH;
    }

    fn route(&mut self, mid: &[f32], out: &mut Vec<f32>) {
        match &mut self.shift {
            Some(s) => s.push(mid, out),
            None => out.extend_from_slice(mid),
        }
    }

    pub fn flush(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.held);
        self.finish(out);
    }

    /// Drain everything still inside, cut to the length the input is owed, and start clean.
    fn finish(&mut self, out: &mut Vec<f32>) {
        let mut tail = vec![];
        let mut mid = vec![];
        self.stretch.finish(self.speed as f64 / self.pitch_ratio(), &mut mid);
        self.route(&mid, &mut tail);
        if let Some(s) = &mut self.shift {
            s.finish(&mut tail);
        }
        let owed = (self.expected.round() as usize).saturating_sub(self.emitted);
        tail.truncate(owed * CH);
        out.extend_from_slice(&tail);
        self.expected = 0.0;
        self.emitted = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::sine;

    fn fft_peak_hz(x: &[f32], rate: u32) -> f32 {
        let n = 32768;
        let mut re: Vec<f64> = (0..n)
            .map(|i| x[i] as f64 * (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos()))
            .collect();
        let mut im = vec![0.0f64; n];
        let mut j = 0;
        for i in 1..n {
            let mut bit = n >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j |= bit;
            if i < j {
                re.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let ang = -std::f64::consts::TAU / len as f64;
            for s in (0..n).step_by(len) {
                for k in 0..len / 2 {
                    let (wr, wi) = ((ang * k as f64).cos(), (ang * k as f64).sin());
                    let (a, b) = (s + k, s + k + len / 2);
                    let (tr, ti) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                    (re[b], im[b]) = (re[a] - tr, im[a] - ti);
                    (re[a], im[a]) = (re[a] + tr, im[a] + ti);
                }
            }
            len <<= 1;
        }
        let peak = (1..n / 2)
            .max_by(|&a, &b| (re[a].hypot(im[a])).total_cmp(&re[b].hypot(im[b])))
            .unwrap();
        peak as f32 * rate as f32 / n as f32
    }

    /// Output seconds and the dominant frequency of the middle of the output.
    fn run(x: Vec<f32>, speed: f32, steps: i32) -> (f32, f32) {
        let mut t = Tempo::new(48_000);
        t.set(speed, steps);
        let mut out = vec![];
        for c in x.chunks(4800 * 2) {
            t.process(c, &mut out);
        }
        t.flush(&mut out);
        let frames = out.len() / 2;
        let mid: Vec<f32> = out[(frames / 2 - 16384) * 2..]
            .iter()
            .step_by(2)
            .take(32768)
            .copied()
            .collect();
        (frames as f32 / 48_000.0, fft_peak_hz(&mid, 48_000))
    }

    #[test]
    fn speed_two_halves_the_length_and_keeps_the_note() {
        let (len, hz) = run(sine(1000.0, 2.0, 48_000, 2, 0.5), 2.0, 0);
        assert!((len - 1.0).abs() < 0.02, "{len}");
        assert!((hz - 1000.0).abs() < 10.0, "{hz}");
    }

    #[test]
    fn half_speed_doubles_the_length() {
        let (len, hz) = run(sine(1000.0, 2.0, 48_000, 2, 0.5), 0.5, 0);
        assert!((len - 4.0).abs() < 0.05, "{len}");
        assert!((hz - 1000.0).abs() < 10.0, "{hz}");
    }

    #[test]
    fn twelve_steps_up_doubles_the_note_and_keeps_the_length() {
        let (len, hz) = run(sine(500.0, 2.0, 48_000, 2, 0.5), 1.0, 12);
        assert!((len - 2.0).abs() < 0.04, "{len}");
        assert!((hz - 1000.0).abs() < 15.0, "{hz}");
    }

    #[test]
    fn six_steps_down() {
        let (_, hz) = run(sine(1000.0, 2.0, 48_000, 2, 0.5), 1.0, -6);
        assert!((hz - 707.1).abs() < 10.0, "{hz}");
    }

    #[test]
    fn neutral_is_untouched() {
        let x = sine(1000.0, 0.5, 48_000, 2, 0.5);
        let mut t = Tempo::new(48_000);
        let mut o = vec![];
        t.process(&x, &mut o);
        t.flush(&mut o);
        assert_eq!(o, x);
    }

    #[test]
    fn going_back_to_neutral_keeps_the_tail() {
        let x = sine(1000.0, 1.0, 48_000, 2, 0.5);
        let mut t = Tempo::new(48_000);
        t.set(2.0, 3);
        let mut o = vec![];
        t.process(&x, &mut o);
        t.set(1.0, 0);
        t.process(&[], &mut o);
        assert!((o.len() as f32 / 2.0 - 24_000.0).abs() < 480.0, "{}", o.len());
        assert_eq!(t.ratio(), 1.0);
    }
}
