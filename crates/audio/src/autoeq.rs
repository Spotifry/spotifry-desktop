//! Fits a headphone's measured response onto the ten equalizer bands. Finding and reading the measurements is the sources' job.
//! Measurements are from the AutoEq project (MIT), see licenses/.

use crate::eq::{BandShape, EQ_BANDS, EQ_CENTERS_HZ, EQ_MAX_MB, EqDesign};

/// The name starts the saved equalizer name of a headphone correction, so the page can tell it from a preset or the user's own curve.
pub const AUTOEQ_PREFIX: &str = "AutoEq: ";

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum AutoEqError {
    #[error("{0}")]
    BadFile(String),
}

/// The ten band levels that bend a measurement toward its target, and how well they do. `peak_boost_db` is how much the sound is turned down so the boost can't clip.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoEqFit {
    pub levels_mb: [i32; EQ_BANDS],
    pub error_before_db: f64,
    pub error_after_db: f64,
    pub peak_boost_db: f64,
}

const FIT_FROM_HZ: f64 = 20.0;
const FIT_TO_HZ: f64 = 16_000.0;
/// Past this the measuring rig is as much of the reading as the headphone, so it counts half.
const RELIABLE_TO_HZ: f64 = 10_000.0;
/// More boost than this turns the whole song down too much, so the fit stops here; cuts can go further.
const MAX_BOOST_DB: f64 = 8.0;
const MAX_CUT_DB: f64 = EQ_MAX_MB as f64 / 100.0;
const FIT_ROUNDS: usize = 40;
const FIT_STEP: f64 = 0.5;

fn mean(v: &[f64], at: &[usize]) -> f64 {
    if at.is_empty() {
        0.0
    } else {
        at.iter().map(|&i| v[i]).sum::<f64>() / at.len() as f64
    }
}

fn rounded(x: &[f64; EQ_BANDS]) -> [i32; EQ_BANDS] {
    // halves go up, like the app this was ported from
    std::array::from_fn(|i| ((x[i] * 100.0 / 50.0 + 0.5).floor() as i32) * 50)
}

/// Fits the three equal-length curves (dB at `hz`) onto the ten bands, measuring the error on the real filters.
pub fn fit_autoeq(hz_all: &[f64], raw: &[f64], target: &[f64]) -> Result<AutoEqFit, AutoEqError> {
    let bad = || AutoEqError::BadFile("too few points to fit".into());
    if raw.len() != hz_all.len() || target.len() != hz_all.len() {
        return Err(bad());
    }
    let used: Vec<usize> = (0..hz_all.len())
        .filter(|&i| (FIT_FROM_HZ..=FIT_TO_HZ).contains(&hz_all[i]) && raw[i].is_finite() && target[i].is_finite())
        .collect();
    if used.len() < 20 {
        return Err(bad());
    }
    let hz: Vec<f64> = used.iter().map(|&i| hz_all[i]).collect();
    let weight: Vec<f64> = hz
        .iter()
        .map(|&h| if h <= RELIABLE_TO_HZ { 1.0 } else { 0.5 })
        .collect();
    let mids: Vec<usize> = (0..hz.len()).filter(|&i| (250.0..=2500.0).contains(&hz[i])).collect();
    let mut wanted: Vec<f64> = used.iter().map(|&i| target[i] - raw[i]).collect();
    let mid = mean(&wanted, &mids);
    wanted.iter_mut().for_each(|w| *w -= mid);

    // the weighted average of `v` within an octave of a band's centre, nearest counting most
    let around = |v: &[f64], band: usize| {
        let (mut sum, mut total) = (0.0, 0.0);
        for j in 0..hz.len() {
            let w = (1.0 - (hz[j] / EQ_CENTERS_HZ[band]).log2().abs()) * weight[j];
            if w > 0.0 {
                sum += w * v[j];
                total += w;
            }
        }
        if total > 0.0 { sum / total } else { 0.0 }
    };
    // what these levels leave of the wanted curve, mid level set aside
    let gap = |levels: &[i32; EQ_BANDS]| {
        let design = EqDesign::new(levels, 48_000, &BandShape::DEFAULT);
        let g: Vec<f64> = (0..hz.len()).map(|j| wanted[j] - design.response_db(hz[j])).collect();
        let m = mean(&g, &mids);
        g.into_iter().map(|v| v - m).collect::<Vec<f64>>()
    };
    let rms = |g: &[f64]| {
        let sum: f64 = (0..g.len()).map(|j| weight[j] * g[j] * g[j]).sum();
        (sum / weight.iter().sum::<f64>()).sqrt()
    };

    let mut x: [f64; EQ_BANDS] = std::array::from_fn(|b| around(&wanted, b).clamp(-MAX_CUT_DB, MAX_BOOST_DB));
    let mut best = rounded(&x);
    let mut g = gap(&best);
    let mut best_rms = rms(&g);
    let before = rms(&wanted);
    for _ in 0..FIT_ROUNDS {
        for (b, xb) in x.iter_mut().enumerate() {
            *xb = (*xb + FIT_STEP * around(&g, b)).clamp(-MAX_CUT_DB, MAX_BOOST_DB);
        }
        let levels = rounded(&x);
        g = gap(&levels);
        let r = rms(&g);
        if r < best_rms {
            best = levels;
            best_rms = r;
        }
    }
    let preamp = EqDesign::new(&best, 48_000, &BandShape::DEFAULT).preamp;
    Ok(AutoEqFit {
        levels_mb: best,
        error_before_db: before,
        error_after_db: best_rms,
        peak_boost_db: -20.0 * preamp.log10(),
    })
}

