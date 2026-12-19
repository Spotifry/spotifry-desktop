// The onset measure, tempo search and the idea of a grid fitted over nearby beats are adapted from Mochy Desktop (GPL-3.0), see licenses/Mochy-Desktop-NOTICE.txt.

//! Tempo and beats of a stretch of song, and how one song joins the next. Pure maths, no decoding.

use std::f32::consts::PI;

use crate::dsp::spectrum::fft;

pub const ANALYSIS_RATE: u32 = 22_050;
const FRAME: usize = 1_024;
const HOP: usize = 256;
const FPS: f32 = ANALYSIS_RATE as f32 / HOP as f32;
/// Below this a grid isn't trusted: noise and music without a pulse sit near 0.
const SURE: f32 = 0.35;
/// The last stretch of sound whose level says how the song ends.
const END_WINDOW_MS: usize = 4_000;
/// A hit shows most strongly about 3/4 along the window, not at its centre.
const ONSET_LAG: f64 = 0.27;

/// The beats of a stretch of song: beat n falls at `first_beat_ms + n * period_ms`. `sound_from_ms` and `sound_to_ms`
/// are where sound starts and stops in that stretch, so a silent tail isn't counted as music.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeatGrid {
    pub first_beat_ms: f64,
    pub period_ms: f64,
    pub confidence: f32,
    pub sound_from_ms: i64,
    pub sound_to_ms: i64,
    pub whole: bool,
    /// How loud the last seconds of sound are against the rest of the stretch: near 1 for a song that ends loud, near 0 for one fading out.
    pub end_level: f32,
}

impl BeatGrid {
    pub fn bpm(&self) -> f64 {
        60_000.0 / self.period_ms
    }
    pub fn is_sure(&self) -> bool {
        self.confidence >= SURE
    }
    pub fn beat_at_or_after(&self, ms: f64) -> f64 {
        self.first_beat_ms + ((ms - self.first_beat_ms) / self.period_ms).ceil() * self.period_ms
    }
    pub fn beat_at_or_before(&self, ms: f64) -> f64 {
        self.first_beat_ms + ((ms - self.first_beat_ms) / self.period_ms).floor() * self.period_ms
    }
    /// The same beats counted from somewhere else, such as a trim's start.
    pub fn shifted(&self, by_ms: i64) -> BeatGrid {
        BeatGrid {
            first_beat_ms: self.first_beat_ms + by_ms as f64,
            sound_from_ms: self.sound_from_ms + by_ms,
            sound_to_ms: self.sound_to_ms + by_ms,
            ..*self
        }
    }
}

/// Finds tempo and beats in `mono` (at `ANALYSIS_RATE`) that starts at `start_ms` of the song. None when the stretch is
/// too short or silent. Tempos are folded to 78-168 BPM, so a 70 BPM song reads as 140 with its hits on every other beat.
pub fn analyse_beats(mono: &[f32], start_ms: i64) -> Option<BeatGrid> {
    let frames = mono.len().checked_sub(FRAME)? / HOP;
    if (frames as f32) < FPS * 8.0 {
        return None;
    }
    let (flux, rms) = measure(mono, frames);
    let loudest = rms.iter().copied().fold(0.0f32, f32::max);
    if loudest < 1e-3 {
        return None;
    }
    let onset = onsets(&flux);
    let (lag, sureness) = tempo_lag(&onset)?;
    let mut period = lag;
    while FPS as f64 * 60.0 / period < 78.0 {
        period /= 2.0;
    }
    while FPS as f64 * 60.0 / period > 168.0 {
        period *= 2.0;
    }
    let (first, fitted, steadiness) = fit(&onset, period);
    let ms = |f: f64| {
        (f * HOP as f64 + FRAME as f64 * 0.5 + FRAME as f64 * ONSET_LAG) * 1_000.0 / ANALYSIS_RATE as f64
            + start_ms as f64
    };
    let quiet = loudest * 0.0056;
    let from = rms.iter().position(|&v| v > quiet)?;
    let to = rms.iter().rposition(|&v| v > quiet)?;
    let end_frames = END_WINDOW_MS * ANALYSIS_RATE as usize / 1_000 / HOP;
    let (mut body, mut end) = (0.0f64, 0.0f64);
    for (i, &v) in rms.iter().enumerate().take(to + 1).skip(from) {
        body += v as f64;
        if i + end_frames > to {
            end += v as f64;
        }
    }
    let n = (to - from + 1) as f64;
    let end_level = (end / end_frames.min(to - from + 1) as f64 / (body / n)) as f32;
    Some(BeatGrid {
        first_beat_ms: ms(first),
        period_ms: fitted * HOP as f64 * 1_000.0 / ANALYSIS_RATE as f64,
        confidence: sureness * steadiness,
        sound_from_ms: ms(from as f64) as i64,
        sound_to_ms: ms(to as f64 + 1.0) as i64,
        whole: true,
        end_level,
    })
}

