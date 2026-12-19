//! Ten-band equalizer: the filter maths, the curve the page draws, and the processor that plays it.
// Peak filter maths, frequency response and the fade between settings adapted from Mochy Desktop (GPL-3.0), see licenses/Mochy-Desktop-NOTICE.txt

use std::f64::consts::{LN_2, PI};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

pub const EQ_BANDS: usize = 10;
/// How far a band goes up or down, in millibels (100 = 1 dB).
pub const EQ_MAX_MB: i32 = 1200;
/// Each band's centre: one octave apart, 31 Hz to 16 kHz.
pub const EQ_CENTERS_HZ: [f64; EQ_BANDS] = [
    31.25, 62.5, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];
/// Each band's width in octaves: wider than the one octave between bands; narrower leaves dips you can hear between them.
pub const EQ_WIDTH_OCTAVES: f64 = 1.39;

/// Q from a width in octaves, and back.
pub fn q_of(octaves: f64) -> f64 {
    2f64.powf(octaves).sqrt() / (2f64.powf(octaves) - 1.0)
}
pub fn octaves_of(q: f64) -> f64 {
    2.0 / LN_2 * (1.0 / (2.0 * q)).asinh()
}

pub const EQ_MIN_HZ: f64 = 20.0;
pub const EQ_MAX_HZ: f64 = 20_000.0;
pub const EQ_MIN_Q: f64 = 0.3;
pub const EQ_MAX_Q: f64 = 10.0;

/// Where each band sits (`hz`) and how wide it is (`q`). Saved as "hz:q" per band; anything unreadable is `DEFAULT`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandShape {
    pub hz: [f64; EQ_BANDS],
    pub q: [f64; EQ_BANDS],
}

impl BandShape {
    /// `q_of(EQ_WIDTH_OCTAVES)`, written out because it can't be computed in a constant.
    pub const DEFAULT: BandShape = BandShape {
        hz: EQ_CENTERS_HZ,
        q: [0.9988262647420054; EQ_BANDS],
    };

    pub fn is_default(&self) -> bool {
        *self == Self::DEFAULT
    }
    /// Whether band `b` sits or spreads differently from the default.
    pub fn moved(&self, b: usize) -> bool {
        self.hz[b] != Self::DEFAULT.hz[b] || self.q[b] != Self::DEFAULT.q[b]
    }
    pub fn with(&self, b: usize, hz: f64, q: f64) -> BandShape {
        let mut s = *self;
        s.hz[b] = hz.clamp(EQ_MIN_HZ, EQ_MAX_HZ);
        s.q[b] = q.clamp(EQ_MIN_Q, EQ_MAX_Q);
        s
    }
    pub fn encode(&self) -> String {
        (0..EQ_BANDS)
            .map(|i| format!("{}:{}", self.hz[i], self.q[i]))
            .collect::<Vec<_>>()
            .join(",")
    }
    pub fn decode(s: Option<&str>) -> BandShape {
        let Some(s) = s else { return Self::DEFAULT };
        let mut shape = Self::DEFAULT;
        let mut n = 0;
        for part in s.split(',') {
            let nums: Vec<f64> = part.split(':').filter_map(|v| v.parse().ok()).collect();
            if n >= EQ_BANDS
                || nums.len() != 2
                || !(EQ_MIN_HZ..=EQ_MAX_HZ).contains(&nums[0])
                || !(EQ_MIN_Q..=EQ_MAX_Q).contains(&nums[1])
            {
                return Self::DEFAULT;
            }
            shape.hz[n] = nums[0];
            shape.q[n] = nums[1];
            n += 1;
        }
        if n == EQ_BANDS { shape } else { Self::DEFAULT }
    }
}

/// Android's own equalizer values, so a preset saved from it keeps its name and its sound.
pub fn eq_presets() -> Vec<(&'static str, [i32; EQ_BANDS])> {
    let old: [(&str, [i32; 5]); 10] = [
        ("Normal", [300, 0, 0, 0, 300]),
        ("Classical", [500, 300, -200, 400, 400]),
        ("Dance", [600, 0, 200, 400, 100]),
        ("Flat", [0, 0, 0, 0, 0]),
        ("Folk", [300, 0, 0, 200, -100]),
        ("Heavy Metal", [400, 100, 900, 300, 0]),
        ("Hip Hop", [500, 300, 0, 100, 300]),
        ("Jazz", [400, 200, -200, 200, 500]),
        ("Pop", [-100, 200, 500, 100, -200]),
        ("Rock", [500, 300, -100, 300, 500]),
    ];
    old.iter().map(|(n, l)| (*n, eq_from_old_bands(l))).collect()
}

