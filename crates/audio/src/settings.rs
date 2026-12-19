use crate::autoeq::AUTOEQ_PREFIX;
use crate::dsp::{FineTuneSetting, SpatialSetting};
use crate::eq::{BandShape, eq_from_old_bands, eq_presets};
use crate::output::SoundOutput;
use crate::source::Prefs;
use crate::transition::TransitionStyle;

pub mod keys {
    pub const SAME_LOUDNESS: &str = "same_loudness";
    pub const SKIP_SILENCE: &str = "skip_silence";
    pub const SILENCE_DB: &str = "silence_db";
    pub const SILENCE_CUT: &str = "silence_cut";
    pub const SMART_TRIM: &str = "smart_trim";
    pub const SPEED: &str = "speed";
    pub const PITCH: &str = "pitch";
    pub const FADE_SECONDS: &str = "fade_seconds";
    pub const TRANSITION: &str = "transition";
    pub const MONO: &str = "mono";
    pub const SPATIAL_ON: &str = "spatial_on";
    pub const SPATIAL_HZ: &str = "spatial_hz";
    pub const SPATIAL_DB: &str = "spatial_db";
    pub const SPATIAL_AMOUNT: &str = "spatial_amount";
    pub const TUNE_BALANCE: &str = "tune_balance";
    pub const TUNE_WIDTH: &str = "tune_width";
    pub const TUNE_GAIN: &str = "tune_gain";
    pub const TUNE_LIMITER: &str = "tune_limiter";
    pub const TUNE_HIGH_PASS: &str = "tune_high_pass";
    pub const TUNE_LOW_PASS: &str = "tune_low_pass";
    pub const TUNE_NIGHT: &str = "tune_night";
    pub const EQ_ON: &str = "eq_on";
    pub const EQ_PRESET: &str = "eq_preset";
    pub const EQ_LEVELS: &str = "eq_levels";
    pub const EQ_BANDS: &str = "eq_bands";
    pub const EQ_SHAPE: &str = "eq_shape";
    pub const EQ_BASE: &str = "eq_base";
    pub const EQ_BEFORE: &str = "eq_before";
    pub const SOUND_PER_DEVICE: &str = "sound_per_device";
    pub const SOUND_SET: &str = "sound_set";
    /// What each device set keeps, in the order the phone app lists them.
    pub const SOUND_KEYS: [&str; 20] = [
        EQ_ON,
        EQ_PRESET,
        EQ_BANDS,
        EQ_LEVELS,
        EQ_SHAPE,
        EQ_BASE,
        EQ_BEFORE,
        SAME_LOUDNESS,
        MONO,
        SPATIAL_ON,
        SPATIAL_HZ,
        SPATIAL_DB,
        SPATIAL_AMOUNT,
        TUNE_BALANCE,
        TUNE_WIDTH,
        TUNE_GAIN,
        TUNE_LIMITER,
        TUNE_HIGH_PASS,
        TUNE_LOW_PASS,
        TUNE_NIGHT,
    ];
    pub const HEADPHONES_PREFIX: &str = "set_headphones_";
    pub const SPEAKER_PREFIX: &str = "set_speaker_";
}
use keys::*;

/// Speed that is finite and between a quarter and four times.
pub fn safe_speed(x: f32) -> f32 {
    if x.is_finite() { x.clamp(0.25, 4.0) } else { 1.0 }
}

fn prefix(set: SoundSet) -> &'static str {
    match set {
        SoundSet::Headphones => HEADPHONES_PREFIX,
        SoundSet::Speaker => SPEAKER_PREFIX,
    }
}

fn numbers(p: &dyn Prefs, key: &str) -> Vec<i32> {
    p.get_string(key)
        .unwrap_or_default()
        .split(',')
        .filter_map(|v| v.trim().parse().ok())
        .collect()
}