fn measure(mono: &[f32], frames: usize) -> (Vec<f32>, Vec<f32>) {
    let window: Vec<f32> = (0..FRAME)
        .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / (FRAME - 1) as f32).cos())
        .collect();
    let (mut re, mut im) = (vec![0f32; FRAME], vec![0f32; FRAME]);
    let mut last = vec![0f32; FRAME / 2 + 1];
    let (mut flux, mut rms) = (vec![0f32; frames], vec![0f32; frames]);
    for f in 0..frames {
        let mut energy = 0.0f64;
        for i in 0..FRAME {
            let x = mono[f * HOP + i];
            energy += (x * x) as f64;
            re[i] = x * window[i];
            im[i] = 0.0;
        }
        rms[f] = (energy / FRAME as f64).sqrt() as f32;
        fft(&mut re, &mut im);
        let mut rise = 0f32;
        for b in 1..=FRAME / 2 {
            // compressed, so a quiet hi-hat still counts next to a loud pad
            let v = (1.0 + 1_000.0 * (re[b] * re[b] + im[b] * im[b]).sqrt()).ln();
            if v > last[b] {
                rise += (v - last[b]) * band_weight(b);
            }
            last[b] = v;
        }
        flux[f] = rise;
    }
    // the first frame rises from nothing: not a hit
    flux[0] = 0.0;
    (flux, rms)
}

/// Kick and bass count most, hi-hats least.
fn band_weight(bin: usize) -> f32 {
    let hz = bin as f32 * ANALYSIS_RATE as f32 / FRAME as f32;
    if hz < 160.0 {
        1.0 / 8.0
    } else if hz < 600.0 {
        0.8 / 22.0
    } else if hz < 3_000.0 {
        0.55 / 112.0
    } else {
        0.2 / 370.0
    }
}

/// Rises with their local average taken away, so only the jumps remain; 0..1.
fn onsets(flux: &[f32]) -> Vec<f32> {
    let half = (FPS / 2.0).round() as usize;
    let mut sum = vec![0f64; flux.len() + 1];
    for i in 0..flux.len() {
        sum[i + 1] = sum[i] + flux[i] as f64;
    }
    let mut out: Vec<f32> = (0..flux.len())
        .map(|i| {
            let a = i.saturating_sub(half);
            let b = (i + half).min(flux.len());
            (flux[i] - ((sum[b] - sum[a]) / (b - a) as f64) as f32).max(0.0)
        })
        .collect();
    let peak = out.iter().copied().fold(0.0f32, f32::max);
    if peak > 0.0 {
        out.iter_mut().for_each(|v| *v /= peak);
    }
    out
}

/// Beat length in frames from how the onsets repeat, leaning toward tempos around 120, with how clearly it stands out, 0..1.
fn tempo_lag(onset: &[f32]) -> Option<(f64, f32)> {
    let min_lag = (FPS * 60.0 / 200.0).round() as usize;
    let max_lag = ((FPS * 60.0 / 60.0).round() as usize).min(onset.len() / 3);
    if max_lag <= min_lag + 2 {
        return None;
    }
    let mut acf = vec![0f32; max_lag + 2];
    for (lag, slot) in acf.iter_mut().enumerate().skip(min_lag) {
        let s: f64 = (0..onset.len() - lag).map(|i| (onset[i] * onset[i + lag]) as f64).sum();
        *slot = (s / (onset.len() - lag) as f64) as f32;
    }
    let (mut best, mut best_score, mut total) = (0usize, 0f32, 0f32);
    for (lag, &a) in acf.iter().enumerate().take(max_lag + 1).skip(min_lag) {
        let octaves = (FPS * 60.0 / lag as f32 / 120.0).ln() / 2f32.ln() / 0.9;
        let score = a * (-0.5 * octaves * octaves).exp();
        total += a;
        if score > best_score {
            best_score = score;
            best = lag;
        }
    }
    if best == 0 {
        return None;
    }
    let mean = total / (max_lag - min_lag + 1) as f32;
    if mean <= 0.0 {
        return None;
    }
    let lag = best as f64 + peak_shift(acf[best - 1], acf[best], acf[best + 1]);
    Some((lag, ((acf[best] / mean - 1.2) / 2.5).clamp(0.0, 1.0)))
}

