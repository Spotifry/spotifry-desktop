//! Opens a song, decodes it to stereo f32 at the output's rate, and seeks to the millisecond.
use crate::beats::{ANALYSIS_RATE, BeatGrid, analyse_beats};
use crate::error::AudioError;
use crate::stream::reader::FileReader;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use symphonia::core::codecs::audio::AudioCodecId;
use symphonia::core::codecs::audio::well_known::*;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::common::Tier;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, Timestamp};

/// The resampler takes the song this many frames at a time.
const CHUNK: usize = 1024;
/// `decode_mono` gives up on a stretch after this long.
const MONO_TIME_LIMIT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackInfo {
    /// "opus", "aac", "flac", "alac", "mp3", "vorbis" or "pcm".
    pub codec: String,
    pub sample_rate: u32,
    pub channels: usize,
    pub bits: Option<u32>,
    pub lossless: bool,
    pub duration_ms: Option<u64>,
}

/// Remembers when the reader itself failed (not just ran out), so a broken download isn't called a damaged file.
struct Watched {
    inner: Box<dyn MediaSource>,
    failed: Arc<AtomicBool>,
}

impl Watched {
    fn note<T>(&self, r: std::io::Result<T>) -> std::io::Result<T> {
        if matches!(&r, Err(e) if e.kind() != std::io::ErrorKind::UnexpectedEof) {
            self.failed.store(true, Ordering::Release);
        }
        r
    }
}

impl Read for Watched {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let r = self.inner.read(buf);
        self.note(r)
    }
}

impl Seek for Watched {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let r = self.inner.seek(pos);
        self.note(r)
    }
}

impl MediaSource for Watched {
    fn is_seekable(&self) -> bool {
        self.inner.is_seekable()
    }
    fn byte_len(&self) -> Option<u64> {
        self.inner.byte_len()
    }
}

/// The song being decoded: its demuxer, its decoder, and the resampler between its rate and the output's.
pub struct Session {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    info: TrackInfo,
    out_rate: u32,
    failed: Arc<AtomicBool>,
    resampler: Option<Fft<f32>>,
    /// Decoded stereo waiting to fill a resampler chunk.
    pending: Vec<f32>,
    /// Frames to throw away after a seek, which lands a little before where it was asked to.
    skip: u64,
    scratch: Vec<f32>,
}

/// Symphonia's own decoders plus opus, built once, so opus files and webm downloads play like any other song.
fn codecs() -> &'static CodecRegistry {
    static CODECS: OnceLock<CodecRegistry> = OnceLock::new();
    CODECS.get_or_init(|| {
        let mut registry = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut registry);
        registry.register_audio_decoder_at_tier::<symphonia_opus::OpusDecoder>(Tier::Fallback);
        registry
    })
}

/// A file extension or a MIME type, as the extension the probe wants.
fn hint_extension(hint: &str) -> &str {
    match hint {
        "audio/webm" => "webm",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/ogg" => "ogg",
        "audio/mpeg" => "mp3",
        "audio/wav" | "audio/x-wav" => "wav",
        h => h.trim_start_matches('.'),
    }
}

fn codec_name(id: AudioCodecId) -> Option<(&'static str, bool)> {
    Some(match id {
        CODEC_ID_OPUS => ("opus", false),
        CODEC_ID_AAC => ("aac", false),
        CODEC_ID_FLAC => ("flac", true),
        CODEC_ID_ALAC => ("alac", true),
        CODEC_ID_MP3 => ("mp3", false),
        CODEC_ID_VORBIS => ("vorbis", false),
        id if (CODEC_ID_PCM_S32LE..=CODEC_ID_PCM_F64BE).contains(&id) => ("pcm", true),
        _ => return None,
    })
}

