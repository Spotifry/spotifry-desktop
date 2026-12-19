//! Balance, width, gain, limiter, high/low-pass and night mode, one stereo frame at a time.
use std::f64::consts::PI;

pub const CEILING: f32 = 0.891;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FineTuneSetting {
    pub balance: i32,
    pub width: i32,
    pub gain_db: i32,
    pub limiter: bool,
    pub high_pass_hz: i32,
    pub low_pass_hz: i32,
    pub night: i32,
}

impl FineTuneSetting {
    /// Every control where it started, so the sound can pass untouched.
    pub fn neutral() -> Self {
        Self {
            balance: 0,
            width: 100,
            gain_db: 0,
            limiter: false,
            high_pass_hz: 0,
            low_pass_hz: 0,
            night: 0,
        }
    }
}

impl Default for FineTuneSetting {
    fn default() -> Self {
        Self::neutral()
    }
}

/// Peak limiter: down at once, back up over about a tenth of a second.
pub(crate) struct Limiter {
    gain: f64,
    up: f64,
}

impl Limiter {
    pub fn new(rate: u32) -> Self {
        Self {
            gain: 1.0,
            up: 1.0 / (rate as f64 * 0.1),
        }
    }

    pub fn reset(&mut self) {
        self.gain = 1.0;
    }

    pub fn gain_for(&mut self, peak: f64) -> f64 {
        let ceiling = CEILING as f64;
        let want = if peak > ceiling { ceiling / peak } else { 1.0 };
        self.gain = if want < self.gain {
            want
        } else {
            self.gain + (1.0 - self.gain) * self.up
        };
        self.gain
    }
}

pub struct FineTune {
    setting: FineTuneSetting,
    rate: u32,
    level: f64,
    limiter: Limiter,
    /// b0, b1, b2, a1, a2 for the high-pass then the low-pass.
    co: [f64; 10],
    /// x1, x2, y1, y2 for each filter on each channel.
    st: [f64; 16],
}

impl Default for FineTune {
    fn default() -> Self {
        let mut t = Self {
            setting: FineTuneSetting::neutral(),
            rate: 44_100,
            level: 0.0,
            limiter: Limiter::new(44_100),
            co: [0.0; 10],
            st: [0.0; 16],
        };
        t.configure(44_100);
        t
    }
}

impl FineTune {
    pub fn configure(&mut self, rate: u32) {
        self.rate = rate;
        self.st = [0.0; 16];
        self.level = 0.0;
        self.limiter = Limiter::new(rate);
        self.design();
    }

    pub fn set(&mut self, s: FineTuneSetting) {
        let redo = self.setting.high_pass_hz != s.high_pass_hz || self.setting.low_pass_hz != s.low_pass_hz;
        self.setting = s;
        if redo {
            self.design();
        }
    }

    fn design(&mut self) {
        self.pass(0, self.setting.high_pass_hz, true);
        self.pass(1, self.setting.low_pass_hz, false);
    }

    // RBJ cookbook second-order filters, Q 0.707; a cut-off too close to half the rate is left off
    fn pass(&mut self, i: usize, hz: i32, high: bool) {
        let o = i * 5;
        if hz <= 0 || hz as f64 >= self.rate as f64 * 0.45 {
            self.co[o..o + 5].fill(0.0);
            return;
        }
        let w = 2.0 * PI * hz as f64 / self.rate as f64;
        let (c, al) = (w.cos(), w.sin() / (2.0 * std::f64::consts::FRAC_1_SQRT_2));
        let a0 = 1.0 + al;
        let b0 = (if high { 1.0 + c } else { 1.0 - c }) / 2.0 / a0;
        let b1 = (if high { -(1.0 + c) } else { 1.0 - c }) / a0;
        self.co[o..o + 5].copy_from_slice(&[b0, b1, b0, -2.0 * c / a0, (1.0 - al) / a0]);
    }