fn peak_shift(a: f32, b: f32, c: f32) -> f64 {
    let curve = a - 2.0 * b + c;
    if curve < 0.0 {
        (0.5 * (a - c) as f64 / curve as f64).clamp(-0.5, 0.5)
    } else {
        0.0
    }
}

/// Where the beats fall: the phase that lands on the most onsets, then a straight line through the onsets near each beat,
/// which is far steadier than any one of them. Returns the first beat, the beat length (both in frames) and how well the
/// song keeps to that line, 0..1: a band speeding up scores low.
fn fit(onset: &[f32], period0: f64) -> (f64, f64, f32) {
    let len = onset.len();
    let (mut phase, mut best_sum) = (0.0f64, -1f32);
    for p in 0..(period0.round() as usize).max(1) {
        let (mut s, mut t) = (0f32, p as f64);
        while t < len as f64 {
            s += onset[(t.round() as usize).min(len - 1)];
            t += period0;
        }
        if s > best_sum {
            best_sum = s;
            phase = p as f64;
        }
    }
    let (mut period, mut steady) = (period0, 0f32);
    for _ in 0..3 {
        let (mut xs, mut ys) = (Vec::<f64>::new(), Vec::<f64>::new());
        let reach = (period * 0.12).max(2.0);
        let mut k = 0usize;
        while phase + k as f64 * period < len as f64 {
            let at = phase + k as f64 * period;
            let from = ((at - reach).round().max(1.0)) as usize;
            let to = ((at + reach).round().min(len as f64 - 2.0)).max(0.0) as usize;
            let mut top: Option<usize> = None;
            for i in from..=to {
                if onset[i] > 0.2 && top.is_none_or(|t| onset[i] > onset[t]) {
                    top = Some(i);
                }
            }
            if let Some(t) = top {
                xs.push(k as f64);
                ys.push(t as f64 + peak_shift(onset[t - 1], onset[t], onset[t + 1]));
            }
            k += 1;
        }
        if xs.len() < 8 {
            return (phase, period, 0.0);
        }
        let n = xs.len() as f64;
        let (mx, my) = (xs.iter().sum::<f64>() / n, ys.iter().sum::<f64>() / n);
        let (mut sxx, mut sxy) = (0.0, 0.0);
        for i in 0..xs.len() {
            sxx += (xs[i] - mx) * (xs[i] - mx);
            sxy += (xs[i] - mx) * (ys[i] - my);
        }
        let slope = sxy / sxx;
        // the line only corrects small errors: a big change means it locked onto something else
        if (slope - period0).abs() > period0 * 0.03 {
            return (phase, period, 0.0);
        }
        period = slope;
        phase = my - slope * mx;
        let miss: f64 = (0..xs.len())
            .map(|i| {
                let e = ys[i] - (phase + xs[i] * period);
                e * e
            })
            .sum();
        steady = (1.0 - (miss / n).sqrt() / (period * 0.08)).clamp(0.0, 1.0) as f32;
    }
    (phase, period, steady)
}

/// How one song runs into the next, in each song's own playing time. `start_ms` of the old one meets `cue_ms` of the new one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JoinPlan {
    pub start_ms: i64,
    pub length_ms: i64,
    pub cue_ms: i64,
    pub on_beat: bool,
    pub lead_ms: i64,
    /// How much louder (+) or quieter (-) the new song is than the old one, as heard: evened out during the overlap.
    pub match_db: f32,
}

