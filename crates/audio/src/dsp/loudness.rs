//! Same loudness: one gain per song towards -14 LUFS, then keeps peaks under the ceiling.
use super::tune::Limiter;
use crate::levels::SongLevel;
use ebur128::{EbuR128, Mode};

const TARGET_LUFS: f64 = -14.0;
const MIN_DB: f64 = -12.0;
const MAX_DB: f64 = 6.0;
/// Quieter than this counts as silence.
const FLOOR_LUFS: f64 = -50.0;
/// Most the gain moves per 100 ms block, so a change is never heard as a jump.
const STEP_DB: f64 = 0.3;
/// Blocks of sound heard before the average is trusted enough to aim for.
const AIM_AFTER: u32 = 20;
/// Blocks of sound heard before the level is worth remembering.
const REMEMBER_AFTER: u32 = 100;
/// Most a level from part of a song counts for, in blocks, so the rest of the song can correct it.
const SEED_MOST: u32 = 300;

pub fn gain_for(lufs: f64) -> f64 {
    (TARGET_LUFS - lufs).clamp(MIN_DB, MAX_DB)
}

pub struct Leveler {
    meter: EbuR128,
    limiter: Limiter,
    block: usize,
    pos: usize,
    /// The level from an earlier play.
    known: Option<SongLevel>,
    /// That level covers the song: the gain doesn't follow the measurement.
    fixed: bool,
    heard: u32,
    target_db: f64,
    gain_db: f64,
    from: f64,
    to: f64,
}

impl Leveler {
    /// Starts at `gain_db`. With `fixed` it stays at the gain for `known`; else it follows the average so far, `known` included.
    pub fn new(rate: u32, known: Option<SongLevel>, fixed: bool, gain_db: f64) -> Self {
        Self {
            // the histogram keeps memory flat on a station that plays for hours
            meter: EbuR128::new(2, rate, Mode::I | Mode::HISTOGRAM).expect("two channels at a real sample rate"),
            limiter: Limiter::new(rate),
            block: (rate as usize / 10).max(1),
            pos: 0,
            known,
            fixed,
            heard: 0,
            target_db: known.map_or(gain_db, |k| gain_for(k.lufs)),
            gain_db,
            from: 1.0,
            to: 1.0,
        }
    }

    pub fn gain_db(&self) -> f64 {
        self.gain_db
    }

    /// The song's level before any gain, once enough of it was heard.
    pub fn measured(&self) -> Option<SongLevel> {
        (self.heard >= REMEMBER_AFTER)
            .then(|| self.average())
            .flatten()
            .map(|lufs| SongLevel {
                lufs,
                seconds: self.heard / 10,
            })
    }

    fn average(&self) -> Option<f64> {
        self.meter.loudness_global().ok().filter(|l| *l > FLOOR_LUFS)
    }

    /// The average so far, with the level from an earlier play counted as sound already heard.
    fn average_with_known(&self) -> Option<f64> {
        let now = self.average()?;
        let Some(k) = self.known else { return Some(now) };
        let (seed, heard) = (f64::from((k.seconds * 10).min(SEED_MOST)), f64::from(self.heard));
        let energy = |lufs: f64| 10f64.powf(lufs / 10.0);
        Some(10.0 * ((seed * energy(k.lufs) + heard * energy(now)) / (seed + heard)).log10())
    }

    fn next_block(&mut self) {
        self.from = 10f64.powf(self.gain_db / 20.0);
        if self.meter.loudness_momentary().is_ok_and(|l| l > FLOOR_LUFS) {
            self.heard += 1;
        }
        if !self.fixed
            && self.heard >= AIM_AFTER
            && let Some(l) = self.average_with_known()
        {
            self.target_db = gain_for(l);
        }
        self.gain_db += (self.target_db - self.gain_db).clamp(-STEP_DB, STEP_DB);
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
    fn a_new_song_ends_up_near_minus_14_with_a_quiet_one_raised_6_db_at_most() {
        for (amp, want) in [(0.15f32, -14.0), (0.7, -14.0), (0.03, f64::NAN)] {
            let mut x = sine(1000.0, 20.0, 48_000, 2, amp);
            let before = measure_lufs(&x, 48_000);
            let want = if want.is_nan() { before + 6.0 } else { want };
            let mut l = Leveler::new(48_000, None, false, 0.0);
            l.process(&mut x);
            let lufs = measure_lufs(&x[48_000 * 2 * 12..], 48_000);
            assert!((lufs - want).abs() < 0.5, "amp {amp}: {lufs}, not {want}");
            assert!(x.iter().fold(0f32, |p, v| p.max(v.abs())) <= 0.892);
            let level = l.measured().expect("20 s were heard");
            assert!((level.lufs - before).abs() < 0.2, "{level:?}, not {before}");
        }
    }

    #[test]
    fn silence_is_left_alone_and_not_remembered() {
        let mut quiet = vec![0f32; 48_000 * 2 * 15];
        let mut l = Leveler::new(48_000, None, false, 0.0);
        l.process(&mut quiet);
        assert!(quiet.iter().all(|v| *v == 0.0));
        assert_eq!((l.gain_db(), l.measured()), (0.0, None));
    }

    #[test]
    fn a_known_song_keeps_one_gain_from_the_first_second_to_the_last() {
        let mut x = sine(1000.0, 15.0, 48_000, 2, 0.05);
        x.extend(sine(1000.0, 15.0, 48_000, 2, 0.5));
        let dry = x.clone();
        let known = SongLevel {
            lufs: -11.0,
            seconds: 30,
        };
        let gain = gain_for(known.lufs);
        Leveler::new(48_000, Some(known), true, gain).process(&mut x);
        let g = 10f64.powf(gain / 20.0) as f32;
        assert!(x.iter().zip(&dry).all(|(a, b)| (a - b * g).abs() < 1e-4));
    }

    #[test]
    fn a_level_from_a_quiet_start_is_corrected_when_the_loud_part_comes() {
        let known = SongLevel {
            lufs: -20.0,
            seconds: 22,
        };
        let mut x = sine(1000.0, 20.0, 48_000, 2, 0.1);
        x.extend(sine(1000.0, 100.0, 48_000, 2, 0.6));
        let mut l = Leveler::new(48_000, Some(known), false, gain_for(known.lufs));
        let (quiet, loud) = x.split_at_mut(48_000 * 2 * 20);
        l.process(quiet);
        assert!(l.gain_db() > 5.5, "{}", l.gain_db());
        l.process(loud);
        let want = gain_for(l.measured().unwrap().lufs);
        assert!((l.gain_db() - want).abs() < 1.5, "{}, not {want}", l.gain_db());
    }

    #[test]
    fn a_new_song_changes_at_most_3_db_a_second() {
        let mut l = Leveler::new(48_000, None, false, 0.0);
        let mut last = 0.0;
        for amp in [0.05f32, 0.9, 0.05] {
            for block in sine(1000.0, 6.0, 48_000, 2, amp).chunks_mut(4_800 * 2) {
                l.process(block);
                assert!((l.gain_db() - last).abs() <= STEP_DB + 1e-9);
                last = l.gain_db();
            }
        }
    }

    #[test]
    fn odd_sized_chunks_give_the_same_sound() {
        let whole = sine(440.0, 3.0, 48_000, 2, 0.1);
        let mut a = whole.clone();
        Leveler::new(48_000, None, false, 0.0).process(&mut a);
        let mut b = whole;
        let mut l = Leveler::new(48_000, None, false, 0.0);
        for c in b.chunks_mut(2 * 777) {
            l.process(c);
        }
        assert_eq!(a, b);
    }
}
