#![cfg(any(windows, target_os = "macos"))]

use model::{Song, SongId};
use platform::media_souvlaki::map_event;
use platform::{DesktopEvent, MediaCommand, NowPlaying};
use souvlaki::{MediaControlEvent as E, MediaPosition, SeekDirection};
use std::time::Duration;

fn np(wants_play: bool) -> NowPlaying {
    NowPlaying {
        song: Some(Song {
            id: SongId("a".into()),
            title: "Hujan Pagi".into(),
            artist: "Kala Biru".into(),
            duration_sec: 211,
            thumbnail_url: None,
            saved_at: None,
            file_path: None,
            thumb_path: None,
            album: None,
        }),
        wants_play,
        position_ms: 84_000,
        duration_ms: 211_000,
        ..Default::default()
    }
}

fn p(c: MediaCommand) -> Option<DesktopEvent> {
    Some(DesktopEvent::Player(c))
}

#[test]
fn maps_every_event() {
    let s = Duration::from_secs;
    assert_eq!(map_event(E::Play, &np(false)), p(MediaCommand::Resume));
    assert_eq!(map_event(E::Play, &np(true)), None);
    assert_eq!(map_event(E::Pause, &np(true)), p(MediaCommand::Pause));
    assert_eq!(map_event(E::Toggle, &np(true)), p(MediaCommand::Toggle));
    assert_eq!(map_event(E::Next, &np(true)), p(MediaCommand::Next));
    assert_eq!(map_event(E::Previous, &np(true)), p(MediaCommand::Previous));
    assert_eq!(map_event(E::Stop, &np(true)), p(MediaCommand::Pause));
    assert_eq!(
        map_event(E::SeekBy(SeekDirection::Forward, s(10)), &np(true)),
        p(MediaCommand::Seek(94_000))
    );
    assert_eq!(
        map_event(E::SeekBy(SeekDirection::Backward, s(100)), &np(true)),
        p(MediaCommand::Seek(0))
    );
    assert_eq!(
        map_event(E::SetPosition(MediaPosition(s(30))), &np(true)),
        p(MediaCommand::Seek(30_000))
    );
    assert_eq!(map_event(E::SetVolume(0.4), &np(true)), p(MediaCommand::SetVolume(0.4)));
    assert_eq!(map_event(E::OpenUri("x".into()), &np(true)), None);
    assert_eq!(
        map_event(E::Raise, &np(true)),
        Some(DesktopEvent::Raise { activation_token: None })
    );
    assert_eq!(map_event(E::Quit, &np(true)), Some(DesktopEvent::Quit));
}