/// The boost or cut in dB at `hz`: straight lines between the bars on a log scale, flat past the ends.
pub fn eq_db_at(hz: f64, centers: &[f64], levels_mb: &[i32]) -> f64 {
    let n = centers.len().min(levels_mb.len());
    if n == 0 {
        return 0.0;
    }
    if hz <= centers[0] {
        return levels_mb[0] as f64 / 100.0;
    }
    for i in 1..n {
        if hz <= centers[i] {
            let t = (hz.ln() - centers[i - 1].ln()) / (centers[i].ln() - centers[i - 1].ln());
            return (levels_mb[i - 1] as f64 + t * (levels_mb[i] - levels_mb[i - 1]) as f64) / 100.0;
        }
    }
    levels_mb[n - 1] as f64 / 100.0
}

/// Levels saved from the phone's equalizer (usually five bars: 60 Hz, 230 Hz, 910 Hz, 3.6 kHz, 14 kHz), turned into the ten bands.
pub fn eq_from_old_bands(levels_mb: &[i32]) -> [i32; EQ_BANDS] {
    if levels_mb.is_empty() {
        return [0; EQ_BANDS];
    }
    let last = (levels_mb.len() - 1).max(1) as f64;
    let centers: Vec<f64> = (0..levels_mb.len())
        .map(|i| (60.0 * (14_000.0f64 / 60.0).powf(i as f64 / last)).trunc())
        .collect();
    std::array::from_fn(|i| {
        ((eq_db_at(EQ_CENTERS_HZ[i], &centers, levels_mb) * 100.0) as i32).clamp(-EQ_MAX_MB, EQ_MAX_MB)
    })
}

const DESIGN_ROUNDS: usize = 24;
/// Each round fixes only part of the error: the wide filters overlap too much to fix it all in one go.
const CORRECTION: f64 = 0.7;
const MAX_FILTER_DB: f64 = 24.0;
const PEAK_POINTS: usize = 240;
/// Further than this from the level asked for, a corrected gain is a correction that ran away.
const RUNAWAY_DB: f64 = 12.0;

/// The filters for one set of band levels: what the sound goes through and what the page draws.
#[derive(Debug, Clone)]
pub struct EqDesign {
    rate: f64,
    /// b0, b1, b2, a1, a2 of each band.
    pub coefficients: [f64; EQ_BANDS * 5],
    /// Each band's own filter gain in dB, after the correction for overlap.
    pub gains_db: [f64; EQ_BANDS],
    /// Turns everything down by the curve's highest boost, so a loud song can't clip when boosted.
    pub preamp: f64,
}

impl EqDesign {
    pub fn new(levels_mb: &[i32], rate: u32, shape: &BandShape) -> EqDesign {
        let rate = rate as f64;
        let mut d = EqDesign {
            rate,
            coefficients: [0.0; EQ_BANDS * 5],
            gains_db: [0.0; EQ_BANDS],
            preamp: 1.0,
        };
        // a band too close to half the sample rate can't be filtered; it stays at 0
        let usable: [bool; EQ_BANDS] = std::array::from_fn(|i| shape.hz[i] < rate * 0.45);
        let want: [f64; EQ_BANDS] = std::array::from_fn(|i| {
            if usable[i] {
                levels_mb.get(i).copied().unwrap_or(0).clamp(-EQ_MAX_MB, EQ_MAX_MB) as f64 / 100.0
            } else {
                0.0
            }
        });
        let mut gains = want;
        for _ in 0..DESIGN_ROUNDS {
            d.build(&gains, shape);
            for i in 0..EQ_BANDS {
                if usable[i] {
                    gains[i] = (gains[i] + CORRECTION * (want[i] - d.response_db(shape.hz[i])))
                        .clamp(-MAX_FILTER_DB, MAX_FILTER_DB);
                }
            }
        }
        // two bands moved onto one spot with different levels can't both be met: use the plain levels, like a parametric equalizer
        if !shape.is_default()
            && (0..EQ_BANDS).any(|i| gains[i].abs() >= MAX_FILTER_DB - 0.01 || (gains[i] - want[i]).abs() > RUNAWAY_DB)
        {
            gains = want;
        }
        d.build(&gains, shape);
        d.gains_db = gains;
        let top = rate * 0.49;
        let peak = (0..PEAK_POINTS)
            .map(|i| d.response_db(20.0 * (top / 20.0).powf(i as f64 / (PEAK_POINTS - 1) as f64)))
            .fold(0.0, f64::max);
        d.preamp = 10f64.powf(-peak / 20.0);
        d
    }

