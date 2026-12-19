//! Same loudness: nudges each song towards -14 LUFS, then keeps peaks under the ceiling.
use super::tune::Limiter;
use ebur128::{EbuR128, Mode};

const TARGET_LUFS: f64 = -14.0;
const MAX_DB: f64 = 18.0;
/// Below this short-term loudness the song is silence and the gain is held.
const FLOOR_LUFS: f64 = -50.0;
const TIME_CONSTANT_S: f64 = 3.0;

pub struct Leveler {
    meter: EbuR128,
    limiter: Limiter,
    block: usize,
    pos: usize,
    gain_db: f64,
    from: f64,
    to: f64,
}

impl Leveler {
    pub fn new(rate: u32) -> Self {
        Self::with_gain_db(rate, 0.0)
    }

    /// Start at the gain the previous song ended with, so a quiet song after a quiet song doesn't swell.
    pub fn with_gain_db(rate: u32, gain_db: f64) -> Self {
        Self {
            meter: EbuR128::new(2, rate, Mode::S).expect("two channels at a real sample rate"),
            limiter: Limiter::new(rate),
            block: (rate as usize / 10).max(1),
            pos: 0,
            gain_db,
            from: 1.0,
            to: 1.0,
        }
    }

    pub fn gain_db(&self) -> f64 {
        self.gain_db
    }

    fn next_block(&mut self) {
        self.from = 10f64.powf(self.gain_db / 20.0);
        if let Ok(st) = self.meter.loudness_shortterm()
            && st.is_finite()
            && st > FLOOR_LUFS
        {
            let target = (TARGET_LUFS - st).clamp(-MAX_DB, MAX_DB);
            self.gain_db += (target - self.gain_db) * (1.0 - (-0.1 / TIME_CONSTANT_S).exp());
        }
        self.to = 10f64.powf(self.gain_db / 20.0);
    }

    /// Interleaved stereo, in place.
    pub fn process(&mut self, x: &mut [f32]) {
        let mut rest = x;
        while !rest.is_empty() {
            if self.pos == 0 {
                self.next_block();
            }
            let frames = (rest.len() / 2).min(self.block - self.pos);
            if frames == 0 {
                break;
            }
            let (chunk, tail) = rest.split_at_mut(frames * 2);
            // a failed measurement only means this chunk is not counted
            let _ = self.meter.add_frames_f32(chunk);
            for (i, f) in chunk.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let t = (self.pos + i) as f64 / self.block as f64;
                let g = self.from + (self.to - self.from) * t;
                let (a, b) = (f[0] as f64 * g, f[1] as f64 * g);
                let lim = self.limiter.gain_for(a.abs().max(b.abs()));
                f[0] = (a * lim) as f32;
                f[1] = (b * lim) as f32;
            }
            self.pos = (self.pos + frames) % self.block;
            rest = tail;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::sine;

    fn measure_lufs(x: &[f32], rate: u32) -> f64 {
        let mut m = EbuR128::new(2, rate, Mode::I).unwrap();
        m.add_frames_f32(x).unwrap();
        m.loudness_global().unwrap()
    }

    #[test]
    fn the_leveler_brings_quiet_and_loud_songs_near_minus_14() {
        for amp in [0.03f32, 0.9] {
            let mut x = sine(1000.0, 20.0, 48_000, 2, amp);
            let mut l = Leveler::new(48_000);
            l.process(&mut x);
            let lufs = measure_lufs(&x[48_000 * 2 * 12..], 48_000);
            assert!((lufs + 14.0).abs() < 1.5, "amp {amp}: {lufs}");
            assert!(x.iter().fold(0f32, |p, v| p.max(v.abs())) <= 0.892);
        }
        let mut quiet = vec![0f32; 48_000 * 2 * 5];
        let mut l = Leveler::new(48_000);
        l.process(&mut quiet);
        assert!(quiet.iter().all(|v| *v == 0.0));
        assert_eq!(l.gain_db(), 0.0);
    }

    #[test]
    fn odd_sized_chunks_give_the_same_sound() {
        let whole = sine(440.0, 3.0, 48_000, 2, 0.1);
        let mut a = whole.clone();
        Leveler::new(48_000).process(&mut a);
        let mut b = whole;
        let mut l = Leveler::new(48_000);
        for c in b.chunks_mut(2 * 777) {
            l.process(c);
        }
        assert_eq!(a, b);
    }
}
