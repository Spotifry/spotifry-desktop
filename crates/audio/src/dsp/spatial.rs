//! Headphone crossfeed and mono.
use std::f64::consts::PI;

/// `shadow_hz` is where the dulling starts, `cross_db` how much quieter the crossing sound is, `amount` 0..100 how much is mixed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpatialSetting {
    pub shadow_hz: i32,
    pub cross_db: i32,
    pub amount: i32,
}

impl SpatialSetting {
    pub const LIGHT: Self = Self {
        shadow_hz: 700,
        cross_db: 9,
        amount: 60,
    };
    pub const NATURAL: Self = Self {
        shadow_hz: 700,
        cross_db: 6,
        amount: 100,
    };
    pub const STRONG: Self = Self {
        shadow_hz: 550,
        cross_db: 4,
        amount: 100,
    };
    pub const PRESETS: [(&'static str, Self); 3] = [
        ("Light", Self::LIGHT),
        ("Natural", Self::NATURAL),
        ("Strong", Self::STRONG),
    ];

    /// How much of a side stays in its own ear, and how much crosses.
    pub fn gains(&self) -> (f64, f64) {
        let mix = self.amount.clamp(0, 100) as f64 / 100.0;
        let g = 10f64.powf(-(self.cross_db as f64) / 20.0);
        (1.0 - mix + mix / (1.0 + g), mix * g / (1.0 + g))
    }
}

impl Default for SpatialSetting {
    fn default() -> Self {
        Self::NATURAL
    }
}

pub struct Crossfeed {
    rate: u32,
    setting: Option<SpatialSetting>,
    /// Dulled crossing sound for the left and right ear.
    lp: [f64; 2],
}

impl Crossfeed {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            setting: None,
            lp: [0.0; 2],
        }
    }

    pub fn set(&mut self, s: Option<SpatialSetting>) {
        self.setting = s;
    }

    /// Interleaved stereo, in place.
    pub fn process(&mut self, x: &mut [f32]) {
        let Some(s) = self.setting else { return };
        let (own, cross) = s.gains();
        let k = 1.0 - (-2.0 * PI * s.shadow_hz as f64 / self.rate as f64).exp();
        for f in x.as_chunks_mut::<2>().0 {
            let (l, r) = (f[0] as f64, f[1] as f64);
            self.lp[0] += k * (cross * r - self.lp[0]);
            self.lp[1] += k * (cross * l - self.lp[1]);
            f[0] = (own * l + self.lp[0]) as f32;
            f[1] = (own * r + self.lp[1]) as f32;
        }
    }
}

/// Both ears get the middle of the two.
pub fn mono_in_place(x: &mut [f32]) {
    for f in x.as_chunks_mut::<2>().0 {
        let m = 0.5 * f[0] + 0.5 * f[1];
        f[0] = m;
        f[1] = m;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::test_util::{left_only_sine, rms_db_ch};

    #[test]
    fn spatial_natural_keeps_and_crosses_like_the_phone() {
        let (own, cross) = SpatialSetting::NATURAL.gains();
        assert!((own - 0.6661).abs() < 1e-4 && (cross - 0.3339).abs() < 1e-4);
        assert!(
            SpatialSetting {
                shadow_hz: 700,
                cross_db: 6,
                amount: 0
            }
            .gains()
                == (1.0, 0.0)
        );
        let mut x = left_only_sine(5000.0, 3.0, 44_100);
        let mut c = Crossfeed::new(44_100);
        c.set(Some(SpatialSetting::NATURAL));
        c.process(&mut x);
        let g = 10f64.powf(-6.0 / 20.0);
        let k = 1.0 - (-2.0 * PI * 700.0 / 44_100.0).exp();
        let w = 2.0 * PI * 5000.0 / 44_100.0;
        let dulled = k / ((1.0 - (1.0 - k) * w.cos()).hypot((1.0 - k) * w.sin()));
        assert!((rms_db_ch(&x, 1) - rms_db_ch(&x, 0) - 20.0 * (g * dulled).log10()).abs() < 0.5);
    }

    #[test]
    fn unset_leaves_the_sound_alone() {
        let mut x = left_only_sine(1000.0, 0.1, 48_000);
        let before = x.clone();
        Crossfeed::new(48_000).process(&mut x);
        assert_eq!(x, before);
    }

    #[test]
    fn mono_is_the_same_in_both_ears_and_6_db_down() {
        let mut x = left_only_sine(1000.0, 1.0, 48_000);
        let before = rms_db_ch(&x, 0);
        mono_in_place(&mut x);
        assert!((rms_db_ch(&x, 0) - rms_db_ch(&x, 1)).abs() < 0.1);
        assert!((rms_db_ch(&x, 0) - (before - 6.02)).abs() < 0.3);
    }
}