impl Session {
    pub fn open(source: Box<dyn MediaSource>, hint: Option<&str>, out_rate: u32) -> Result<Session, AudioError> {
        let failed = Arc::new(AtomicBool::new(false));
        let source = Watched {
            inner: source,
            failed: failed.clone(),
        };
        let stream = MediaSourceStream::new(Box::new(source), MediaSourceStreamOptions::default());
        let mut h = Hint::new();
        if let Some(hint) = hint {
            h.with_extension(hint_extension(hint));
        }
        let format = symphonia::default::get_probe()
            .probe(&h, stream, FormatOptions::default(), MetadataOptions::default())
            .map_err(|_| {
                if failed.load(Ordering::Acquire) {
                    AudioError::Download
                } else {
                    AudioError::Damaged
                }
            })?;
        let track = format.default_track(TrackType::Audio).ok_or(AudioError::NoSound)?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or(AudioError::NoSound)?
            .clone();
        let (codec, lossless) = codec_name(params.codec).ok_or(AudioError::Unsupported)?;
        let decoder = codecs()
            .make_audio_decoder(&params, &AudioDecoderOptions::default())
            .map_err(|_| AudioError::Unsupported)?;
        let in_rate = params.sample_rate.unwrap_or(44_100);
        let duration_ms = track
            .num_frames
            .zip(track.time_base)
            .and_then(|(n, tb)| tb.calc_time(Timestamp::new(n as i64)))
            .map(|t| t.as_millis().max(0) as u64);
        let info = TrackInfo {
            codec: codec.into(),
            sample_rate: in_rate,
            channels: params
                .channels
                .as_ref()
                .map(|c| c.count())
                .filter(|&n| n > 0)
                .unwrap_or(2),
            bits: params.bits_per_sample,
            lossless,
            duration_ms,
        };
        let resampler = if in_rate == out_rate {
            None
        } else {
            Some(
                Fft::<f32>::new(in_rate as usize, out_rate as usize, CHUNK, 2, FixedSync::Input)
                    .map_err(|_| AudioError::OutputFailed)?,
            )
        };
        let track = track.id;
        Ok(Session {
            format,
            decoder,
            track,
            info,
            out_rate,
            failed,
            resampler,
            pending: Vec::new(),
            skip: 0,
            scratch: Vec::new(),
        })
    }

    pub fn info(&self) -> &TrackInfo {
        &self.info
    }

    /// Output frames at `out_rate` as milliseconds.
    pub fn frames_to_ms(&self, frames: u64) -> u64 {
        frames * 1000 / self.out_rate as u64
    }

    /// Jumps to `ms` and returns where it landed (0 if the song can't be sought).
    pub fn seek(&mut self, ms: u64) -> u64 {
        let Some(time) = Time::try_from_secs_f64(ms as f64 / 1000.0) else {
            return 0;
        };
        let Ok(seeked) = self.format.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time,
                track_id: Some(self.track),
            },
        ) else {
            return 0;
        };
        self.skip = seeked.required_ts.get().saturating_sub(seeked.actual_ts.get()).max(0) as u64;
        self.decoder.reset();
        self.pending.clear();
        if let Some(r) = &mut self.resampler {
            r.reset();
        }
        ms
    }

    /// Whether the reader itself broke (not just ran out).
    pub fn reader_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    /// The next stretch of the song as interleaved stereo at the output's rate, or None at the end.
    pub fn next_stereo(&mut self) -> Option<Vec<f32>> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) | Err(_) => return self.drain(),
            };
            if packet.track_id != self.track {
                continue;
            }
            // a damaged packet is skipped rather than ending the song
            let Ok(decoded) = self.decoder.decode(&packet) else {
                continue;
            };
            let channels = decoded.spec().channels().count().max(1);
            self.scratch.clear();
            decoded.copy_to_vec_interleaved::<f32>(&mut self.scratch);
            let mut stereo = to_stereo(&self.scratch, channels);
            if self.skip > 0 {
                let drop = (self.skip as usize).min(stereo.len() / 2);
                stereo.drain(..drop * 2);
                self.skip -= drop as u64;
            }
            let out = self.resample(stereo, false);
            if !out.is_empty() {
                return Some(out);
            }
        }
    }

    /// Whatever the resampler is still holding once the song has run out.
    fn drain(&mut self) -> Option<Vec<f32>> {
        if self.resampler.is_none() || self.pending.is_empty() {
            return None;
        }
        let out = self.resample(Vec::new(), true);
        (!out.is_empty()).then_some(out)
    }

    fn resample(&mut self, stereo: Vec<f32>, last: bool) -> Vec<f32> {
        let Some(resampler) = &mut self.resampler else {
            return stereo;
        };
        self.pending.extend_from_slice(&stereo);
        let mut out = Vec::new();
        let mut chunk_out = vec![0.0f32; resampler.output_frames_max() * 2];
        while self.pending.len() >= CHUNK * 2 || (last && !self.pending.is_empty()) {
            let frames = (self.pending.len() / 2).min(CHUNK);
            let mut input = self.pending[..frames * 2].to_vec();
            // the final short chunk is padded with silence because the resampler only takes whole chunks
            input.resize(CHUNK * 2, 0.0);
            let Ok(input_adapter) = InterleavedSlice::new(&input, 2, CHUNK) else {
                break;
            };
            let out_frames = resampler.output_frames_max();
            let Ok(mut output_adapter) = InterleavedSlice::new_mut(&mut chunk_out, 2, out_frames) else {
                break;
            };
            let Ok((_, produced)) = resampler.process_into_buffer(&input_adapter, &mut output_adapter, None) else {
                break;
            };
            out.extend_from_slice(&chunk_out[..produced * 2]);
            self.pending.drain(..frames * 2);
        }
        out
    }
}