    /// The peak filter from the RBJ audio EQ cookbook, in its bandwidth form (it keeps its width near the top of the range).
    fn build(&mut self, gains: &[f64; EQ_BANDS], shape: &BandShape) {
        for i in 0..EQ_BANDS {
            let w = 2.0 * PI * shape.hz[i].min(self.rate * 0.49) / self.rate;
            let alpha = w.sin() * (LN_2 / 2.0 * octaves_of(shape.q[i]) * w / w.sin()).sinh();
            let a = 10f64.powf(gains[i] / 40.0);
            let a0 = 1.0 + alpha / a;
            let c = &mut self.coefficients[i * 5..i * 5 + 5];
            c[0] = (1.0 + alpha * a) / a0;
            c[1] = -2.0 * w.cos() / a0;
            c[2] = (1.0 - alpha * a) / a0;
            c[3] = -2.0 * w.cos() / a0;
            c[4] = (1.0 - alpha / a) / a0;
        }
    }

    /// What the bands do to `hz` in dB, before `preamp`.
    pub fn response_db(&self, hz: f64) -> f64 {
        let (c1, c2) = (2.0 * PI * hz / self.rate, 4.0 * PI * hz / self.rate);
        let (c1, c2) = (c1.cos(), c2.cos());
        (0..EQ_BANDS).map(|i| self.one_db(i, c1, c2)).sum()
    }

    /// What band `b` alone does to `hz` in dB: its own hill on the graph.
    pub fn band_db(&self, b: usize, hz: f64) -> f64 {
        self.one_db(b, (2.0 * PI * hz / self.rate).cos(), (4.0 * PI * hz / self.rate).cos())
    }

    fn one_db(&self, i: usize, c1: f64, c2: f64) -> f64 {
        let [b0, b1, b2, a1, a2] = [0, 1, 2, 3, 4].map(|k| self.coefficients[i * 5 + k]);
        let top = b0 * b0 + b1 * b1 + b2 * b2 + 2.0 * (b0 * b1 + b1 * b2) * c1 + 2.0 * b0 * b2 * c2;
        let bottom = 1.0 + a1 * a1 + a2 * a2 + 2.0 * (a1 + a1 * a2) * c1 + 2.0 * a2 * c2;
        10.0 * (top.max(1e-20) / bottom.max(1e-20)).log10()
    }
}

/// Rounds like `Math.round` in the app this was ported from: halves go up.
fn round_to(x: f64, step: f64) -> f64 {
    ((x / step + 0.5).floor()) * step
}

/// A frequency slider's position (0 to 1, on a log scale) to Hz, rounded the way a person reads it: 47, 125, 3150, 12500.
pub fn eq_hz_at(t: f64) -> f64 {
    let hz = EQ_MIN_HZ * (EQ_MAX_HZ / EQ_MIN_HZ).powf(t.clamp(0.0, 1.0));
    let step = if hz < 100.0 {
        1.0
    } else if hz < 1000.0 {
        5.0
    } else if hz < 10_000.0 {
        50.0
    } else {
        100.0
    };
    round_to(hz, step).clamp(EQ_MIN_HZ, EQ_MAX_HZ)
}
pub fn eq_hz_pos(hz: f64) -> f64 {
    (hz / EQ_MIN_HZ).ln() / (EQ_MAX_HZ / EQ_MIN_HZ).ln()
}

