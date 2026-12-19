//! MPRIS: the desktop's media widget and media keys, served on the session bus.

use crate::media::{Playback, art_url, playback_of, track_path};
use crate::{DesktopEvent, EventTx, MediaCommand, NowPlaying, Wake};
use model::RepeatMode;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use zbus::object_server::SignalEmitter;
use zbus::{ObjectPath, Variant as Value};
use zbus::{connection, interface};

const PATH: &str = "/org/mpris/MediaPlayer2";
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

struct Shared {
    now: Mutex<NowPlaying>,
    events: EventTx,
    wake: Wake,
}

impl Shared {
    fn send(&self, e: DesktopEvent) {
        let _ = self.events.send(e);
        (self.wake)();
    }
    fn player(&self, c: MediaCommand) {
        self.send(DesktopEvent::Player(c));
    }
    fn now(&self) -> NowPlaying {
        self.now.lock().unwrap().clone()
    }
}

struct Root(Arc<Shared>);

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        self.0.send(DesktopEvent::Raise { activation_token: None });
    }
    fn quit(&self) {
        self.0.send(DesktopEvent::Quit);
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> &str {
        "Spotifry"
    }
    // Must equal the .desktop file name so the shell shows our icon.
    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        "spotifry"
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec![]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        vec![]
    }
}

struct Player(Arc<Shared>);

fn status_word(n: &NowPlaying) -> &'static str {
    match playback_of(n) {
        Playback::Stopped => "Stopped",
        Playback::Playing => "Playing",
        Playback::Paused => "Paused",
    }
}