fn to_stereo(samples: &[f32], channels: usize) -> Vec<f32> {
    match channels {
        2 => samples.to_vec(),
        1 => samples.iter().flat_map(|s| [*s, *s]).collect(),
        n => samples.chunks(n).flat_map(|f| [f[0], f[1]]).collect(),
    }
}

/// Mono at `rate` for `[from_ms, to_ms)` (to the end if `None`). The flag says the whole stretch was read: false if the
/// reader failed before `to_ms` or the 15 s limit ran out. None if nothing could be read.
pub fn decode_mono(
    source: Box<dyn MediaSource>,
    hint: Option<&str>,
    from_ms: u64,
    to_ms: Option<u64>,
    rate: u32,
) -> Option<(Vec<f32>, bool)> {
    let started = Instant::now();
    let mut s = Session::open(source, hint, rate).ok()?;
    if from_ms > 0 && s.seek(from_ms) == 0 {
        return None;
    }
    let want = to_ms.map(|to| (to.saturating_sub(from_ms) * rate as u64 / 1000) as usize);
    let mut mono = Vec::new();
    let mut whole = true;
    while want.is_none_or(|w| mono.len() < w) {
        if started.elapsed() > MONO_TIME_LIMIT {
            whole = false;
            break;
        }
        let Some(chunk) = s.next_stereo() else { break };
        mono.extend(chunk.as_chunks::<2>().0.iter().map(|f| (f[0] + f[1]) * 0.5));
    }
    if let Some(w) = want {
        // the song ending early because the reader broke is not a whole stretch
        whole &= mono.len() >= w || !s.reader_failed();
        mono.truncate(w);
    } else {
        whole &= !s.reader_failed();
    }
    (!mono.is_empty()).then_some((mono, whole))
}

/// The beats of `[from_ms, to_ms)` of a song, read from any source.
pub fn read_beats_from(
    source: Box<dyn MediaSource>,
    hint: Option<&str>,
    from_ms: u64,
    to_ms: Option<u64>,
) -> Option<BeatGrid> {
    let (mono, whole) = decode_mono(source, hint, from_ms, to_ms, ANALYSIS_RATE)?;
    analyse_beats(&mono, from_ms as i64).map(|g| BeatGrid { whole, ..g })
}

/// The beats of `[from_ms, to_ms)` of a song file.
pub fn read_beats(path: &Path, from_ms: u64, to_ms: u64) -> Option<BeatGrid> {
    let source = FileReader::open(path).ok()?;
    read_beats_from(
        Box::new(source),
        path.extension().and_then(|e| e.to_str()),
        from_ms,
        Some(to_ms),
    )
}
