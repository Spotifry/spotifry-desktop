//! Windows (SMTC) and macOS (Now Playing) media controls through souvlaki.

use crate::media::{Playback, art_url, playback_of};
use crate::{DesktopEvent, EventTx, MediaCommand, NowPlaying, Wake};
use souvlaki::{MediaControlEvent, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The step of a plain "seek forward/back" press that carries no amount.
const SEEK_STEP_MS: i64 = 10_000;

/// What an OS media event asks of the player; `n` gives the position seeks are relative to.
pub fn map_event(e: MediaControlEvent, n: &NowPlaying) -> Option<DesktopEvent> {
    let seek_by = |dir: SeekDirection, ms: i64| {
        let delta = if dir == SeekDirection::Forward { ms } else { -ms };
        MediaCommand::Seek((n.position_ms as i64 + delta).max(0) as u64)
    };
    let cmd = match e {
        MediaControlEvent::Play if n.wants_play => return None,
        MediaControlEvent::Play => MediaCommand::Resume,
        MediaControlEvent::Pause | MediaControlEvent::Stop => MediaCommand::Pause,
        MediaControlEvent::Toggle => MediaCommand::Toggle,
        MediaControlEvent::Next => MediaCommand::Next,
        MediaControlEvent::Previous => MediaCommand::Previous,
        MediaControlEvent::Seek(d) => seek_by(d, SEEK_STEP_MS),
        MediaControlEvent::SeekBy(d, by) => seek_by(d, by.as_millis() as i64),
        MediaControlEvent::SetPosition(MediaPosition(p)) => MediaCommand::Seek(p.as_millis() as u64),
        MediaControlEvent::SetVolume(v) => MediaCommand::SetVolume(v as f32),
        MediaControlEvent::SetShuffle(s) => MediaCommand::SetShuffle(s),
        MediaControlEvent::Raise => return Some(DesktopEvent::Raise { activation_token: None }),
        MediaControlEvent::Quit => return Some(DesktopEvent::Quit),
        _ => return None,
    };
    Some(DesktopEvent::Player(cmd))
}

fn meta_of<'a>(s: &'a model::Song, cover_url: Option<&'a str>, duration_ms: u64) -> MediaMetadata<'a> {
    MediaMetadata {
        title: Some(&s.title),
        artist: Some(&s.artist),
        album: None,
        cover_url,
        duration: Some(Duration::from_millis(duration_ms)),
    }
}

struct Ctl(souvlaki::MediaControls);
// The OS objects inside are only touched while holding the mutex in `MediaControls`.
unsafe impl Send for Ctl {}

struct Last {
    now: NowPlaying,
    at: Instant,
    playback: Playback,
}

pub struct MediaControls {
    ctl: Mutex<Ctl>,
    shared: std::sync::Arc<Mutex<NowPlaying>>,
    last: Mutex<Option<Last>>,
}

impl MediaControls {
    /// None when the system refuses controls, or on Windows when the window (`hwnd`) doesn't exist yet.
    pub fn start(
        _rt: &tokio::runtime::Handle,
        hwnd: Option<*mut std::ffi::c_void>,
        events: EventTx,
        wake: Wake,
    ) -> Option<Self> {
        if cfg!(windows) && hwnd.is_none() {
            return None;
        }
        let mut ctl = souvlaki::MediaControls::new(PlatformConfig {
            dbus_name: "spotifry",
            display_name: "Spotifry",
            hwnd: if cfg!(windows) { hwnd } else { None },
        })
        .ok()?;
        let shared = std::sync::Arc::new(Mutex::new(NowPlaying::default()));
        let s2 = shared.clone();
        ctl.attach(move |e| {
            let now = s2.lock().unwrap().clone();
            if let Some(ev) = map_event(e, &now) {
                let _ = events.send(ev);
                wake();
            }
        })
        .ok()?;
        Some(MediaControls {
            ctl: Mutex::new(Ctl(ctl)),
            shared,
            last: Mutex::new(None),
        })
    }

    pub fn publish(&self, n: &NowPlaying) {
        *self.shared.lock().unwrap() = n.clone();
        let playback = playback_of(n);
        let mut last = self.last.lock().unwrap();
        let (new_song, status_changed, jumped) = match last.as_ref() {
            None => (true, true, true),
            Some(l) => {
                let elapsed = l.at.elapsed().as_millis() as i64;
                let (new_pos, old_pos) = (n.position_ms as i64, l.now.position_ms as i64);
                (
                    l.now.song.as_ref().map(|s| &s.id) != n.song.as_ref().map(|s| &s.id),
                    l.playback != playback,
                    new_pos < old_pos || new_pos - old_pos > elapsed + 2000,
                )
            }
        };
        let mut ctl = self.ctl.lock().unwrap();
        if new_song && let Some(s) = &n.song {
            let cover = art_url(s).filter(|u| u.starts_with("https://") || u.starts_with("file://"));
            let meta = |cover_url| meta_of(s, cover_url, n.duration_ms);
            if ctl.0.set_metadata(meta(cover.as_deref())).is_err() && cover.is_some() {
                let _ = ctl.0.set_metadata(meta(None));
            }
        }
        if new_song || status_changed || jumped {
            let progress = Some(MediaPosition(Duration::from_millis(n.position_ms)));
            let _ = ctl.0.set_playback(match playback {
                Playback::Stopped => MediaPlayback::Stopped,
                Playback::Paused => MediaPlayback::Paused { progress },
                Playback::Playing => MediaPlayback::Playing { progress },
            });
            *last = Some(Last {
                now: n.clone(),
                at: Instant::now(),
                playback,
            });
        }
    }
}