/// How far the two songs' beats may slip apart by the edges of the overlap, since nothing is stretched.
const MAX_SLIP_MS: f64 = 70.0;
const BEAT_JOIN_MIN_MS: i64 = 6_000;
const BEAT_JOIN_MAX_MS: i64 = 16_000;
const QUIET_END: f32 = 0.15;
const LOUD_END: f32 = 0.5;
const SHORT_FADE_MS: i64 = 2_000;

/// Picks the join, with `out` and `inn` in playing time. The middle of a beat join falls on a beat of both songs, which
/// ends up a whole number of bars from either edge. When unsure, the plain overlap of `fade_ms`; with no fade set, None:
/// the song just runs on as it does without this. `inn` None means the next song isn't ready, also None.
pub fn plan_join(
    out: Option<&BeatGrid>,
    inn: Option<&BeatGrid>,
    out_ms: i64,
    in_ms: i64,
    fade_ms: i64,
    lead_ms: i64,
) -> Option<JoinPlan> {
    let inn = inn?;
    let end = out.map_or(out_ms, |o| out_ms.min(o.sound_to_ms));
    // an old song that already ends quietly needs no long overlap, and no beats to line up
    let fade = fade_for(out, fade_ms);
    if let Some(o) = out
        && fade == fade_ms
        && o.is_sure()
        && inn.is_sure()
        && let Some(p) = beat_join(o, inn, end, in_ms, fade_ms, lead_ms)
    {
        return Some(p);
    }
    plain_join(end, out_ms, in_ms, fade, inn.sound_from_ms)
}

/// `fade_ms` for a song that ends loud, shrinking to a quarter (at least 2 s) as its last seconds get quiet.
pub fn fade_for(out: Option<&BeatGrid>, fade_ms: i64) -> i64 {
    let Some(o) = out else { return fade_ms };
    if fade_ms <= 0 || o.end_level >= LOUD_END {
        return fade_ms;
    }
    let loud = ((o.end_level - QUIET_END) / (LOUD_END - QUIET_END)).clamp(0.0, 1.0);
    ((fade_ms as f32 * (0.25 + 0.75 * loud)) as i64)
        .max(SHORT_FADE_MS)
        .min(fade_ms)
}

/// The overlap with no beats to go by, ending at `end` of the old song. None with no fade set or songs too short for it.
pub fn plain_join(end: i64, out_ms: i64, in_ms: i64, fade_ms: i64, sound_from_ms: i64) -> Option<JoinPlan> {
    if fade_ms <= 0 || end - fade_ms < 0 || out_ms < 2 * fade_ms || (1..2 * fade_ms).contains(&in_ms) {
        return None;
    }
    Some(JoinPlan {
        start_ms: end - fade_ms,
        length_ms: fade_ms,
        cue_ms: if sound_from_ms <= 10_000 { sound_from_ms } else { 0 },
        on_beat: false,
        lead_ms: 0,
        match_db: 0.0,
    })
}

