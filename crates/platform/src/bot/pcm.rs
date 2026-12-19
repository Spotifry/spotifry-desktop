//! The player's sound as the raw 32-bit float stream songbird reads.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use songbird::input::core::io::MediaSource;

use super::BotAudio;

/// One frame of 20 ms, 48 kHz, stereo, as f32 bytes.
pub const FRAME_BYTES: usize = 1920 * 4;

/// Reads `BotAudio` frames as f32 little-endian samples. Songbird's pull sets the pace; with no frame ready it
/// reads silence, so the voice link never sees the stream end while the bot is routed on.
pub struct PcmSource {
    audio: Arc<dyn BotAudio>,
    left: Vec<u8>,
    at: usize,
    ended: Arc<AtomicBool>,
}

impl PcmSource {
    pub fn new(audio: Arc<dyn BotAudio>) -> PcmSource {
        PcmSource {
            audio,
            left: Vec::new(),
            at: 0,
            ended: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Set it to true when the sound was routed off: the source then ends once nothing is left.
    pub fn end_flag(&self) -> Arc<AtomicBool> {
        self.ended.clone()
    }
}

impl Read for PcmSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at == self.left.len() {
            match self.audio.next_frame() {
                Some(frame) => {
                    self.left.clear();
                    self.left
                        .extend(frame.iter().flat_map(|s| (*s as f32 / 32768.0).to_le_bytes()));
                    self.at = 0;
                }
                None if self.ended.load(Ordering::Relaxed) => return Ok(0),
                None => {
                    buf.fill(0);
                    return Ok(buf.len());
                }
            }
        }
        let n = buf.len().min(self.left.len() - self.at);
        buf[..n].copy_from_slice(&self.left[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

impl Seek for PcmSource {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl MediaSource for PcmSource {
    fn is_seekable(&self) -> bool {
        false
    }

    fn byte_len(&self) -> Option<u64> {
        None
    }
}
