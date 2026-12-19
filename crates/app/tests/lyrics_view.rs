use app::pages::lyrics::{FollowMove, LyricsFollow, follow_step, manual, note_manual, smooth_position};
use std::time::{Duration, Instant};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn smooth_counts_between_updates() {
    let t0 = Instant::now();
    let mut f = LyricsFollow::default();
    assert_eq!(smooth_position(&mut f, 10_000, true, t0), 10_000);
    assert_eq!(smooth_position(&mut f, 10_000, true, t0 + ms(250)), 10_250);
}

#[test]
fn smooth_caps_at_600() {
    let t0 = Instant::now();
    let mut f = LyricsFollow::default();
    smooth_position(&mut f, 10_000, true, t0);
    assert_eq!(smooth_position(&mut f, 10_000, true, t0 + ms(2000)), 10_600);
}

#[test]
fn smooth_never_steps_back_a_little() {
    let t0 = Instant::now();
    let mut f = LyricsFollow::default();
    smooth_position(&mut f, 10_000, true, t0);
    assert_eq!(smooth_position(&mut f, 10_000, true, t0 + ms(250)), 10_250);
    let slowed = smooth_position(&mut f, 10_100, true, t0 + ms(260));
    assert!(
        (10_250..=10_260).contains(&slowed),
        "a late report only slows it: {slowed}"
    );
    assert_eq!(smooth_position(&mut f, 9_000, true, t0 + ms(270)), 9_000);
}

#[test]
fn smooth_runs_steadily_through_uneven_reports() {
    let t0 = Instant::now();
    let mut f = LyricsFollow::default();
    smooth_position(&mut f, 10_000, true, t0);
    let mut last = 10_000;
    // reports every 250 ms, each up to 40 ms early or late, read on 16 ms frames
    let jitter = [30i64, -40, 10, -25, 40, -10, 20, -35];
    for frame in 1..=120u64 {
        let t = frame * 16;
        let report = t / 250 * 250;
        let raw = (10_000 + report as i64 + jitter[(report / 250) as usize % jitter.len()]) as u64;
        let at = smooth_position(&mut f, raw, true, t0 + ms(t));
        let step = at - last;
        assert!((8..=24).contains(&step), "frame {frame} moved {step} ms");
        last = at;
    }
}

#[test]
fn paused_holds_raw() {
    let t0 = Instant::now();
    let mut f = LyricsFollow::default();
    smooth_position(&mut f, 10_000, true, t0);
    smooth_position(&mut f, 10_000, true, t0 + ms(250));
    assert_eq!(smooth_position(&mut f, 10_100, false, t0 + ms(900)), 10_100);
}

#[test]
fn follow_chains_small_steps() {
    let mut f = LyricsFollow {
        last: 2,
        ..Default::default()
    };
    assert!(matches!(follow_step(&mut f, 3), FollowMove::Chain(1)));
    assert_eq!(f.last, 3);
    assert!(matches!(follow_step(&mut f, 3), FollowMove::Stay));
}

#[test]
fn follow_jumps_far() {
    let mut f = LyricsFollow {
        last: 2,
        ..Default::default()
    };
    assert!(matches!(follow_step(&mut f, 9), FollowMove::Jump));
}

#[test]
fn follow_first_is_jump() {
    let mut f = LyricsFollow::default();
    assert!(matches!(follow_step(&mut f, 0), FollowMove::Jump));
}

#[test]
fn follow_glides_back_after_reading() {
    let t0 = Instant::now();
    let mut f = LyricsFollow {
        last: 2,
        ..Default::default()
    };
    note_manual(&mut f, t0);
    assert!(f.away);
    assert!(matches!(follow_step(&mut f, 3), FollowMove::Glide));
    assert!(!f.away);
    assert!(matches!(follow_step(&mut f, 4), FollowMove::Chain(1)));
}

#[test]
fn manual_pause_lasts_3s() {
    let t0 = Instant::now();
    let mut f = LyricsFollow::default();
    assert!(!manual(&f, t0));
    note_manual(&mut f, t0);
    assert_eq!(f.manual_until, Some(t0 + ms(3000)));
    assert!(manual(&f, t0 + ms(2999)));
    assert!(!manual(&f, t0 + ms(3000)));
    // another wheel event pushes it out again
    note_manual(&mut f, t0 + ms(2000));
    assert!(manual(&f, t0 + ms(4999)));
}

mod drawn {
    use app::pages::lyrics::{Msg as LMsg, view_column, view_full};
    use app::testkit::{harness, song, with_state_cx};
    use app::{DataMsg, LoadKey, LoadValue, Msg};
    use engine::{id, testing};
    use model::SongId;
    use sources::{LyricLine, Lyrics};