fn keep(p: &mut dyn Prefs, set: SoundSet) {
    for k in SOUND_KEYS {
        p.copy_key(k, &format!("{}{k}", prefix(set)));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundSet {
    Headphones,
    Speaker,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SoundSettings {
    pub eq_on: bool,
    pub eq_preset: Option<String>,
    pub eq_levels_mb: [i32; 10],
    pub eq_shape: BandShape,
    pub eq_base: Option<String>,
    pub same_loudness: bool,
    pub skip_silence: bool,
    pub silence_db: i32,
    pub silence_cut: i32,
    pub smart_trim: bool,
    pub speed: f32,
    pub pitch: i32,
    pub fade_seconds: u32,
    pub transition: TransitionStyle,
    pub mono: bool,
    pub spatial_on: bool,
    pub spatial: SpatialSetting,
    pub tune: FineTuneSetting,
    pub per_device: bool,
    pub sound_set: SoundSet,
    pub compare: bool,
}

impl SoundSettings {
    pub fn read(p: &dyn Prefs) -> Self {
        // until the ten bands are set, what the phone's own equalizer left behind counts, converted
        let old = !p.contains(EQ_BANDS);
        let presets = eq_presets();
        let preset = p
            .get_string(EQ_PRESET)
            .filter(|n| !old || presets.iter().any(|(m, _)| m == n));
        let eq_levels_mb = if old {
            eq_from_old_bands(&numbers(p, EQ_LEVELS))
        } else {
            let l = numbers(p, EQ_BANDS);
            <[i32; 10]>::try_from(l).unwrap_or([0; 10])
        };
        let i = |k, d| p.get_int(k).unwrap_or(d);
        let b = |k, d| p.get_bool(k).unwrap_or(d);
        Self {
            eq_on: b(EQ_ON, false),
            eq_base: p.get_string(EQ_BASE).or_else(|| preset.clone()),
            eq_preset: preset,
            eq_levels_mb,
            eq_shape: BandShape::decode(p.get_string(EQ_SHAPE).as_deref()),
            same_loudness: b(SAME_LOUDNESS, true),
            skip_silence: b(SKIP_SILENCE, false),
            silence_db: i(SILENCE_DB, -50),
            silence_cut: i(SILENCE_CUT, 80),
            smart_trim: b(SMART_TRIM, true),
            speed: safe_speed(p.get_float(SPEED).unwrap_or(1.0)),
            pitch: i(PITCH, 0).clamp(-6, 6),
            fade_seconds: i(FADE_SECONDS, 0).max(0) as u32,
            transition: TransitionStyle::of(i(TRANSITION, 0)),
            mono: b(MONO, false),
            spatial_on: b(SPATIAL_ON, false),
            spatial: SpatialSetting {
                shadow_hz: i(SPATIAL_HZ, 700),
                cross_db: i(SPATIAL_DB, 6),
                amount: i(SPATIAL_AMOUNT, 100),
            },
            tune: FineTuneSetting {
                balance: i(TUNE_BALANCE, 0),
                width: i(TUNE_WIDTH, 100),
                gain_db: i(TUNE_GAIN, 0),
                limiter: b(TUNE_LIMITER, false),
                high_pass_hz: i(TUNE_HIGH_PASS, 0),
                low_pass_hz: i(TUNE_LOW_PASS, 0),
                night: i(TUNE_NIGHT, 0),
            },
            per_device: b(SOUND_PER_DEVICE, false),
            sound_set: if p.get_string(SOUND_SET).as_deref() == Some("speaker") {
                SoundSet::Speaker
            } else {
                SoundSet::Headphones
            },
            compare: false,
        }
    }

    /// Saves everything but `compare`, which starts off each launch, and the phone's old bars, which are only read.
    pub fn write(&self, p: &mut dyn Prefs) {
        p.put_bool(EQ_ON, self.eq_on);
        p.put_string(EQ_PRESET, self.eq_preset.as_deref());
        let bands: Vec<String> = self.eq_levels_mb.iter().map(i32::to_string).collect();
        p.put_string(EQ_BANDS, Some(&bands.join(",")));
        p.put_string(
            EQ_SHAPE,
            (!self.eq_shape.is_default()).then(|| self.eq_shape.encode()).as_deref(),
        );
        p.put_string(EQ_BASE, self.eq_base.as_deref());
        p.put_bool(SAME_LOUDNESS, self.same_loudness);
        p.put_bool(SKIP_SILENCE, self.skip_silence);
        p.put_int(SILENCE_DB, self.silence_db);
        p.put_int(SILENCE_CUT, self.silence_cut);
        p.put_bool(SMART_TRIM, self.smart_trim);
        p.put_float(SPEED, safe_speed(self.speed));
        p.put_int(PITCH, self.pitch.clamp(-6, 6));
        p.put_int(FADE_SECONDS, self.fade_seconds as i32);
        p.put_int(TRANSITION, self.transition as i32);
        p.put_bool(MONO, self.mono);
        p.put_bool(SPATIAL_ON, self.spatial_on);
        p.put_int(SPATIAL_HZ, self.spatial.shadow_hz);
        p.put_int(SPATIAL_DB, self.spatial.cross_db);
        p.put_int(SPATIAL_AMOUNT, self.spatial.amount);
        p.put_int(TUNE_BALANCE, self.tune.balance);
        p.put_int(TUNE_WIDTH, self.tune.width);
        p.put_int(TUNE_GAIN, self.tune.gain_db);
        p.put_bool(TUNE_LIMITER, self.tune.limiter);
        p.put_int(TUNE_HIGH_PASS, self.tune.high_pass_hz);
        p.put_int(TUNE_LOW_PASS, self.tune.low_pass_hz);
        p.put_int(TUNE_NIGHT, self.tune.night);
        p.put_bool(SOUND_PER_DEVICE, self.per_device);
        p.put_string(
            SOUND_SET,
            Some(if self.sound_set == SoundSet::Speaker {
                "speaker"
            } else {
                "headphones"
            }),
        );
        p.save();
    }
}

/// Turning it on gives both sets the sound in use now, so nothing changes until one of them is changed.
pub fn set_per_device(p: &mut dyn Prefs, on: bool, now: SoundSet, current: &SoundSettings) -> SoundSettings {
    current.write(p);
    if on {
        keep(p, SoundSet::Headphones);
        keep(p, SoundSet::Speaker);
        p.put_string(
            SOUND_SET,
            Some(if now == SoundSet::Speaker {
                "speaker"
            } else {
                "headphones"
            }),
        );
    }
    p.put_bool(SOUND_PER_DEVICE, on);
    p.save();
    SoundSettings::read(p)
}

/// The sound went to `set`: the sound in use is kept for the old set and the new set's comes back.
pub fn use_sound_set(p: &mut dyn Prefs, set: SoundSet) -> SoundSettings {
    let now = SoundSettings::read(p);
    if !now.per_device || now.sound_set == set {
        return now;
    }
    now.write(p);
    keep(p, now.sound_set);
    for k in SOUND_KEYS {
        p.copy_key(&format!("{}{k}", prefix(set)), k);
    }
    p.put_string(
        SOUND_SET,
        Some(if set == SoundSet::Speaker {
            "speaker"
        } else {
            "headphones"
        }),
    );
    p.save();
    SoundSettings::read(p)
}

/// Which set the sound should use now, or None to leave it. In Discord the listeners hear the speakers' set.
pub fn sound_set_for(output: Option<&SoundOutput>, per_device: bool, in_discord: bool) -> Option<SoundSet> {
    if !per_device {
        return None;
    }
    if in_discord {
        return Some(SoundSet::Speaker);
    }
    output.map(|o| {
        if o.headphones {
            SoundSet::Headphones
        } else {
            SoundSet::Speaker
        }
    })
}

/// Keeps the name, the levels, whether the equalizer is on, and the band shape.
pub fn save_eq_before(p: &mut dyn Prefs, s: &SoundSettings) {
    let levels: Vec<String> = s.eq_levels_mb.iter().map(i32::to_string).collect();
    let text = format!(
        "{}\n{}\n{}\n{}",
        s.eq_preset.as_deref().unwrap_or(""),
        levels.join(","),
        s.eq_on,
        s.eq_shape.encode()
    );
    p.put_string(EQ_BEFORE, Some(&text));
    p.save();
}

/// Puts back what `save_eq_before` kept, or a flat curve (on or off as it is) when nothing usable is kept.
pub fn restore_eq_before(p: &mut dyn Prefs, s: &SoundSettings) -> SoundSettings {
    let kept = p.get_string(EQ_BEFORE).and_then(|t| {
        let lines: Vec<&str> = t.split('\n').collect();
        if lines.len() != 3 && lines.len() != 4 {
            return None;
        }
        let levels: Vec<i32> = lines[1].split(',').filter_map(|v| v.parse().ok()).collect();
        let levels = <[i32; 10]>::try_from(levels).ok()?;
        let on = lines[2].parse::<bool>().ok()?;
        let name = (!lines[0].is_empty()).then(|| lines[0].to_string());
        Some((name, levels, on, BandShape::decode(lines.get(3).copied())))
    });
    let mut out = s.clone();
    match kept {
        None => {
            out.eq_preset = Some("Flat".into());
            out.eq_base = out.eq_preset.clone();
            out.eq_levels_mb = [0; 10];
            out.eq_shape = BandShape::DEFAULT;
        }
        Some((name, levels, on, shape)) => {
            // a named sound puts the bands back at the default spacing unless a shape was kept
            if name.is_some() {
                out.eq_base = name.clone();
            }
            out.eq_preset = name;
            out.eq_levels_mb = levels;
            out.eq_shape = shape;
            out.eq_on = on;
        }
    }
    out.write(p);
    p.remove(EQ_BEFORE);
    p.save();
    out
}

/// A headphone correction found while the equalizer looked like `seen` (preset, levels, on). If anything changed since, it is
/// stale and nothing is applied. The first correction keeps the listener's own setting for `restore_eq_before`.
pub fn apply_eq_correction(
    p: &mut dyn Prefs,
    s: &SoundSettings,
    name: &str,
    levels: [i32; 10],
    seen: (&Option<String>, &[i32; 10], bool),
) -> Option<SoundSettings> {
    if s.eq_preset != *seen.0 || s.eq_levels_mb != *seen.1 || s.eq_on != seen.2 {
        return None;
    }
    if !s.eq_preset.as_deref().is_some_and(|n| n.starts_with(AUTOEQ_PREFIX)) {
        save_eq_before(p, s);
    }
    let mut out = s.clone();
    out.eq_preset = Some(name.into());
    out.eq_base = out.eq_preset.clone();
    out.eq_levels_mb = levels;
    out.eq_shape = BandShape::DEFAULT;
    out.eq_on = true;
    out.write(p);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::MemoryPrefs;

    #[test]
    fn defaults_match_the_kotlin_app() {
        let s = SoundSettings::read(&MemoryPrefs::default());
        assert!(
            s.same_loudness && s.smart_trim && !s.eq_on && !s.skip_silence && !s.mono && !s.spatial_on && !s.per_device
        );
        assert_eq!(
            (s.silence_db, s.silence_cut, s.speed, s.pitch, s.fade_seconds),
            (-50, 80, 1.0, 0, 0)
        );
        assert_eq!(
            s.spatial,
            SpatialSetting {
                shadow_hz: 700,
                cross_db: 6,
                amount: 100
            }
        );
        assert_eq!(s.sound_set, SoundSet::Headphones);
        assert_eq!(s.eq_levels_mb, [0; 10]);
        assert_eq!(s.transition, TransitionStyle::Silk);
    }
    #[test]
    fn the_phones_old_bars_are_carried_over_until_ten_bands_are_set() {
        let mut p = MemoryPrefs::default();
        p.put_string("eq_levels", Some("300,0,0,0,300"));
        p.put_string("eq_preset", Some("Normal"));
        let s = SoundSettings::read(&p);
        assert_eq!(s.eq_levels_mb, eq_presets()[0].1);
        assert_eq!(s.eq_preset.as_deref(), Some("Normal"));
        p.put_string("eq_preset", Some("My own"));
        assert_eq!(SoundSettings::read(&p).eq_preset, None); // not a preset and no eq_bands
    }
    #[test]
    fn speed_and_pitch_are_kept_safe() {
        let mut p = MemoryPrefs::default();
        p.put_float("speed", f32::NAN);
        p.put_int("pitch", 9);
        let s = SoundSettings::read(&p);
        assert_eq!((s.speed, s.pitch), (1.0, 6));
        assert_eq!(safe_speed(10.0), 4.0);
        assert_eq!(safe_speed(0.1), 0.25);
    }
    #[test]
    fn each_device_keeps_its_own_sound() {
        let mut p = MemoryPrefs::default();
        let mut s = SoundSettings::read(&p);
        s = set_per_device(&mut p, true, SoundSet::Headphones, &s);
        s.eq_on = true;
        s.mono = true;
        s.write(&mut p);
        let speaker = use_sound_set(&mut p, SoundSet::Speaker);
        assert!(!speaker.eq_on && !speaker.mono); // the speaker set kept the sound from when it was turned on
        assert_eq!(p.get_bool("set_headphones_eq_on"), Some(true));
        assert_eq!(p.get_string("sound_set").as_deref(), Some("speaker"));
        let back = use_sound_set(&mut p, SoundSet::Headphones);
        assert!(back.eq_on && back.mono);
        assert_eq!(back.speed, speaker.speed); // speed and pitch are the same everywhere
    }
    #[test]
    fn the_set_follows_the_output_and_discord_uses_the_speakers() {
        let hp = SoundOutput {
            headphones: true,
            name: "x".into(),
            bluetooth: true,
            spec: None,
            server: None,
        };
        assert_eq!(sound_set_for(Some(&hp), true, false), Some(SoundSet::Headphones));
        assert_eq!(sound_set_for(Some(&hp), true, true), Some(SoundSet::Speaker));
        assert_eq!(sound_set_for(None, true, false), None);
        assert_eq!(sound_set_for(Some(&hp), false, false), None);
    }
    #[test]
    fn a_correction_keeps_the_listeners_own_sound_to_go_back_to() {
        let mut p = MemoryPrefs::default();
        let mut s = SoundSettings::read(&p);
        s.eq_preset = Some("Rock".into());
        s.eq_levels_mb = eq_presets()[9].1;
        s.write(&mut p);
        let seen = (&s.eq_preset.clone(), &s.eq_levels_mb.clone(), s.eq_on);
        let c = apply_eq_correction(&mut p, &s, "AutoEq: Sennheiser HD 600", [100; 10], seen).unwrap();
        assert!(c.eq_on);
        assert_eq!(c.eq_preset.as_deref(), Some("AutoEq: Sennheiser HD 600"));
        assert!(apply_eq_correction(&mut p, &c, "x", [0; 10], (&None, &[0; 10], false)).is_none()); // stale: something changed
        let back = restore_eq_before(&mut p, &c);
        assert_eq!(back.eq_preset.as_deref(), Some("Rock"));
        assert!(!back.eq_on);
        assert!(!p.contains("eq_before"));
    }
}
