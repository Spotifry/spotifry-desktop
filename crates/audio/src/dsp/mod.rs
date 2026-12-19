//! The sound processors that run on the decoded samples.

pub mod loudness;
pub mod silence;
pub mod spatial;
pub mod spectrum;
pub mod tempo;
pub mod tune;

pub use loudness::Leveler;
pub use silence::{SilenceRules, SilenceSkipper};
pub use spatial::{Crossfeed, SpatialSetting, mono_in_place};
pub use tune::{CEILING, FineTune, FineTuneSetting};

#[cfg(test)]
pub(crate) mod test_util {
    /// Interleaved stereo sine with the right channel empty.
    pub fn left_only_sine(hz: f32, secs: f32, rate: u32) -> Vec<f32> {
        let mut x = crate::testutil::sine(hz, secs, rate, 2, 0.5);
        x.iter_mut().skip(1).step_by(2).for_each(|v| *v = 0.0);
        x
    }

    pub fn rms_db_ch(x: &[f32], ch: usize) -> f64 {
        let v: Vec<f64> = x.iter().skip(ch).step_by(2).map(|s| *s as f64).collect();
        10.0 * (v.iter().map(|s| s * s).sum::<f64>() / v.len() as f64).log10()
    }
}
