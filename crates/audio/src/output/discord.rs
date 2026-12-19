use super::stage::OutputStage;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Sound for the Discord bot to pull in 20 ms frames.
#[derive(Clone, Default)]
pub struct DiscordFeed(Arc<Mutex<Option<OutputStage>>>);

impl std::fmt::Debug for DiscordFeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DiscordFeed")
    }
}

impl PartialEq for DiscordFeed {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl DiscordFeed {
    pub fn new() -> Self {
        Self::default()
    }

    /// 20 ms, 48 kHz, stereo. `None` while nothing is attached, paused after the fade, or the ring had nothing for the whole frame.
    /// Never blocks: if the player holds the stage, the bot gets `None` for this frame.
    pub fn next_frame(&self) -> Option<[i16; 1920]> {
        let mut guard = self.0.try_lock().ok()?;
        let stage = guard.as_mut()?;
        let before = stage.shared().consumed();
        let mut out = [0f32; 1920];
        stage.render(&mut out);
        if stage.shared().consumed() == before {
            return None;
        }
        Some(out.map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16))
    }

    pub(crate) fn attach(&self, stage: OutputStage) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(stage);
    }

    pub(crate) fn detach(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// A pull stops waiting for the engine once it has made nothing new for this long (loading, held, or nothing to play).
const PULL_IDLE: Duration = Duration::from_millis(300);
/// Pulled in pieces this size, so a pull bigger than the ring doesn't wait for frames that can't fit.
const PULL_PIECE: usize = 1024;

/// Lets tests pull what the speakers would play, faster than real time.
#[derive(Clone)]
pub struct HeadlessOut {
    rate: u32,
    stage: Arc<Mutex<OutputStage>>,
}

impl HeadlessOut {
    pub fn new(stage: OutputStage) -> Self {
        Self {
            rate: stage.rate(),
            stage: Arc::new(Mutex::new(stage)),
        }
    }

    /// Exactly `frames` stereo frames, waiting for the engine while it keeps making sound; silence fills what it never gave.
    pub fn pull(&self, frames: usize) -> Vec<f32> {
        let mut stage = self.stage.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = vec![0.0; frames * 2];
        for piece in out.chunks_mut(PULL_PIECE * 2) {
            let n = piece.len() / 2;
            let (mut seen, mut since) = (stage.ready_frames(), Instant::now());
            loop {
                let s = stage.shared();
                let done = s.decoded_all.load(Ordering::Acquire) || s.paused.load(Ordering::Acquire);
                if stage.ready_frames() >= n || done || since.elapsed() >= PULL_IDLE {
                    break;
                }
                if stage.ready_frames() != seen {
                    (seen, since) = (stage.ready_frames(), Instant::now());
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            stage.render(piece);
        }
        out
    }

    pub fn pull_ms(&self, ms: u64) -> Vec<f32> {
        self.pull((ms * self.rate as u64 / 1000) as usize)
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::spectrum::SpectrumTap;
    use crate::output::stage::{Marker, StageShared};
    use rtrb::{Producer, RingBuffer};

    fn stage_at(rate: u32) -> (OutputStage, Producer<f32>, Producer<Marker>, Arc<StageShared>) {
        let (ring, ring_out) = RingBuffer::new(rate as usize * 4);
        let (marks, marks_out) = RingBuffer::new(64);
        let shared = Arc::new(StageShared::default());
        let stage = OutputStage::new(rate, ring_out, marks_out, shared.clone(), SpectrumTap::new(rate));
        (stage, ring, marks, shared)
    }

    #[test]
    fn a_frame_is_20_ms_of_s16_and_none_while_nothing_plays() {
        let feed = DiscordFeed::new();
        assert!(feed.next_frame().is_none());
        let (stage, mut ring, _m, shared) = stage_at(48_000);
        for _ in 0..960 * 2 {
            ring.push(0.5).unwrap();
        }
        feed.attach(stage);
        let f = feed.next_frame().unwrap();
        assert_eq!(f.len(), 1920);
        // the stage fades in over 10 ms, so the first samples are quiet and the last are full level
        assert!(f[0] < 100);
        assert_eq!(f[1919], (0.5 * 32767.0) as i16);
        shared.set_paused(true);
        for _ in 0..3 {
            feed.next_frame();
        }
        assert!(feed.next_frame().is_none());
        feed.detach();
        assert!(feed.next_frame().is_none());
    }
}
