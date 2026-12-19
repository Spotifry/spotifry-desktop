// Adapted from Mochy Desktop (GPL-3.0), native/src/audio/output.rs; see licenses/Mochy-Desktop-NOTICE.txt
//! The last step before the speaker: volume, the pause fade, the mix-level sound settings, and the heard position.
//! It runs on the sound device's thread (or is pulled by the Discord bot or by tests), so it never allocates or waits.

use crate::dsp::spectrum::SpectrumTap;
use crate::dsp::{Crossfeed, FineTune, FineTuneSetting, SpatialSetting, mono_in_place};
use crate::eq::{EqControl, EqDesignInput, Equalizer};
use rtrb::Consumer;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Frames a pause or resume fades over, so the sound never stops or starts with a click.
const FADE_FRAMES: f32 = 480.0;
/// The spectrum gets the mix in pieces this size, so nothing is allocated.
const TAP_CHUNK: usize = 256;
const NO_FLUSH: u64 = u64::MAX;

/// From `at_frame` (counted in frames the engine put in the ring) on, voice `voice` plays from `song_ms`, `ms_per_frame` song
/// time per frame (more than 1000/rate when sped up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marker {
    pub at_frame: u64,
    pub voice: u64,
    pub song_ms: f64,
    pub ms_per_frame: f64,
}

/// The sound settings that work on the whole mix, not per song.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MixSettings {
    pub eq: Option<EqDesignInput>,
    pub mono: bool,
    pub spatial: Option<SpatialSetting>,
    pub tune: Option<FineTuneSetting>,
}

/// What the stage and the rest of the player share. The stage writes the counters; the player writes the controls.
pub struct StageShared {
    pub paused: AtomicBool,
    /// f32 bits: the slider cubed.
    pub volume_gain: AtomicU32,
    /// f32 bits: the sleep timer's fade.
    pub sleep_gain: AtomicU32,
    pub position_ms: AtomicU64,
    pub heard_voice: AtomicU64,
    /// Frames taken out of the ring, played or dropped, matching the engine's count of frames put in.
    pub consumed: AtomicU64,
    /// Sound owed to the device in the current run of short callbacks; 0 after a full one.
    pub starved_ms: AtomicU64,
    /// The engine has nothing more to give.
    pub decoded_all: AtomicBool,
    pub ended: AtomicBool,
    /// `ended` was raised for this song, so later empty callbacks don't raise it again.
    ended_sent: AtomicBool,
    /// The frame where new sound starts; everything before it is dropped. `u64::MAX` when there's nothing to drop.
    pub flush: AtomicU64,
    /// The device reported an error; the player opens it again.
    pub lost: AtomicBool,
    /// Callbacks so far, so a device that stopped asking can be told.
    pub beats: AtomicU64,
    eq: EqControl,
    mix_version: AtomicU32,
    mix: Mutex<MixSettings>,
}

impl Default for StageShared {
    fn default() -> Self {
        Self {
            paused: AtomicBool::new(false),
            volume_gain: AtomicU32::new(1f32.to_bits()),
            sleep_gain: AtomicU32::new(1f32.to_bits()),
            position_ms: AtomicU64::new(0),
            heard_voice: AtomicU64::new(0),
            consumed: AtomicU64::new(0),
            starved_ms: AtomicU64::new(0),
            decoded_all: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            ended_sent: AtomicBool::new(false),
            flush: AtomicU64::new(NO_FLUSH),
            lost: AtomicBool::new(false),
            beats: AtomicU64::new(0),
            eq: EqControl::default(),
            mix_version: AtomicU32::new(0),
            mix: Mutex::new(MixSettings::default()),
        }
    }
}

impl StageShared {
    /// `v` is the slider, 0..1; the gain is `v³` so the slider sounds even.
    pub fn set_volume(&self, v: f32) {
        self.volume_gain
            .store(v.clamp(0.0, 1.0).powi(3).to_bits(), Ordering::Release);
    }

    pub fn set_sleep_gain(&self, g: f32) {
        self.sleep_gain.store(g.clamp(0.0, 1.0).to_bits(), Ordering::Release);
    }

