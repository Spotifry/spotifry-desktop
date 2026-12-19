use app::pages::queue::{self, Msg as QMsg, move_places, next_heading, nothing_next_note, upcoming};
use app::testkit::{fake_state, harness, song, with_state_cx};
use app::{AppState, DataMsg, Effect, Msg};
use audio::Command;
use engine::{id, id_at, testing};
use model::RepeatMode::{All, Off, One};

fn state(n: usize, index: usize, order: Option<Vec<usize>>) -> AppState {
    let mut s = fake_state();
    s.player.queue = (0..n).map(|i| song(&i.to_string())).collect();
    s.player.index = index;
    s.detail.order = order;
    s
}

#[test]
fn upcoming_follows_the_play_order() {
    assert_eq!(upcoming(&state(3, 2, Some(vec![2, 0, 1]))), vec![0, 1]);
    assert_eq!(upcoming(&state(4, 1, None)), vec![2, 3]);
    assert!(upcoming(&state(4, 3, None)).is_empty());
}

#[test]
fn words() {
    assert_eq!(next_heading(Some("Gym")), "Next from Gym");
    assert_eq!(next_heading(None), "Next");
    assert_eq!(nothing_next_note(One, 5), "This song plays again when it ends.");
    assert_eq!(nothing_next_note(All, 2), "The list starts again when this one ends.");
    assert_eq!(nothing_next_note(All, 1), "Similar songs are added as this one plays.");
    assert_eq!(nothing_next_note(Off, 9), "Similar songs are added as this one plays.");
}

#[test]
fn places_count_from_the_next_song() {
    assert_eq!(move_places(&[3, 4, 5], 0, 2), (1, 3));
}

#[test]
fn not_this_song_removes_and_remembers() {
    let mut h = harness();
    h.state = state(3, 0, None);
    let fx = h.send(Msg::Queue(QMsg::NotThisSong(2))).to_vec();
    let sid = song("2").id;
    assert_eq!(
        fx,
        vec![
            Effect::NotSuggested(sid.clone()),
            Effect::Player(Command::Remove { index: 2, id: sid })
        ]
    );
}

#[test]
fn a_drop_moves_by_places() {
    let mut h = harness();
    h.state = state(5, 0, None);
    let fx = h.send(Msg::Queue(QMsg::Dropped { from: 0, to: 2 })).to_vec();
    assert_eq!(fx, vec![Effect::Player(Command::Move { from: 1, to: 3 })]);
    assert_eq!(h.send(Msg::Queue(QMsg::Play(3))), &[Effect::Player(Command::SkipTo(3))]);
}

#[test]
fn recent_plays_from_that_song() {
    let mut h = harness();
    h.send(Msg::Data(DataMsg::Recent(vec![song("a"), song("b")])));
    let fx = h.send(Msg::Queue(QMsg::PlayRecent(1))).to_vec();
    let [Effect::Player(Command::PlayList { start, from, songs })] = fx.as_slice() else {
        panic!("{fx:?}")
    };
    assert_eq!((*start, from.as_deref(), songs.len()), (1, Some("Recently played"), 2));
}

#[test]
fn draws_rows_and_header() {
    let mut s = state(4, 1, None);
    s.data.recent = vec![song("r")];
    let mut ui = testing::ui_only();
    with_state_cx(&s, |cx| {
        for _ in 0..2 {
            testing::layout(&mut ui, 600.0, 800.0, |ui| queue::view(ui, cx, true));
        }
    });
    assert!(ui.rect(id("queue.close")).is_some());
    assert!(ui.rect(id("queue.now")).is_some());
    assert!(ui.rect(id_at("queue.row", 1)).is_some());
    assert!(ui.rect(id_at("queue.old", 0)).is_some());
}
