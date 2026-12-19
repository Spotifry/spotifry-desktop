//! Skip silence: a quiet stretch longer than a second is cut down to a short breath.

pub struct SilenceRules;

impl SilenceRules {
    pub const DEFAULT_DB: i32 = -50;
    pub const MIN_DB: i32 = -70;
    pub const MAX_DB: i32 = -30;
    pub const DEFAULT_CUT_PERCENT: i32 = 80;
    pub const MIN_CUT_PERCENT: i32 = 10;

    /// Cutting 80% of a silence keeps 20% of it.
    pub fn retention(cut: i32) -> f32 {
        1.0 - cut.clamp(Self::MIN_CUT_PERCENT, 100) as f32 / 100.0
    }

    /// How much of a cut silence stays: never more than the 1 s that starts a cut.
    pub fn kept_seconds(cut: i32) -> f32 {
        (1.5 * Self::retention(cut)).min(1.0)
    }
}

pub struct SilenceSkipper {
    rate: usize,
    threshold: f64,
    kept: usize,
    window: usize,
    /// Left over from the last call, less than one window.
    carry: Vec<f32>,
    /// Nothing is cut before the first sound.
    started: bool,
    /// A quiet run that may still turn out to be short enough to keep whole.
    pending: Vec<f32>,
    dropping: bool,
    /// Input frames taken in before this call, so cuts are counted from the start.
    fed: u64,
}

impl SilenceSkipper {
    pub fn new(rate: u32) -> Self {
        let mut s = Self {
            rate: rate as usize,
            threshold: 0.0,
            kept: 0,
            window: (rate as usize / 50).max(1),
            carry: vec![],
            started: false,
            pending: vec![],
            dropping: false,
            fed: 0,
        };
        s.set(SilenceRules::DEFAULT_DB, SilenceRules::DEFAULT_CUT_PERCENT);
        s
    }

    pub fn set(&mut self, db: i32, cut: i32) {
        let db = db.clamp(SilenceRules::MIN_DB, SilenceRules::MAX_DB);
        self.threshold = 10f64.powf(db as f64 / 20.0);
        self.kept = (SilenceRules::kept_seconds(cut) as f64 * self.rate as f64).round() as usize;
    }

    /// Interleaved stereo in, what stays is appended to `out`. Returns the dropped ranges in input frames counted from the
    /// first call, so a cut that began in an earlier call is still whole.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) -> Vec<(u64, u64)> {
        let mut cuts = vec![];
        let carried = (self.carry.len() / 2) as i64;
        let fed = self.fed as i64;
        self.fed += (input.len() / 2) as u64;
        let mut buf = std::mem::take(&mut self.carry);
        buf.extend_from_slice(input);
        let w = self.window * 2;
        let mut drop_from: Option<i64> = None;
        let mut end = 0;
        // frame index from the first call of a frame index in buf
        let at = |f: i64| (fed - carried + f).max(0) as u64;
        for (n, win) in buf.chunks_exact(w).enumerate() {
            let start = n * self.window;
            end = start + self.window;
            let rms = (win.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / win.len() as f64).sqrt();
            if rms >= self.threshold {
                self.started = true;
                if let Some(from) = drop_from.take() {
                    cuts.push((at(from), at(start as i64)));
                }
                self.dropping = false;
                out.append(&mut self.pending);
                out.extend_from_slice(win);
            } else if self.dropping {
                drop_from.get_or_insert(start as i64);
            } else if !self.started {
                out.extend_from_slice(win);
            } else {
                self.pending.extend_from_slice(win);
                if self.pending.len() / 2 > self.rate {
                    // may lie in an earlier call, hence signed
                    let first = (start + self.window) as i64 - (self.pending.len() / 2) as i64;
                    out.extend_from_slice(&self.pending[..self.kept * 2]);
                    self.pending.clear();
                    self.dropping = true;
                    drop_from = Some(first + self.kept as i64);
                }
            }
        }
        if let Some(from) = drop_from {
            cuts.push((at(from), at(end as i64)));
        }
        self.carry = buf[end * 2..].to_vec();
        cuts
    }

    /// The song ran out: what is still held back is kept (a quiet ending shorter than a cut, or the last part window).
    pub fn flush(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.pending);
        if !self.dropping {
            out.append(&mut self.carry);
        }
        self.carry.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::sine;

    const R: u32 = 48_000;

    fn tone(s: f32) -> Vec<f32> {
        sine(440.0, s, R, 2, 0.5)
    }
    fn silence(s: f32) -> Vec<f32> {
        vec![0.0; (s * R as f32) as usize * 2]
    }
    fn concat(p: &[Vec<f32>]) -> Vec<f32> {
        p.concat()
    }
    fn secs(samples: usize) -> f32 {
        samples as f32 / 2.0 / R as f32
    }

    #[test]
    fn silence_defaults_keep_point_three_seconds() {
        assert!((SilenceRules::kept_seconds(80) - 0.30).abs() < 1e-6);
        assert_eq!(SilenceRules::kept_seconds(100), 0.0);
        assert_eq!(SilenceRules::kept_seconds(10), 1.0);
        let input = concat(&[tone(1.0), silence(3.0), tone(1.0)]);
        let mut s = SilenceSkipper::new(R);
        s.set(-50, 80);
        let mut out = vec![];
        let cuts = s.process(&input, &mut out);
        assert!((secs(out.len()) - 2.30).abs() < 0.02);
        assert_eq!(cuts.len(), 1);
        let (a, b) = cuts[0];
        assert!(((b - a) as f32 / R as f32 - 2.7).abs() < 0.02);
        assert!((a as f32 / R as f32 - 1.3).abs() < 0.02);
        let short = concat(&[tone(1.0), silence(0.8), tone(1.0)]);
        let mut o2 = vec![];
        assert!(s.process(&short, &mut o2).is_empty());
        assert_eq!(o2.len(), short.len());
    }

    #[test]
    fn leading_silence_is_kept() {
        let input = concat(&[silence(2.0), tone(1.0)]);
        let mut s = SilenceSkipper::new(R);
        s.set(-50, 100);
        let mut out = vec![];
        s.process(&input, &mut out);
        assert_eq!(out.len(), input.len());
    }

    #[test]
    fn small_chunks_cut_the_same_as_one_call() {
        let input = concat(&[tone(1.0), silence(3.0), tone(1.0)]);
        let mut s = SilenceSkipper::new(R);
        let mut out = vec![];
        for c in input.chunks(2 * 1234) {
            s.process(c, &mut out);
        }
        assert!((secs(out.len()) - 2.30).abs() < 0.02);
    }
}