    pub fn set_paused(&self, on: bool) {
        self.paused.store(on, Ordering::Release);
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn set_decoded_all(&self, on: bool) {
        if !on {
            self.ended_sent.store(false, Ordering::Release);
        }
        self.decoded_all.store(on, Ordering::Release);
    }

    /// Drops what the engine put in the ring before frame `at` (a seek or a new song).
    pub fn flush_at(&self, at: u64) {
        self.flush.store(at, Ordering::Release);
    }

    pub fn set_mix(&self, m: MixSettings) {
        self.eq.set(m.eq);
        *self.mix.lock().unwrap_or_else(|e| e.into_inner()) = m;
        self.mix_version.fetch_add(1, Ordering::Release);
    }

    pub fn position_ms(&self) -> u64 {
        self.position_ms.load(Ordering::Acquire)
    }

    pub fn heard_voice(&self) -> u64 {
        self.heard_voice.load(Ordering::Acquire)
    }

    pub fn consumed(&self) -> u64 {
        self.consumed.load(Ordering::Acquire)
    }

    pub fn starved_ms(&self) -> u64 {
        self.starved_ms.load(Ordering::Acquire)
    }

    /// True once per song, when the last sound has been played; raised again only after a flush or `set_decoded_all(false)`.
    pub fn take_ended(&self) -> bool {
        self.ended.swap(false, Ordering::AcqRel)
    }

    pub fn take_lost(&self) -> bool {
        self.lost.swap(false, Ordering::AcqRel)
    }

    pub fn beats(&self) -> u64 {
        self.beats.load(Ordering::Relaxed)
    }
}

/// Turns the engine's ring into what the speaker plays: stereo interleaved at the device rate.
pub struct OutputStage {
    rate: u32,
    ring: Consumer<f32>,
    markers: Consumer<Marker>,
    shared: Arc<StageShared>,
    spectrum: SpectrumTap,
    consumed: u64,
    marker: Option<Marker>,
    level: f32,
    gain: f32,
    seen_mix: u32,
    mono: bool,
    tune_on: bool,
    equalizer: Equalizer,
    crossfeed: Crossfeed,
    tune: FineTune,
    /// Shortfall still owed in frames, so a run of short callbacks adds up exactly.
    starved_frames: u64,
}

impl OutputStage {
    pub fn new(
        rate: u32,
        ring: Consumer<f32>,
        markers: Consumer<Marker>,
        shared: Arc<StageShared>,
        spectrum: SpectrumTap,
    ) -> Self {
        spectrum.configure(rate);
        let gain = target_gain(&shared);
        let mut tune = FineTune::default();
        tune.configure(rate);
        Self {
            rate,
            ring,
            markers,
            shared,
            spectrum,
            consumed: 0,
            marker: None,
            level: 0.0,
            gain,
            seen_mix: 0,
            mono: false,
            tune_on: false,
            equalizer: Equalizer::new(rate),
            crossfeed: Crossfeed::new(rate),
            tune,
            starved_frames: 0,
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn shared(&self) -> &Arc<StageShared> {
        &self.shared
    }

    /// Whole frames waiting in the ring.
    pub fn ready_frames(&self) -> usize {
        self.ring.slots() / 2
    }

    /// Fills `out` (stereo interleaved); the caller maps it to the device's channels.
    pub fn render(&mut self, out: &mut [f32]) {
        let s = Arc::clone(&self.shared);
        s.beats.fetch_add(1, Ordering::Relaxed);
        self.take_flush(&s);
        self.pick_up_mix(&s);
        let paused = s.paused.load(Ordering::Acquire);
        // a paused stage that has faded out takes nothing from the ring, so the song waits where it was
        if paused && self.level <= 0.0 {
            out.fill(0.0);
            return;
        }
        let frames = out.len() / 2;
        let target = target_gain(&s);
        let step_gain = (target - self.gain) / frames.max(1) as f32;
        let step_level = if paused { -1.0 / FADE_FRAMES } else { 1.0 / FADE_FRAMES };
        let want = (self.ring.slots() / 2).min(frames);
        let mut taken = 0;
        if let Ok(chunk) = self.ring.read_chunk(want * 2) {
            let (a, b) = chunk.as_slices();
            let at = |k: usize| if k < a.len() { a[k] } else { b[k - a.len()] };
            for f in 0..want {
                if paused && self.level <= 0.0 {
                    break;
                }
                self.level = (self.level + step_level).clamp(0.0, 1.0);
                self.gain += step_gain;
                out[2 * f] = at(2 * f) * self.level * self.gain;
                out[2 * f + 1] = at(2 * f + 1) * self.level * self.gain;
                taken = f + 1;
            }
            chunk.commit(taken * 2);
        }
        self.gain = target;
        let played = &mut out[..taken * 2];
        if self.spectrum.listening() {
            // the mix before the sound settings, so the equalizer page shows the song, not its own curve
            let mut mono = [0f32; TAP_CHUNK];
            for piece in played.chunks(TAP_CHUNK * 2) {
                let n = piece.len() / 2;
                for (m, f) in mono.iter_mut().zip(piece.as_chunks::<2>().0.iter()) {
                    *m = 0.5 * (f[0] + f[1]);
                }
                self.spectrum.push(&mono[..n]);
            }
        }
        self.equalizer.process(&s.eq, played);
        if self.mono {
            mono_in_place(played);
        }
        self.crossfeed.process(played);
        if self.tune_on {
            for f in played.as_chunks_mut::<2>().0 {
                (f[0], f[1]) = self.tune.process(f[0], f[1]);
            }
        }
        out[taken * 2..].fill(0.0);
        self.consumed += taken as u64;
        s.consumed.store(self.consumed, Ordering::Release);
        if taken < frames && !paused {
            self.starved_frames += (frames - taken) as u64;
        } else if taken == frames {
            self.starved_frames = 0;
        }
        s.starved_ms
            .store(self.starved_frames * 1000 / self.rate as u64, Ordering::Release);
        self.follow_markers(&s);
        if taken < frames
            && s.decoded_all.load(Ordering::Acquire)
            && self.ring.is_empty()
            && !s.ended_sent.swap(true, Ordering::AcqRel)
        {
            s.ended.store(true, Ordering::Release);
        }
    }

    fn take_flush(&mut self, s: &StageShared) {
        let at = s.flush.swap(NO_FLUSH, Ordering::AcqRel);
        if at == NO_FLUSH {
            return;
        }
        // the engine put every frame before `at` in the ring before it asked
        let drop = (at.saturating_sub(self.consumed) as usize).min(self.ring.slots() / 2);
        if let Ok(chunk) = self.ring.read_chunk(drop * 2) {
            chunk.commit_all();
        }
        self.consumed += drop as u64;
        while self.markers.peek().is_ok_and(|m| m.at_frame < at) {
            let _ = self.markers.pop();
        }
        self.marker = None;
        s.ended.store(false, Ordering::Release);
        s.ended_sent.store(false, Ordering::Release);
    }

    fn pick_up_mix(&mut self, s: &StageShared) {
        let v = s.mix_version.load(Ordering::Acquire);
        if v == self.seen_mix {
            return;
        }
        let Ok(m) = s.mix.try_lock().map(|g| *g) else { return };
        self.seen_mix = v;
        self.mono = m.mono;
        self.crossfeed.set(m.spatial);
        self.tune_on = m.tune.is_some();
        if let Some(t) = m.tune {
            self.tune.set(t);
        }
    }

    fn follow_markers(&mut self, s: &StageShared) {
        while self.markers.peek().is_ok_and(|m| m.at_frame <= self.consumed) {
            self.marker = self.markers.pop().ok();
        }
        if let Some(m) = self.marker {
            let ms = m.song_ms + (self.consumed - m.at_frame.min(self.consumed)) as f64 * m.ms_per_frame;
            s.position_ms.store(ms.max(0.0).round() as u64, Ordering::Release);
            s.heard_voice.store(m.voice, Ordering::Release);
        }
    }
}

fn target_gain(s: &StageShared) -> f32 {
    f32::from_bits(s.volume_gain.load(Ordering::Acquire)) * f32::from_bits(s.sleep_gain.load(Ordering::Acquire))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtrb::{Producer, RingBuffer};
    use std::sync::Arc;

    fn stage_at(rate: u32) -> (OutputStage, Producer<f32>, Producer<Marker>, Arc<StageShared>) {
        let (ring, ring_out) = RingBuffer::new(rate as usize * 4);
        let (marks, marks_out) = RingBuffer::new(64);
        let shared = Arc::new(StageShared::default());
        let stage = OutputStage::new(rate, ring_out, marks_out, shared.clone(), SpectrumTap::new(rate));
        (stage, ring, marks, shared)
    }
    fn push_frames_of(ring: &mut Producer<f32>, v: f32, frames: usize) {
        for _ in 0..frames * 2 {
            ring.push(v).unwrap();
        }
    }
    fn push_frames(ring: &mut Producer<f32>, frames: usize) {
        push_frames_of(ring, 0.25, frames);
    }

    #[test]
    fn render_maps_markers_to_the_heard_position() {
        let (mut stage, mut ring, mut marks, shared) = stage_at(48_000);
        marks
            .push(Marker {
                at_frame: 0,
                voice: 7,
                song_ms: 1_000.0,
                ms_per_frame: 1000.0 / 48_000.0,
            })
            .unwrap();
        push_frames(&mut ring, 48_000);
        let mut out = vec![0.0; 2 * 24_000];
        stage.render(&mut out);
        assert_eq!(shared.heard_voice(), 7);
        assert!((shared.position_ms() as i64 - 1_500).abs() <= 1);
    }

    #[test]
    fn volume_is_cubic_and_pause_fades_without_a_click() {
        let (mut stage, mut ring, _m, shared) = stage_at(48_000);
        push_frames_of(&mut ring, 1.0, 9_600);
        shared.set_volume(0.5);
        let mut out = vec![0.0; 2 * 4_800];
        stage.render(&mut out);
        assert!((out[out.len() - 1] - 0.125).abs() < 1e-3);
        shared.set_paused(true);
        let mut out2 = vec![0.0; 2 * 960];
        stage.render(&mut out2);
        assert!(out2.windows(2).all(|w| (w[1] - w[0]).abs() < 0.01));
        assert_eq!(*out2.last().unwrap(), 0.0);
        // the song waits where it faded out
        let left = stage.ready_frames();
        stage.render(&mut out2);
        assert_eq!(stage.ready_frames(), left);
    }

    #[test]
    fn underrun_counts_as_starving_and_fills_silence() {
        let (mut stage, _ring, _m, shared) = stage_at(48_000);
        let mut out = vec![1.0; 2 * 480];
        stage.render(&mut out);
        assert!(out.iter().all(|&s| s == 0.0));
        assert!(shared.starved_ms() >= 10);
    }

    #[test]
    fn a_full_callback_ends_the_starving() {
        let (mut stage, mut ring, _m, shared) = stage_at(48_000);
        let mut out = vec![0.0; 2 * 480];
        stage.render(&mut out);
        push_frames(&mut ring, 480);
        stage.render(&mut out);
        assert_eq!(shared.starved_ms(), 0);
    }

    #[test]
    fn eq_and_tuning_are_skipped_when_off() {
        let (mut stage, mut ring, _m, shared) = stage_at(48_000);
        shared.set_volume(0.8);
        push_frames_of(&mut ring, 0.3, 960);
        let mut warm = vec![0.0; 2 * 960];
        stage.render(&mut warm); // the fade-in from silence and the volume ramp
        let input: Vec<f32> = (0..2 * 480).map(|i| ((i as f32) * 0.37).sin() * 0.5).collect();
        for &s in &input {
            ring.push(s).unwrap();
        }
        let mut out = vec![0.0; 2 * 480];
        stage.render(&mut out);
        let gain = 0.8f32.powi(3);
        assert!(out.iter().zip(&input).all(|(o, i)| *o == i * gain));
    }

    #[test]
    fn mix_settings_change_the_sound() {
        let (mut stage, mut ring, _m, shared) = stage_at(48_000);
        shared.set_mix(MixSettings {
            mono: true,
            ..Default::default()
        });
        for _ in 0..960 {
            ring.push(1.0).unwrap();
            ring.push(0.0).unwrap();
        }
        let mut out = vec![0.0; 2 * 960];
        stage.render(&mut out);
        let (l, r) = (out[out.len() - 2], out[out.len() - 1]);
        assert!((l - 0.5).abs() < 1e-6 && (r - 0.5).abs() < 1e-6);
    }

    #[test]
    fn flush_drops_frames_and_markers_before_the_point() {
        let (mut stage, mut ring, mut marks, shared) = stage_at(48_000);
        marks
            .push(Marker {
                at_frame: 0,
                voice: 1,
                song_ms: 0.0,
                ms_per_frame: 1.0,
            })
            .unwrap();
        push_frames(&mut ring, 1_000);
        marks
            .push(Marker {
                at_frame: 1_000,
                voice: 2,
                song_ms: 30_000.0,
                ms_per_frame: 1.0,
            })
            .unwrap();
        push_frames(&mut ring, 1_000);
        shared.flush_at(1_000);
        let mut out = vec![0.0; 2 * 100];
        stage.render(&mut out);
        assert_eq!(shared.heard_voice(), 2);
        assert_eq!(shared.position_ms(), 30_100);
        assert_eq!(shared.consumed(), 1_100);
    }

    #[test]
    fn ends_when_the_engine_is_done_and_the_ring_is_empty() {
        let (mut stage, mut ring, _m, shared) = stage_at(48_000);
        push_frames(&mut ring, 100);
        shared.set_decoded_all(true);
        let mut out = vec![0.0; 2 * 200];
        stage.render(&mut out);
        assert!(shared.take_ended());
        assert!(!shared.take_ended());
    }

    #[test]
    fn ended_is_raised_once_until_the_next_song() {
        let (mut stage, mut ring, _m, shared) = stage_at(48_000);
        push_frames(&mut ring, 100);
        shared.set_decoded_all(true);
        let mut out = vec![0.0; 2 * 200];
        stage.render(&mut out);
        assert!(shared.take_ended());
        stage.render(&mut out);
        stage.render(&mut out);
        assert!(!shared.take_ended());
        // a new song: the engine is decoding again, then finishes
        shared.set_decoded_all(false);
        push_frames(&mut ring, 100);
        stage.render(&mut out);
        assert!(!shared.take_ended());
        shared.set_decoded_all(true);
        stage.render(&mut out);
        assert!(shared.take_ended());
        // a flush (seek) also re-arms it
        shared.flush_at(shared.consumed());
        stage.render(&mut out);
        assert!(shared.take_ended());
    }
}