fn metadata_of(n: &NowPlaying) -> HashMap<String, Value<'static>> {
    let mut m = HashMap::new();
    let Some(s) = &n.song else {
        m.insert(
            "mpris:trackid".into(),
            Value::from(ObjectPath::from_static_str_unchecked(NO_TRACK)),
        );
        return m;
    };
    let path = ObjectPath::try_from(track_path(&s.id.0)).expect("track_path is a valid path");
    m.insert("mpris:trackid".into(), Value::from(path));
    m.insert("mpris:length".into(), Value::from(n.duration_ms as i64 * 1000));
    m.insert("xesam:title".into(), Value::from(s.title.clone()));
    m.insert("xesam:artist".into(), Value::from(vec![s.artist.clone()]));
    if let Some(a) = art_url(s) {
        m.insert("mpris:artUrl".into(), Value::from(a));
    }
    m
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        self.0.player(MediaCommand::Next);
    }
    fn previous(&self) {
        self.0.player(MediaCommand::Previous);
    }
    fn pause(&self) {
        self.0.player(MediaCommand::Pause);
    }
    fn play_pause(&self) {
        self.0.player(MediaCommand::Toggle);
    }
    fn stop(&self) {
        self.0.player(MediaCommand::Pause);
    }
    fn play(&self) {
        if !self.0.now().wants_play {
            self.0.player(MediaCommand::Resume);
        }
    }
    fn seek(&self, offset: i64) {
        let to = (self.0.now().position_ms as i64 + offset / 1000).max(0);
        self.0.player(MediaCommand::Seek(to as u64));
    }
    fn set_position(&self, _track: ObjectPath<'_>, position: i64) {
        self.0.player(MediaCommand::Seek((position / 1000).max(0) as u64));
    }
    fn open_uri(&self, _uri: String) {}

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> String {
        status_word(&self.0.now()).into()
    }
    #[zbus(property)]
    fn loop_status(&self) -> String {
        match self.0.now().repeat {
            RepeatMode::One => "Track",
            RepeatMode::All => "Playlist",
            RepeatMode::Off => "None",
        }
        .into()
    }
    #[zbus(property)]
    fn set_loop_status(&self, v: String) {
        let mode = match v.as_str() {
            "Track" => RepeatMode::One,
            "Playlist" => RepeatMode::All,
            _ => RepeatMode::Off,
        };
        self.0.player(MediaCommand::SetRepeat(mode));
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn set_rate(&self, _v: f64) {}
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.0.now().shuffle
    }
    #[zbus(property)]
    fn set_shuffle(&self, v: bool) {
        self.0.player(MediaCommand::SetShuffle(v));
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.0.now().volume as f64
    }
    #[zbus(property)]
    fn set_volume(&self, v: f64) {
        self.0.player(MediaCommand::SetVolume(v.clamp(0.0, 1.0) as f32));
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        self.0.now().position_ms as i64 * 1000
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, Value<'static>> {
        metadata_of(&self.0.now())
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.0.now().queue_len > 0
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.0.now().queue_len > 0
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.0.now().song.is_some()
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.0.now().song.is_some()
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

pub struct MediaControls {
    rt: tokio::runtime::Handle,
    conn: zbus::Connection,
    shared: Arc<Shared>,
    last: Mutex<(NowPlaying, Instant)>,
}

impl MediaControls {
    /// None when there is no session bus. Don't call from a current-thread runtime's own thread.
    pub fn start(
        rt: &tokio::runtime::Handle,
        _hwnd: Option<*mut std::ffi::c_void>,
        events: EventTx,
        wake: Wake,
    ) -> Option<Self> {
        Self::start_named(rt, "spotifry", events, wake)
    }

    /// Bus name `org.mpris.MediaPlayer2.<instance>`; `<instance>.instance<pid>` when taken.
    pub fn start_named(rt: &tokio::runtime::Handle, instance: &str, events: EventTx, wake: Wake) -> Option<Self> {
        let shared = Arc::new(Shared {
            now: Mutex::new(NowPlaying::default()),
            events,
            wake,
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let (s2, inst) = (shared.clone(), instance.to_string());
        rt.spawn(async move {
            let _ = tx.send(connect(s2, &inst).await);
        });
        let conn = rx.recv().ok()?.ok()?;
        Some(MediaControls {
            rt: rt.clone(),
            conn,
            shared,
            last: Mutex::new((NowPlaying::default(), Instant::now())),
        })
    }

    pub fn publish(&self, n: &NowPlaying) {
        let (old, seeked) = {
            let mut last = self.last.lock().unwrap();
            let elapsed = last.1.elapsed().as_millis() as i64;
            let (new_pos, old_pos) = (n.position_ms as i64, last.0.position_ms as i64);
            let same_song = last.0.song.as_ref().map(|s| &s.id) == n.song.as_ref().map(|s| &s.id);
            let jumped = new_pos < old_pos || new_pos - old_pos > elapsed + 2000;
            let old = std::mem::replace(&mut last.0, n.clone());
            last.1 = Instant::now();
            (old, !same_song || jumped)
        };
        *self.shared.now.lock().unwrap() = n.clone();
        let meta_changed = metadata_of(&old) != metadata_of(n);
        let (status, repeat, shuffle) = (
            status_word(&old) != status_word(n),
            old.repeat != n.repeat,
            old.shuffle != n.shuffle,
        );
        let can = |x: &NowPlaying| (x.queue_len > 0, x.song.is_some());
        let can_changed = can(&old) != can(n);
        if !(meta_changed || status || repeat || shuffle || can_changed || seeked) {
            return;
        }
        let conn = self.conn.clone();
        let pos = n.position_ms as i64 * 1000;
        self.rt.spawn(async move {
            let Ok(iface) = conn.object_server().interface::<_, Player>(PATH).await else {
                return;
            };
            let p = iface.get().await;
            let e = iface.signal_emitter();
            if status {
                let _ = p.playback_status_changed(e).await;
            }
            if meta_changed {
                let _ = p.metadata_changed(e).await;
            }
            if repeat {
                let _ = p.loop_status_changed(e).await;
            }
            if shuffle {
                let _ = p.shuffle_changed(e).await;
            }
            if can_changed {
                let _ = p.can_go_next_changed(e).await;
                let _ = p.can_go_previous_changed(e).await;
                let _ = p.can_play_changed(e).await;
                let _ = p.can_pause_changed(e).await;
            }
            if seeked {
                let _ = Player::seeked(e, pos).await;
            }
        });
    }
}

async fn connect(shared: Arc<Shared>, instance: &str) -> zbus::Result<zbus::Connection> {
    let build = |name: String| {
        let shared = shared.clone();
        async move {
            connection::Builder::session()
                .name(name)
                .serve_at(PATH, Root(shared.clone()))
                .serve_at(PATH, Player(shared))
                .build()
                .await
        }
    };
    let name = format!("org.mpris.MediaPlayer2.{instance}");
    match build(name.clone()).await {
        Err(zbus::Error::NameTaken) => build(format!("{name}.instance{}", std::process::id())).await,
        r => r,
    }
}