/// A width slider's position (0 wide to 1 narrow, on a log scale) to Q, to two places below 1 and one above.
pub fn eq_q_at(t: f64) -> f64 {
    let q = EQ_MIN_Q * (EQ_MAX_Q / EQ_MIN_Q).powf(t.clamp(0.0, 1.0));
    round_to(q, if q < 1.0 { 0.01 } else { 0.1 }).clamp(EQ_MIN_Q, EQ_MAX_Q)
}
pub fn eq_q_pos(q: f64) -> f64 {
    (q / EQ_MIN_Q).ln() / (EQ_MAX_Q / EQ_MIN_Q).ln()
}

/// "Q 1.0 · medium": the number for those who know it, a word for everyone else.
pub fn eq_q_text(q: f64) -> String {
    let n = if q < 1.0 { format!("{q:.2}") } else { format!("{q:.1}") };
    let word = if q < 0.8 {
        "wide"
    } else if q > 2.5 {
        "narrow"
    } else {
        "medium"
    };
    format!("Q {n} · {word}")
}

/// What the equalizer is asked to do: band levels and the shape of the bands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqDesignInput {
    pub levels_mb: [i32; EQ_BANDS],
    pub shape: BandShape,
}

impl EqDesignInput {
    pub fn new(levels_mb: [i32; EQ_BANDS], shape: BandShape) -> Self {
        Self { levels_mb, shape }
    }
}

/// The page writes a versioned setting; the audio callback notices the new version and picks it up
/// without ever waiting for the lock (`try_lock`: if the page is mid-write it tries again next buffer).
#[derive(Default)]
pub struct EqControl {
    version: AtomicU32,
    input: Mutex<Option<EqDesignInput>>,
}

impl EqControl {
    /// `None` turns the equalizer off.
    pub fn set(&self, input: Option<EqDesignInput>) {
        *self.input.lock().unwrap_or_else(|e| e.into_inner()) = input;
        self.version.fetch_add(1, Ordering::Release);
    }
}

/// Frames over which the preamp moves to a new value, so changing a setting doesn't click.
const GAIN_RAMP_FRAMES: usize = 480;

struct Active {
    coeffs: [f64; EQ_BANDS * 5],
    on: [bool; EQ_BANDS],
    preamp: f64,
}

/// The ten filters on a stereo stream (transposed direct form II per band per channel).
pub struct Equalizer {
    rate: u32,
    seen: u32,
    active: Option<Active>,
    z: [[[f64; 2]; 2]; EQ_BANDS],
    gain: f64,
    step: f64,
    ramp_left: usize,
}