/// What the page says after a fit.
pub fn result_text(f: &AutoEqFit) -> String {
    let mut s = format!(
        "Done. Typical gap to the target: {:.1} dB before, {:.1} dB now. Ten bands can't follow narrow dips.",
        f.error_before_db, f.error_after_db
    );
    if f.peak_boost_db >= 1.0 {
        s += &format!(
            " The sound is turned down by {:.1} dB overall so the boost can't clip, so it will play quieter.",
            f.peak_boost_db
        );
    }
    s
}

pub fn bad_file_text(name: &str) -> String {
    format!("The measurement for {name} isn't available or can't be read. Try another result.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(csv: &str) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
        let mut lines = csv.lines().filter(|l| !l.trim().is_empty());
        let head: Vec<String> = lines
            .next()
            .unwrap()
            .split(',')
            .map(|h| h.trim().to_lowercase())
            .collect();
        let pos = |n: &str| head.iter().position(|h| h == n).unwrap();
        let (f, r, t) = (pos("frequency"), pos("raw"), pos("target"));
        let (mut hz, mut raw, mut target) = (vec![], vec![], vec![]);
        for l in lines {
            let c: Vec<&str> = l.split(',').collect();
            hz.push(c[f].parse().unwrap());
            raw.push(c[r].parse().unwrap());
            target.push(c[t].parse().unwrap());
        }
        (hz, raw, target)
    }

    #[test]
    fn the_fit_brings_the_hd600_closer() {
        let (hz, raw, target) = columns(include_str!("../tests/fixtures/autoeq/hd600.csv"));
        let f = fit_autoeq(&hz, &raw, &target).unwrap();
        assert!(f.error_after_db < f.error_before_db);
        assert!(f.levels_mb.iter().all(|l| l % 50 == 0 && (-1200..=800).contains(l)));
        assert!(result_text(&f).starts_with("Done. Typical gap to the target: "));
    }

    #[test]
    fn too_few_points_or_uneven_columns_are_a_bad_file() {
        assert!(
            matches!(fit_autoeq(&[100.0; 5], &[0.0; 5], &[0.0; 5]), Err(AutoEqError::BadFile(m)) if m == "too few points to fit")
        );
        assert!(matches!(
            fit_autoeq(&[100.0; 30], &[0.0; 29], &[0.0; 30]),
            Err(AutoEqError::BadFile(_))
        ));
        assert_eq!(
            bad_file_text("HD 600"),
            "The measurement for HD 600 isn't available or can't be read. Try another result."
        );
    }
}
