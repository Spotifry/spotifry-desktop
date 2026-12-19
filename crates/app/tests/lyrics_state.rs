use app::pages::lyrics::{Msg as LMsg, lyrics_for, nudge_shift, shift_label, source_note};
use app::testkit::{harness, song, with_state_cx};
use app::{DataMsg, Effect, LoadKey, Msg, Pref};
use model::SongId;
use sources::LyricsKind;

#[test]
fn shift_maths() {
    assert_eq!(nudge_shift(4950, 100), 5000);
    assert_eq!(nudge_shift(-5000, -100), -5000);
    assert_eq!(nudge_shift(0, 100), 100);
}

#[test]
fn shift_words() {
    assert_eq!(shift_label(0, false), "On time");
    assert_eq!(shift_label(0, true), "Lyrics on time");
    assert_eq!(shift_label(300, false), "0.3 s earlier");
    assert_eq!(shift_label(-1200, true), "Lyrics 1.2 s later");
}

#[test]
fn source_notes() {
    assert_eq!(source_note(None), "Checking…");
    assert_eq!(source_note(Some(Err(()))), "Nothing for this song");
    assert_eq!(source_note(Some(Ok(None))), "Nothing for this song");
    assert_eq!(source_note(Some(Ok(Some(LyricsKind::Word)))), "Word by word");
    assert_eq!(source_note(Some(Ok(Some(LyricsKind::Line)))), "Line by line");
    assert_eq!(source_note(Some(Ok(Some(LyricsKind::Plain)))), "Plain text");
}

fn playing(id: &str) -> model::PlayerState {
    model::PlayerState {
        song: Some(song(id)),
        queue: vec![song(id)],
        index: 0,
        duration_ms: 180_000,
        ..Default::default()
    }
}

#[test]
fn nudges_are_stored_per_song() {
    let mut h = harness();
    h.send(Msg::Data(DataMsg::Player(playing("a"))));
    let a = SongId("a".into());
    // "−" is earlier, "+" later
    assert_eq!(
        h.send(Msg::Lyrics(LMsg::Nudge(100))),
        [Effect::Pref(Pref::LyricsShift(a.clone(), 100))]
    );
    assert_eq!(
        h.send(Msg::Lyrics(LMsg::Nudge(-300))),
        [Effect::Pref(Pref::LyricsShift(a.clone(), -200))]
    );
    assert_eq!(
        h.send(Msg::Lyrics(LMsg::ResetShift)),
        [Effect::Pref(Pref::LyricsShift(a, 0))]
    );
}

#[test]
fn pick_reloads() {
    let mut h = harness();
    h.send(Msg::Data(DataMsg::Player(playing("a"))));
    let a = SongId("a".into());
    let pick = Some("NetEase".to_string());
    assert_eq!(
        h.send(Msg::Lyrics(LMsg::Pick(pick.clone()))),
        [
            Effect::Pref(Pref::LyricsPick(a.clone(), pick.clone())),
            Effect::Load(LoadKey::Lyrics { song: a.clone(), pick }),
        ]
    );
    // back to Automatic: not loaded yet, so it loads
    assert_eq!(h.send(Msg::Lyrics(LMsg::Pick(None))).len(), 2);
    // the same pick again is already on its way
    assert_eq!(h.send(Msg::Lyrics(LMsg::Pick(None))).len(), 1);
}

#[test]
fn radio_has_no_lyrics() {
    let h = harness();
    with_state_cx(&h.state, |cx| {
        let s = lyrics_for(cx, &SongId("radio:abc".into()));
        assert_eq!(*s, app::pages::lyrics::LyricsState::None);
    });
}