impl Equalizer {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            seen: 0,
            active: None,
            z: [[[0.0; 2]; 2]; EQ_BANDS],
            gain: 1.0,
            step: 0.0,
            ramp_left: 0,
        }
    }

    fn pick_up(&mut self, control: &EqControl) {
        let v = control.version.load(Ordering::Acquire);
        if v == self.seen {
            return;
        }
        let Ok(guard) = control.input.try_lock() else { return };
        let input = *guard;
        drop(guard);
        self.seen = v;
        match input.filter(|i| i.levels_mb.iter().any(|&l| l != 0)) {
            None => {
                self.active = None;
                self.z = [[[0.0; 2]; 2]; EQ_BANDS];
                self.gain = 1.0;
                self.ramp_left = 0;
            }
            Some(i) => {
                let d = EqDesign::new(&i.levels_mb, self.rate, &i.shape);
                if self.active.is_none() {
                    self.gain = 1.0;
                }
                self.ramp_left = GAIN_RAMP_FRAMES;
                self.step = (d.preamp - self.gain) / GAIN_RAMP_FRAMES as f64;
                self.active = Some(Active {
                    coeffs: d.coefficients,
                    on: d.gains_db.map(|g| g.abs() >= 0.01),
                    preamp: d.preamp,
                });
            }
        }
    }

    pub fn process(&mut self, control: &EqControl, interleaved_stereo: &mut [f32]) {
        self.pick_up(control);
        let Some(a) = &self.active else { return };
        for frame in interleaved_stereo.as_chunks_mut::<2>().0 {
            if self.ramp_left > 0 {
                self.ramp_left -= 1;
                self.gain = if self.ramp_left == 0 {
                    a.preamp
                } else {
                    self.gain + self.step
                };
            }
            for (ch, s) in frame.iter_mut().enumerate() {
                let mut x = *s as f64;
                for b in (0..EQ_BANDS).filter(|&b| a.on[b]) {
                    let [b0, b1, b2, a1, a2] = [0, 1, 2, 3, 4].map(|k| a.coeffs[b * 5 + k]);
                    let z = &mut self.z[b][ch];
                    let y = b0 * x + z[0];
                    z[0] = b1 * x - a1 * y + z[1];
                    z[1] = b2 * x - a2 * y;
                    x = y;
                }
                *s = (x * self.gain) as f32;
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
    fn rms_db_of_sine(amp: f64) -> f64 {
        20.0 * (amp / 2f64.sqrt()).log10()
    }

    #[test]
    fn presets_are_the_phones() {
        let p = eq_presets();
        assert_eq!(p.len(), 10);
        assert_eq!(
            p.iter().map(|x| x.0).collect::<Vec<_>>(),
            [
                "Normal",
                "Classical",
                "Dance",
                "Flat",
                "Folk",
                "Heavy Metal",
                "Hip Hop",
                "Jazz",
                "Pop",
                "Rock"
            ]
        );
        assert_eq!(p[3].1, [0; 10]);
        assert_eq!(eq_from_old_bands(&[300, 0, 0, 0, 300]), p[0].1);
    }

    #[test]
    fn shape_round_trips_and_bad_text_is_default() {
        let s = BandShape::DEFAULT.with(3, 300.0, 2.0);
        assert_eq!(BandShape::decode(Some(&s.encode())), s);
        assert!(BandShape::decode(Some("1:2")).is_default());
        assert!(BandShape::decode(None).is_default());
        assert!(BandShape::DEFAULT.with(0, 5.0, 50.0).hz[0] == 20.0);
        assert!((BandShape::DEFAULT.q[0] - q_of(EQ_WIDTH_OCTAVES)).abs() < 1e-12);
    }

    #[test]
    fn each_band_lands_on_its_level() {
        let levels = [600, 600, 600, 600, 600, 600, 0, 0, 0, 0];
        let d = EqDesign::new(&levels, 48_000, &BandShape::DEFAULT);
        for (b, hz) in EQ_CENTERS_HZ.iter().take(6).enumerate() {
            assert!((d.response_db(*hz) - 6.0).abs() < 0.3, "band {b}");
        }
        assert!((d.preamp - 10f64.powf(-d.response_db(250.0).max(6.0) / 20.0)).abs() < 0.05);
    }

    #[test]
    fn the_processor_sounds_like_the_curve() {
        let rock = eq_presets()[9].1;
        let d = EqDesign::new(&rock, 48_000, &BandShape::DEFAULT);
        for hz in [60.0, 440.0, 1000.0, 3000.0, 12000.0] {
            let mut x = sine(hz as f32, 3.0, 48_000, 2, 0.25);
            let mut eq = Equalizer::new(48_000);
            let c = EqControl::default();
            c.set(Some(EqDesignInput::new(rock, BandShape::DEFAULT)));
            eq.process(&c, &mut x);
            let heard = rms_db(&x[48_000 * 2..]) - rms_db_of_sine(0.25);
            let expected = d.response_db(hz) + 20.0 * d.preamp.log10();
            assert!((heard - expected).abs() < 0.3, "at {hz} Hz: {heard} vs {expected}");
        }
    }

    #[test]
    fn flat_or_off_leaves_the_sound_alone() {
        let mut x = sine(1000.0, 0.1, 48_000, 2, 0.5);
        let y = x.clone();
        let c = EqControl::default();
        c.set(Some(EqDesignInput::new([0; 10], BandShape::DEFAULT)));
        Equalizer::new(48_000).process(&c, &mut x);
        assert_eq!(x, y);
        c.set(None);
        Equalizer::new(48_000).process(&c, &mut x);
        assert_eq!(x, y);
    }

    #[test]
    fn slider_maps_round_like_a_person() {
        assert_eq!(eq_hz_at(0.0), 20.0);
        assert_eq!(eq_hz_at(1.0), 20_000.0);
        assert_eq!(eq_q_text(1.0), "Q 1.0 · medium");
        assert_eq!(eq_q_text(0.5), "Q 0.50 · wide");
        assert_eq!(eq_q_text(3.0), "Q 3.0 · narrow");
        assert!((eq_hz_pos(eq_hz_at(0.37)) - 0.37).abs() < 0.01);
    }
}
