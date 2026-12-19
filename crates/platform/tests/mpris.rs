use model::{Song, SongId};
use platform::NowPlaying;
use platform::media::{Playback, art_url, playback_of, track_path};

fn s() -> Song {
    Song {
        id: SongId("a-b".into()),
        title: "Hujan Pagi".into(),
        artist: "Kala Biru".into(),
        duration_sec: 211,
        thumbnail_url: Some("https://x/y.jpg".into()),
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn np(song: Option<Song>, wants_play: bool) -> NowPlaying {
    NowPlaying {
        song,
        wants_play,
        playing: wants_play,
        position_ms: 84_000,
        duration_ms: 211_000,
        queue_len: 3,
        ..Default::default()
    }
}

#[test]
fn track_paths() {
    assert_eq!(track_path("a-b"), "/org/spotifry/track/a_b");
    assert_eq!(track_path("local:/x y.mp3"), "/org/spotifry/track/local__x_y_mp3");
}

#[test]
fn status_words() {
    assert_eq!(playback_of(&np(None, false)), Playback::Stopped);
    assert_eq!(playback_of(&np(Some(s()), true)), Playback::Playing);
    assert_eq!(playback_of(&np(Some(s()), false)), Playback::Paused);
}

#[test]
fn art_urls() {
    assert_eq!(art_url(&s()).as_deref(), Some("https://x/y.jpg"));
    let mut local = s();
    local.thumbnail_url = None;
    local.thumb_path = Some("/c/a.jpg".into());
    assert_eq!(art_url(&local).as_deref(), Some("file:///c/a.jpg"));
    local.thumb_path = None;
    assert_eq!(art_url(&local), None);
}

#[cfg(target_os = "linux")]
mod bus {
    use super::*;
    use model::RepeatMode;
    use platform::media::MediaControls;
    use platform::{DesktopEvent, MediaCommand};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
    use zbus::{ObjectPath, OwnedVariant as OwnedValue};

    const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

    struct Rig {
        rt: tokio::runtime::Runtime,
        mc: MediaControls,
        rx: UnboundedReceiver<DesktopEvent>,
        wakes: Arc<AtomicUsize>,
        dest: String,
    }

    fn rig(name: &str) -> Option<Rig> {
        std::env::var_os("DBUS_SESSION_BUS_ADDRESS")?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .unwrap();
        let (tx, rx) = unbounded_channel();
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = wakes.clone();
        let wake: platform::Wake = Arc::new(move || {
            w.fetch_add(1, Ordering::SeqCst);
        });
        let mc = MediaControls::start_named(rt.handle(), name, tx, wake).expect("session bus");
        mc.publish(&np(Some(s()), true));
        Some(Rig {
            rt,
            mc,
            rx,
            wakes,
            dest: format!("org.mpris.MediaPlayer2.{name}"),
        })
    }

    impl Rig {
        async fn proxy(&self, iface: &'static str) -> zbus::Proxy<'static> {
            let c = zbus::Connection::session().await.unwrap();
            zbus::Proxy::new(&c, self.dest.clone(), "/org/mpris/MediaPlayer2", iface)
                .await
                .unwrap()
        }
        fn next(&mut self) -> DesktopEvent {
            let rx = &mut self.rx;
            self.rt
                .block_on(async { tokio::time::timeout(Duration::from_secs(5), rx.recv()).await })
                .expect("event in time")
                .expect("open")
        }
    }

    #[test]
    fn bus_reads_state() {
        let Some(r) = rig("spotifry_test") else { return };
        r.rt.block_on(async {
            let root = r.proxy("org.mpris.MediaPlayer2").await;
            assert_eq!(root.get_property::<String>("Identity").await.unwrap(), "Spotifry");
            assert_eq!(root.get_property::<String>("DesktopEntry").await.unwrap(), "spotifry");
            let p = r.proxy(PLAYER).await;
            assert_eq!(p.get_property::<String>("PlaybackStatus").await.unwrap(), "Playing");
            assert_eq!(p.get_property::<i64>("Position").await.unwrap(), 84_000_000);
            let m: std::collections::HashMap<String, OwnedValue> = p.get_property("Metadata").await.unwrap();
            assert_eq!(<&str>::try_from(&m["xesam:title"]).unwrap(), "Hujan Pagi");
            let artist: Vec<String> = m["xesam:artist"].clone().try_into().unwrap();
            assert_eq!(artist, ["Kala Biru"]);
            assert_eq!(i64::try_from(&m["mpris:length"]).unwrap(), 211_000_000);
            let id: ObjectPath = m["mpris:trackid"].clone().try_into().unwrap();
            assert_eq!(id.as_str(), "/org/spotifry/track/a_b");
            assert_eq!(<&str>::try_from(&m["mpris:artUrl"]).unwrap(), "https://x/y.jpg");
        });
    }

    #[test]
    fn keys_reach_the_player() {
        let Some(mut r) = rig("spotifry_test_keys") else { return };
        let p = r.rt.block_on(r.proxy(PLAYER));
        let call = |m: &'static str| r.rt.block_on(p.call_method(m, &())).unwrap();
        call("PlayPause");
        call("Next");
        call("Previous");
        call("Pause");
        call("Stop");
        call("Play"); // wants_play is true, so no Resume yet
        r.mc.publish(&np(Some(s()), false));
        call("Play");
        r.rt.block_on(p.call_method("Seek", &(5_000_000i64,))).unwrap();
        let path = ObjectPath::try_from("/org/x").unwrap();
        r.rt.block_on(p.call_method("SetPosition", &(path, 30_000_000i64)))
            .unwrap();
        use MediaCommand::*;
        for want in [Toggle, Next, Previous, Pause, Pause, Resume, Seek(89_000), Seek(30_000)] {
            assert_eq!(r.next(), DesktopEvent::Player(want));
        }
        assert_eq!(r.wakes.load(Ordering::SeqCst), 8);
    }

    #[test]
    fn loop_shuffle_volume() {
        let Some(mut r) = rig("spotifry_test_loop") else { return };
        let p = r.rt.block_on(r.proxy(PLAYER));
        for (w, m) in [
            ("Track", RepeatMode::One),
            ("Playlist", RepeatMode::All),
            ("None", RepeatMode::Off),
        ] {
            r.rt.block_on(p.set_property("LoopStatus", w)).unwrap();
            assert_eq!(r.next(), DesktopEvent::Player(MediaCommand::SetRepeat(m)));
        }
        r.rt.block_on(p.set_property("Shuffle", true)).unwrap();
        assert_eq!(r.next(), DesktopEvent::Player(MediaCommand::SetShuffle(true)));
        r.rt.block_on(p.set_property("Volume", 0.5f64)).unwrap();
        assert_eq!(r.next(), DesktopEvent::Player(MediaCommand::SetVolume(0.5)));
        r.rt.block_on(p.set_property("Volume", 3.0f64)).unwrap();
        assert_eq!(r.next(), DesktopEvent::Player(MediaCommand::SetVolume(1.0)));
    }

    #[test]
    fn raise_and_quit() {
        let Some(mut r) = rig("spotifry_test_raise") else {
            return;
        };
        let root = r.rt.block_on(r.proxy("org.mpris.MediaPlayer2"));
        r.rt.block_on(root.call_method("Raise", &())).unwrap();
        assert_eq!(r.next(), DesktopEvent::Raise { activation_token: None });
        r.rt.block_on(root.call_method("Quit", &())).unwrap();
        assert_eq!(r.next(), DesktopEvent::Quit);
    }

    #[test]
    fn a_jump_sends_seeked() {
        let Some(r) = rig("spotifry_test_seek") else { return };
        r.rt.block_on(async {
            use futures_lite::StreamExt;
            let p = r.proxy(PLAYER).await;
            let mut seeked = p.receive_signal("Seeked").await.unwrap();
            let mut n = np(Some(s()), true);
            n.position_ms = 84_100; // small, expected step: no signal
            r.mc.publish(&n);
            n.position_ms = 10_000;
            r.mc.publish(&n);
            // The first publish may have sent its own Seeked (84_000_000) before we listened.
            let got = tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(m) = seeked.next().await {
                    let pos = m.body().deserialize::<i64>().unwrap();
                    assert_ne!(pos, 84_100_000, "a normal step must not send Seeked");
                    if pos == 10_000_000 {
                        return true;
                    }
                }
                false
            })
            .await;
            assert_eq!(got, Ok(true));
        });
    }
}