    fn lines() -> Lyrics {
        Lyrics::Timed {
            lines: vec![
                LyricLine::line(0, "First line"),
                LyricLine::line(4_000, ""),
                LyricLine::line(8_000, "Third line"),
            ],
            from: "LRCLIB".into(),
        }
    }

    fn with_lyrics(l: Lyrics) -> app::testkit::Harness {
        let mut h = harness();
        let s = song("a");
        h.send(Msg::Data(DataMsg::Player(model::PlayerState {
            song: Some(s.clone()),
            queue: vec![s],
            index: 0,
            duration_ms: 180_000,
            ..Default::default()
        })));
        let key = LoadKey::Lyrics {
            song: SongId("a".into()),
            pick: None,
        };
        h.state.loaded.start(&key);
        h.send(Msg::Loaded(key.clone(), Ok(LoadValue::Lyrics(Some(l)))));
        h.send(Msg::Lyrics(LMsg::Settle(key)));
        h
    }

    #[test]
    fn column_and_full_draw_the_lines() {
        for l in [lines(), Lyrics::Plain(vec!["one".into(), "two".into()])] {
            let h = with_lyrics(l);
            let mut ui = testing::ui_only();
            with_state_cx(&h.state, |cx| {
                for _ in 0..3 {
                    testing::layout(&mut ui, 1280.0, 800.0, |ui| {
                        engine::div()
                            .w_pct(1.0)
                            .h_pct(1.0)
                            .child(view_column(ui, cx, 430.0, 600.0))
                    });
                }
                for _ in 0..3 {
                    testing::layout(&mut ui, 1280.0, 800.0, |ui| view_full(ui, cx));
                }
            });
            assert!(ui.rect(id("lyr.back")).is_some());
            assert!(ui.rect(id("lyr.source")).is_some());
        }
    }

    #[test]
    fn timed_lines_have_places() {
        let h = with_lyrics(lines());
        let mut ui = testing::ui_only();
        with_state_cx(&h.state, |cx| {
            for _ in 0..3 {
                testing::layout(&mut ui, 1280.0, 800.0, |ui| view_column(ui, cx, 430.0, 600.0));
            }
        });
        let a = ui.rect(engine::sub(id("lyr.scroll"), 1)).expect("first line");
        let c = ui.rect(engine::sub(id("lyr.scroll"), 3)).expect("third line");
        assert!(c.y > a.y + 2.0 * 34.0, "lines sit one under the other");
    }
}

mod painted {
    use app::pages::lyrics::{Msg as LMsg, view_column};
    use app::testkit::{harness, song, with_state_cx};
    use app::{DataMsg, LoadKey, LoadValue, Msg};
    use model::SongId;
    use sources::{LyricLine, LyricWord, Lyrics};

    fn word(t: &str, a: i64, b: i64) -> LyricWord {
        LyricWord {
            start_ms: a,
            end_ms: b,
            text: t.into(),
        }
    }

    /// A word-timed line mid-sweep, a line-timed one and a right-to-left one: drawn without trouble, and not blank.
    #[test]
    fn sweep_paints() {
        let Some(mut gpu) = engine::testing::headless() else {
            return;
        };
        let mut h = harness();
        let s = song("a");
        h.send(Msg::Data(DataMsg::Player(model::PlayerState {
            song: Some(s.clone()),
            queue: vec![s],
            index: 0,
            playing: true,
            duration_ms: 180_000,
            ..Default::default()
        })));
        h.state.position_ms = 1_500;
        let sung = LyricLine {
            at_ms: 1_000,
            text: "Hello big world".into(),
            words: vec![
                word("Hello ", 1_000, 1_800),
                word("big ", 1_800, 2_400),
                word("world", 2_400, 3_000),
            ],
        };
        let lines = vec![
            LyricLine::line(0, "Before"),
            sung,
            LyricLine::line(4_000, "שלום עולם"),
            LyricLine::line(6_000, "After"),
        ];
        let key = LoadKey::Lyrics {
            song: SongId("a".into()),
            pick: None,
        };
        h.state.loaded.start(&key);
        h.send(Msg::Loaded(
            key.clone(),
            Ok(LoadValue::Lyrics(Some(Lyrics::Timed {
                lines,
                from: "x".into(),
            }))),
        ));
        h.send(Msg::Lyrics(LMsg::Settle(key)));
        let mut img = None;
        with_state_cx(&h.state, |cx| {
            for _ in 0..3 {
                img = Some(gpu.frame(900, 600, 1.0, |ui| view_column(ui, cx, 800.0, 500.0)));
            }
        });
        let lit = img.unwrap().pixels().filter(|p| p.0[0] > 100).count();
        assert!(lit > 500, "lyrics are on the picture");
    }
}