    fn filter(&mut self, x: f64, f: usize, ch: usize) -> f64 {
        let o = f * 5;
        if self.co[o] == 0.0 {
            return x;
        }
        let c = &self.co[o..o + 5];
        let s = (ch * 2 + f) * 4;
        let st = &mut self.st[s..s + 4];
        let y = c[0] * x + c[1] * st[0] + c[2] * st[1] - c[3] * st[2] - c[4] * st[3];
        st[1] = st[0];
        st[0] = x;
        st[3] = st[2];
        st[2] = y;
        y
    }

    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let t = self.setting;
        let (mut a, mut b) = (l as f64, r as f64);
        if t.width != 100 {
            let m = (a + b) / 2.0;
            let s = (a - b) / 2.0 * (t.width as f64 / 100.0);
            (a, b) = (m + s, m - s);
        }
        if t.high_pass_hz > 0 || t.low_pass_hz > 0 {
            for f in 0..2 {
                a = self.filter(a, f, 0);
                b = self.filter(b, f, 1);
            }
        }
        // balance takes the far side down and leaves the near one alone
        if t.balance != 0 {
            let k = 1.0 - t.balance.abs() as f64 / 100.0;
            if t.balance > 0 {
                a *= k;
            } else {
                b *= k;
            }
        }
        if t.night > 0 {
            let (threshold, ratio, makeup_db) = if t.night == 1 {
                (-24.0, 2.0, 6.0)
            } else {
                (-30.0, 4.0, 14.0)
            };
            let peak = a.abs().max(b.abs());
            // the level follows the peak up in 10 ms and down in 250 ms
            let secs = if peak > self.level { 0.010 } else { 0.250 };
            self.level = peak + (self.level - peak) * (-1.0 / (self.rate as f64 * secs)).exp();
            let db = 20.0 * self.level.max(1e-6).log10();
            let over = db - threshold;
            let reduce_db = if over > 0.0 { over * (1.0 - 1.0 / ratio) } else { 0.0 };
            let g = 10f64.powf((makeup_db - reduce_db) / 20.0);
            (a, b) = (a * g, b * g);
        }
        let g = 10f64.powf(t.gain_db as f64 / 20.0);
        (a, b) = (a * g, b * g);
        // night mode lifts the quiet parts, so it always has the limiter behind it
        if t.limiter || t.night > 0 {
            let g = self.limiter.gain_for(a.abs().max(b.abs()));
            (a, b) = (a * g, b * g);
        } else {
            self.limiter.reset();
        }
        (a as f32, b as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;

    fn tuner(s: FineTuneSetting) -> FineTune {
        let mut t = FineTune::default();
        t.configure(RATE);
        t.set(s);
        t
    }

    fn rounded((a, b): (f32, f32)) -> (f32, f32) {
        ((a * 1000.0).round() / 1000.0, (b * 1000.0).round() / 1000.0)
    }

    /// Peak of the second half of a mono sine run through the tuner.
    fn tone_peak(t: &mut FineTune, hz: f64, amp: f64) -> f32 {
        let n = RATE as usize;
        let mut peak = 0f32;
        for i in 0..n {
            let v = (amp * (2.0 * PI * hz * i as f64 / RATE as f64).sin()) as f32;
            let (l, _) = t.process(v, v);
            if i > n / 2 {
                peak = peak.max(l.abs());
            }
        }
        peak
    }

    #[test]
    fn neutral_passes_untouched() {
        let mut t = tuner(FineTuneSetting::neutral());
        assert_eq!(t.process(0.3, -0.2), (0.3, -0.2));
    }

    #[test]
    fn balance_right_takes_the_left_down() {
        let mut t = tuner(FineTuneSetting {
            balance: 100,
            ..Default::default()
        });
        assert_eq!(rounded(t.process(0.5, 0.5)), (0.0, 0.5));
    }

    #[test]
    fn width_zero_is_mono_and_200_is_wider() {
        let mut t = tuner(FineTuneSetting {
            width: 0,
            ..Default::default()
        });
        assert_eq!(rounded(t.process(0.4, 0.0)), (0.2, 0.2));
        let mut t = tuner(FineTuneSetting {
            width: 200,
            ..Default::default()
        });
        assert_eq!(rounded(t.process(0.4, 0.0)), (0.6, -0.2));
    }

    #[test]
    fn width_150_and_balance_60_match_the_old_pan() {
        let mut t = tuner(FineTuneSetting {
            width: 150,
            balance: 60,
            ..Default::default()
        });
        assert_eq!(rounded(t.process(1.0, 0.0)), (0.5, -0.25));
    }

    #[test]
    fn gain_6_db_doubles() {
        let mut t = tuner(FineTuneSetting {
            gain_db: 6,
            ..Default::default()
        });
        assert!((t.process(0.1, 0.1).0 - 0.2).abs() < 0.005);
    }

    #[test]
    fn high_pass_cuts_the_low() {
        let s = FineTuneSetting {
            high_pass_hz: 200,
            ..Default::default()
        };
        assert!(tone_peak(&mut tuner(s), 50.0, 0.1) < 0.015);
        assert!((tone_peak(&mut tuner(s), 5000.0, 0.1) - 0.1).abs() < 0.01);
    }

    #[test]
    fn low_pass_cuts_the_high() {
        let s = FineTuneSetting {
            low_pass_hz: 2000,
            ..Default::default()
        };
        assert!(tone_peak(&mut tuner(s), 12_000.0, 0.1) < 0.01);
        assert!((tone_peak(&mut tuner(s), 200.0, 0.1) - 0.1).abs() < 0.01);
    }

    #[test]
    fn night_strong_evens_out_and_stays_under_the_ceiling() {
        let s = FineTuneSetting {
            night: 2,
            ..Default::default()
        };
        let loud = tone_peak(&mut tuner(s), 1000.0, 0.8);
        let quiet = tone_peak(&mut tuner(s), 1000.0, 0.02);
        assert!(loud / quiet < 12.5, "{loud} {quiet}");
        assert!(loud <= CEILING + 1e-3);
    }

    #[test]
    fn limiter_holds_the_ceiling() {
        let on = FineTuneSetting {
            gain_db: 15,
            limiter: true,
            ..Default::default()
        };
        let off = FineTuneSetting { limiter: false, ..on };
        assert!(tone_peak(&mut tuner(on), 1000.0, 0.9) <= CEILING + 1e-3);
        assert!(tone_peak(&mut tuner(off), 1000.0, 0.9) > 1.0);
    }
}