fn beat_join(out: &BeatGrid, inn: &BeatGrid, end: i64, in_ms: i64, fade_ms: i64, lead_ms: i64) -> Option<JoinPlan> {
    // the next song's beat as counted against this one: the same, or half or double time
    let in_beat = [1.0, 2.0, 0.5]
        .iter()
        .map(|d| inn.period_ms / d)
        .find(|b| (b / out.period_ms - 1.0).abs() <= 0.04)?;
    let slip = (in_beat - out.period_ms).abs();
    let wanted = fade_ms.clamp(BEAT_JOIN_MIN_MS, BEAT_JOIN_MAX_MS);
    let mut bars = ((wanted as f64 / (out.period_ms * 4.0)).round() as i64).max(1);
    // nothing is stretched, so tempos a little apart only get a short overlap; a time-stretch would allow long ones
    while bars > 0 && slip * bars as f64 * 2.0 > MAX_SLIP_MS {
        bars -= 1;
    }
    if bars == 0 {
        return None;
    }
    let length = bars as f64 * 4.0 * out.period_ms;
    if length < wanted as f64 / 2.0 {
        return None;
    }
    let start = out.beat_at_or_before(end as f64 - length);
    if start < out.first_beat_ms {
        return None;
    }
    // the two run on the same clock, so with tempos apart they only meet once: this puts that at the middle
    let shift = bars as f64 * 2.0 * (in_beat - out.period_ms);
    let cue = inn.beat_at_or_after(lead_ms.max(inn.sound_from_ms) as f64 + shift.abs()) + shift;
    if (1..(cue + 2.0 * length) as i64).contains(&in_ms) {
        return None;
    }
    Some(JoinPlan {
        start_ms: start.round() as i64,
        length_ms: length.round() as i64,
        cue_ms: cue.round() as i64,
        on_beat: true,
        lead_ms,
        match_db: 0.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Short 90 Hz thumps at `bpm` at the analysis rate, the first `first_ms` in.
    fn clicks(bpm: f64, secs: usize, first_ms: f64) -> Vec<f32> {
        let rate = ANALYSIS_RATE as usize;
        let mut out = vec![0f32; rate * secs];
        let (mut n, mut t) = (0.0, first_ms);
        while t < secs as f64 * 1000.0 {
            let at = (t * rate as f64 / 1000.0) as usize;
            for i in 0..1_500 {
                if at + i < out.len() {
                    out[at + i] += (0.8
                        * (-(i as f64) / 300.0).exp()
                        * (2.0 * std::f64::consts::PI * 90.0 * i as f64 / rate as f64).sin())
                        as f32;
                }
            }
            n += 1.0;
            t = first_ms + n * 60_000.0 / bpm;
        }
        out
    }

    fn grid() -> BeatGrid {
        BeatGrid {
            first_beat_ms: 0.0,
            period_ms: 500.0,
            confidence: 0.9,
            sound_from_ms: 0,
            sound_to_ms: 20_000,
            whole: true,
            end_level: 1.0,
        }
    }

    #[test]
    fn clicks_at_120_are_found() {
        let r = ANALYSIS_RATE as usize;
        let mono = clicks(120.0, 20, 130.0);
        let g = analyse_beats(&mono[2 * r..18 * r], 2_000).unwrap();
        assert!((g.bpm() - 120.0).abs() < 1.0, "bpm {}", g.bpm());
        assert!(g.is_sure() && g.whole);
        let miss = ((g.first_beat_ms - 130.0) % 500.0 + 500.0) % 500.0;
        assert!(miss < 30.0 || miss > 470.0, "miss {miss}");
    }

    #[test]
    fn silence_or_too_short_is_no_grid() {
        assert!(analyse_beats(&vec![0.0; 22_050 * 20], 0).is_none());
        assert!(analyse_beats(&vec![0.1; 22_050 * 2], 0).is_none());
    }

    #[test]
    fn plain_joins() {
        assert_eq!(
            plain_join(8000, 8000, 8000, 2000, 0),
            Some(JoinPlan {
                start_ms: 6000,
                length_ms: 2000,
                cue_ms: 0,
                on_beat: false,
                lead_ms: 0,
                match_db: 0.0
            })
        );
        assert_eq!(plain_join(8000, 8000, 8000, 0, 0), None);
        assert_eq!(plain_join(3000, 3000, 8000, 2000, 0), None);
        assert_eq!(plain_join(8000, 8000, 3000, 2000, 0), None);
        assert_eq!(plain_join(8000, 8000, 8000, 2000, 12_000).unwrap().cue_ms, 0);
    }

    #[test]
    fn a_quiet_ending_shortens_the_fade() {
        let g = |e| BeatGrid { end_level: e, ..grid() };
        assert_eq!(fade_for(Some(&g(0.6)), 8000), 8000);
        assert_eq!(fade_for(Some(&g(0.15)), 8000), 2000);
        assert_eq!(fade_for(None, 8000), 8000);
    }

    #[test]
    fn same_tempo_joins_over_whole_bars() {
        let out = grid();
        let inn = BeatGrid {
            first_beat_ms: 130.0,
            ..out
        };
        let p = plan_join(Some(&out), Some(&inn), 20_000, 20_000, 2_000, 2_500).unwrap();
        assert!(p.on_beat);
        assert_eq!(p.length_ms, 6_000);
        assert_eq!(p.start_ms, 14_000);
        assert_eq!((p.cue_ms - 130) % 500, 0);
    }

    #[test]
    fn shifting_moves_the_beats() {
        let g = grid().shifted(250);
        assert_eq!((g.first_beat_ms, g.sound_to_ms), (250.0, 20_250));
        assert_eq!(g.beat_at_or_after(251.0), 750.0);
    }
}
