use std::f64::consts::PI;

/// Share of the overlap trimmed off where two songs meet.
pub const OVERLAP_CUT: f32 = 0.2;
/// The cutoff at which a filter of that mode lets everything through.
pub const SWEEP_OPEN_HZ: fn(FilterMode) -> f32 = |m| if m == FilterMode::LowPass { 18_000.0 } else { 20.0 };

/// How two songs are joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransitionStyle {
    #[default]
    Silk,
    BassSwap,
    FilterSweep,
    Auto,
}

impl TransitionStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Silk => "Silk blend",
            Self::BassSwap => "Bass swap",
            Self::FilterSweep => "Filter sweep",
            Self::Auto => "Auto",
        }
    }

    /// The style at a saved index; a bad index is Silk.
    pub fn of(i: i32) -> Self {
        match i {
            1 => Self::BassSwap,
            2 => Self::FilterSweep,
            3 => Self::Auto,
            _ => Self::Silk,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterMode {
    Off,
    HighPass,
    LowPass,
}

/// What one song does at a moment of the overlap: its gain and a filter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceShape {
    pub gain: f32,
    pub mode: FilterMode,
    pub hz: f32,
}

/// Auto picks per pair: off the beat is dulled, a long one on the beat swaps bass, a short one is blended.
pub fn pick_style(style: TransitionStyle, on_beat: bool, length_ms: i64) -> TransitionStyle {
    match style {
        TransitionStyle::Auto if !on_beat => TransitionStyle::FilterSweep,
        TransitionStyle::Auto if length_ms >= 6_000 => TransitionStyle::BassSwap,
        TransitionStyle::Auto => TransitionStyle::Silk,
        s => s,
    }
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn log_mix(a: f32, b: f32, t: f32) -> f32 {
    a * (b / a).powf(t)
}

/// The old and the new song's voice `f` (0..1) of the way through the overlap. Gains are equal power.
pub fn transition_voices(style: TransitionStyle, f: f32) -> (VoiceShape, VoiceShape) {
    let old = (f * std::f32::consts::FRAC_PI_2).cos();
    let new = (f * std::f32::consts::FRAC_PI_2).sin();
    let v = |gain, mode, hz| VoiceShape { gain, mode, hz };
    match style {
        // the old low end leaves as the new one arrives, so two basslines never play together
        TransitionStyle::BassSwap => {
            let a = smooth((f - 0.4) / 0.2);
            (
                v(old, FilterMode::HighPass, log_mix(20.0, 300.0, a)),
                v(new, FilterMode::HighPass, log_mix(300.0, 20.0, a)),
            )
        }
        TransitionStyle::FilterSweep => (
            v(old, FilterMode::LowPass, log_mix(18_000.0, 250.0, f)),
            v(new, FilterMode::LowPass, log_mix(250.0, 18_000.0, f)),
        ),
        _ => (v(old, FilterMode::Off, 0.0), v(new, FilterMode::Off, 0.0)),
    }
}

/// Volume for the fade between songs: the last `fade` ms go down to silent and, when the song began by
/// running on from the one before, its first `fade` ms come up from silent. 1 everywhere else.
pub fn fade_gain(pos: i64, dur: i64, fade: i64, fade_in: bool) -> f32 {
    if fade <= 0 {
        return 1.0;
    }
    let out = if dur > 0 { (dur - pos) as f32 / fade as f32 } else { 1.0 };
    let inn = if fade_in { pos as f32 / fade as f32 } else { 1.0 };
    out.min(inn).clamp(0.0, 1.0)
}

const BLOCK: usize = 64;

#[derive(Clone, Copy, Default)]
struct Coef {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

/// Two cascaded 12 dB/oct stages (Q 0.707) on interleaved stereo; the cutoff is retuned per 64-frame
/// block without resetting state, so a moving cutoff doesn't click.
pub struct SweepFilter {
    rate: f64,
    mode: FilterMode,
    hz: f32,
    coef: Coef,
    // [channel][stage] = (z1, z2)
    z: [[(f64, f64); 2]; 2],
}

impl SweepFilter {
    pub fn new(rate: u32) -> Self {
        Self {
            rate: rate as f64,
            mode: FilterMode::Off,
            hz: 0.0,
            coef: Coef::default(),
            z: [[(0.0, 0.0); 2]; 2],
        }
    }

    pub fn set(&mut self, mode: FilterMode, hz: f32) {
        if mode == self.mode && hz == self.hz {
            return;
        }
        self.mode = mode;
        self.hz = hz;
        if mode == FilterMode::Off {
            return;
        }
        // RBJ cookbook, cutoff kept under Nyquist
        let w = 2.0 * PI * (hz as f64).clamp(1.0, self.rate * 0.49) / self.rate;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        let (b0, b1) = if mode == FilterMode::LowPass {
            ((1.0 - c) / 2.0, 1.0 - c)
        } else {
            ((1.0 + c) / 2.0, -(1.0 + c))
        };
        self.coef = Coef {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b0 / a0,
            a1: -2.0 * c / a0,
            a2: (1.0 - alpha) / a0,
        };
    }

    pub fn process(&mut self, x: &mut [f32]) {
        if self.mode == FilterMode::Off {
            return;
        }
        let k = self.coef;
        for block in x.chunks_mut(BLOCK * 2) {
            for (i, v) in block.iter_mut().enumerate() {
                let mut s = *v as f64;
                for z in &mut self.z[i % 2] {
                    let y = k.b0 * s + z.0;
                    z.0 = k.b1 * s - k.a1 * y + z.1;
                    z.1 = k.b2 * s - k.a2 * y;
                    s = y;
                }
                *v = s as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::sine;

    fn rms_db(x: &[f32]) -> f64 {
        let ms = x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64;
        10.0 * ms.log10()
    }

    #[test]
    fn silk_is_plain_equal_power() {
        let (o, n) = transition_voices(TransitionStyle::Silk, 0.5);
        assert_eq!((o.mode, n.mode), (FilterMode::Off, FilterMode::Off));
        assert!((o.gain * o.gain + n.gain * n.gain - 1.0).abs() < 1e-5);
    }

    #[test]
    fn bass_swap_hands_the_low_end_over() {
        let (o0, n0) = transition_voices(TransitionStyle::BassSwap, 0.0);
        let (o1, n1) = transition_voices(TransitionStyle::BassSwap, 1.0);
        assert!(o0.hz <= 25.0 && n0.hz >= 290.0);
        assert!(o1.hz >= 290.0 && n1.hz <= 25.0);
        assert_eq!(o0.mode, FilterMode::HighPass);
    }

    #[test]
    fn filter_sweep_dulls_the_old_and_opens_the_new() {
        let (o0, n0) = transition_voices(TransitionStyle::FilterSweep, 0.0);
        let (o1, n1) = transition_voices(TransitionStyle::FilterSweep, 1.0);
        assert!(o0.hz > 17_000.0 && n0.hz < 300.0);
        assert!(o1.hz < 300.0 && n1.hz > 17_000.0);
    }

    #[test]
    fn auto_picks_per_pair() {
        use TransitionStyle::*;
        assert_eq!(pick_style(Auto, true, 12_000), BassSwap);
        assert_eq!(pick_style(Auto, true, 3_000), Silk);
        assert_eq!(pick_style(Auto, false, 12_000), FilterSweep);
        assert_eq!(pick_style(Silk, false, 12_000), Silk);
    }

    #[test]
    fn labels_and_bad_index() {
        assert_eq!(TransitionStyle::of(1).label(), "Bass swap");
        assert_eq!(TransitionStyle::of(3).label(), "Auto");
        assert_eq!(TransitionStyle::of(99), TransitionStyle::Silk);
        assert_eq!(TransitionStyle::of(-1), TransitionStyle::Silk);
        assert_eq!(TransitionStyle::Silk.label(), "Silk blend");
        assert_eq!(SWEEP_OPEN_HZ(FilterMode::HighPass), 20.0);
        assert_eq!(SWEEP_OPEN_HZ(FilterMode::LowPass), 18_000.0);
    }

    #[test]
    fn fade_gain_follows_the_phone() {
        assert_eq!(fade_gain(1000, 10_000, 0, true), 1.0);
        assert!((fade_gain(9_000, 10_000, 2_000, false) - 0.5).abs() < 1e-6);
        assert!((fade_gain(500, 10_000, 2_000, true) - 0.25).abs() < 1e-6);
        assert_eq!(fade_gain(5_000, 0, 2_000, false), 1.0);
    }

    #[test]
    fn the_sweep_cuts_like_two_12_db_steps() {
        let mut lp = SweepFilter::new(44_100);
        lp.set(FilterMode::LowPass, 300.0);
        let mut x = sine(5000.0, 2.0, 44_100, 2, 0.5);
        let before = rms_db(&x);
        lp.process(&mut x);
        assert!(rms_db(&x[44_100..]) < before - 30.0);
        let mut hp = SweepFilter::new(44_100);
        hp.set(FilterMode::HighPass, 300.0);
        let mut y = sine(5000.0, 2.0, 44_100, 2, 0.5);
        hp.process(&mut y);
        assert!((rms_db(&y[44_100..]) - before).abs() < 0.5);
    }
}
