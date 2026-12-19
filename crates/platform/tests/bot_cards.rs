use model::{RepeatMode, Song, SongId};
use platform::NowPlaying;
use platform::bot::*;
use serde_json::json;

fn song(i: usize, sec: u32) -> Song {
    Song {
        id: SongId(format!("s{i}")),
        title: format!("Song {i}"),
        artist: format!("Artist {i}"),
        duration_sec: sec,
        thumbnail_url: Some(format!("https://img/{i}.jpg")),
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}
fn smile() -> Song {
    Song {
        id: SongId("smile".into()),
        title: "Die With A Smile".into(),
        artist: "Lady Gaga".into(),
        duration_sec: 251,
        thumbnail_url: Some("https://img/smile.jpg".into()),
        ..song(0, 0)
    }
}
fn np(current: Song, next: Vec<Song>, playing: bool) -> NowPlaying {
    NowPlaying {
        duration_ms: current.duration_sec as u64 * 1000,
        song: Some(current),
        wants_play: playing,
        playing,
        queue_len: next.len() + 1,
        up_next: next,
        repeat: RepeatMode::Off,
        ..NowPlaying::default()
    }
}
fn np_playing() -> NowPlaying {
    np(smile(), vec![], true)
}
fn songs(r: std::ops::RangeInclusive<usize>, sec: u32) -> Vec<Song> {
    r.map(|i| song(i, sec)).collect()
}
fn lines(c: &Card) -> Vec<&str> {
    c.lines.iter().map(String::as_str).collect()
}
fn btn(id: &str, label: &str, disabled: bool) -> CardButton {
    CardButton {
        id: id.into(),
        label: label.into(),
        danger: false,
        disabled,
    }
}

#[test]
fn time_bar_start_middle_end() {
    assert_eq!(time_bar(0, 251_000), "0:00 ●─────────── 4:11");
    assert_eq!(time_bar(75_000, 251_000), "1:15 ▬▬▬●──────── 4:11");
    assert_eq!(time_bar(251_000, 251_000), "4:11 ▬▬▬▬▬▬▬▬▬▬▬● 4:11");
    assert_eq!(time_bar(5_000, 0), "0:00 ●─────────── 0:00");
}

#[test]
fn player_card_lines() {
    let mut n = np(smile(), songs(1..=4, 200), true);
    n.position_ms = 75_000;
    let card = player_card(&n, "Ali's Channel", 3, &|id| {
        (id.0 == "smile").then(|| "Al!".to_string())
    });
    assert_eq!(
        lines(&card),
        [
            "NOW PLAYING",
            "**Die With A Smile** · Lady Gaga",
            "1:15 ▬▬▬●──────── 4:11",
            "added by Al! · in Ali's Channel · 3 listening",
            "Up next",
            "1. Song 1 · Artist 1",
            "2. Song 2 · Artist 2",
            "3. Song 3 · Artist 3",
        ]
    );
    assert_eq!(card.thumbnail.as_deref(), Some("https://img/smile.jpg"));
    let ids: Vec<_> = card.buttons.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(ids, ["mb:pause", "mb:skip", "mb:queue", "mb:leave"]);
    let labels: Vec<_> = card.buttons.iter().map(|b| b.label.as_str()).collect();
    assert_eq!(labels, ["Pause", "Skip", "Queue", "Leave"]);
    assert!(card.buttons[3].danger);
}

#[test]
fn paused_kicker_and_play_button() {
    let card = player_card(&np(smile(), vec![], false), "Jam", 1, &|_| None);
    assert_eq!(card.lines[0], "PAUSED");
    assert_eq!(card.lines[3], "in Jam · 1 listening");
    assert_eq!(card.buttons[0], btn("mb:play", "Play", false));
}

#[test]
fn up_next_zero_to_three() {
    let next = |n: usize| {
        let c = player_card(&np(smile(), songs(1..=n, 200), true), "Jam", 1, &|_| None);
        c.lines[4..].to_vec()
    };
    assert!(next(0).is_empty());
    assert_eq!(next(1), ["Up next", "1. Song 1 · Artist 1"]);
    assert_eq!(next(3).len(), 4);
    assert_eq!(next(9).len(), 4);
}

#[test]
fn no_cover_no_thumbnail() {
    let mut s = smile();
    s.thumbnail_url = None;
    assert!(
        player_card(&np(s.clone(), vec![], true), "Jam", 1, &|_| None)
            .thumbnail
            .is_none()
    );
    s.thumbnail_url = Some("/home/ali/Music/cover.jpg".into());
    assert!(
        player_card(&np(s.clone(), vec![], true), "Jam", 1, &|_| None)
            .thumbnail
            .is_none()
    );
    s.thumbnail_url = None;
    assert!(added_card(&s, Some(2), "Al!").thumbnail.is_none());
}

#[test]
fn queue_pages() {
    let n = np(smile(), songs(1..=25, 180), true);
    let first = queue_card(&n, 1);
    assert_eq!(first.lines[0], "Queue · 25 songs · 1 h 15 min");
    assert_eq!(first.lines.len(), 11);
    assert_eq!(first.lines[1], "1. Song 1 · Artist 1 · 3:00");
    assert_eq!(
        first.buttons,
        [
            btn("mb:page:0", "◀ Previous", true),
            btn("mb:page", "1 / 3", true),
            btn("mb:page:2", "Next ▶", false)
        ]
    );
    let last = queue_card(&n, 3);
    assert_eq!(last.lines.len(), 6);
    assert_eq!(last.lines[1], "21. Song 21 · Artist 21 · 3:00");
    assert_eq!(
        last.buttons,
        [
            btn("mb:page:2", "◀ Previous", false),
            btn("mb:page", "3 / 3", true),
            btn("mb:page:4", "Next ▶", true)
        ]
    );
}

#[test]
fn queue_total_under_an_hour() {
    let a = np(smile(), vec![song(1, 200), song(2, 220)], true);
    assert_eq!(queue_card(&a, 1).lines[0], "Queue · 2 songs · 7 min");
    let b = np(smile(), vec![song(1, 200)], true);
    assert_eq!(queue_card(&b, 1).lines[0], "Queue · 1 song · 3 min");
}

#[test]
fn empty_queue() {
    let c = queue_card(&np(smile(), vec![], true), 1);
    assert_eq!(lines(&c), ["Queue · 0 songs", "Nothing up next."]);
    assert_eq!(c.buttons[1].label, "1 / 1");
}

#[test]
fn page_clamps_when_queue_shrinks() {
    let c = queue_card(&np(smile(), songs(1..=12, 200), true), 5);
    assert_eq!(c.buttons[1].label, "2 / 2");
    assert_eq!(c.lines[1], "11. Song 11 · Artist 11 · 3:20");
    assert_eq!(
        queue_card(&np(smile(), songs(1..=3, 200), true), 0).buttons[1].label,
        "1 / 1"
    );
}

#[test]
fn added_card_texts() {
    let added = added_card(&smile(), Some(14), "Al!");
    assert_eq!(
        lines(&added),
        ["Added **Die With A Smile** · Lady Gaga", "14th in queue · added by Al!"]
    );
    assert_eq!(added.thumbnail.as_deref(), Some("https://img/smile.jpg"));
    assert_eq!(
        lines(&added_card(&smile(), None, "Al!")),
        ["Playing **Die With A Smile** · Lady Gaga"]
    );
    assert_eq!(
        lines(&added_card(&smile(), Some(2), "")),
        ["Added **Die With A Smile** · Lady Gaga", "2nd in queue"]
    );
}

#[test]
fn playlist_card_text() {
    let c = playlist_card("Gym", &[song(1, 200), song(2, 200)]);
    assert_eq!(lines(&c), ["Playing **Gym** · 2 songs"]);
    assert_eq!(c.thumbnail.as_deref(), Some("https://img/1.jpg"));
}

#[test]
fn stopped_and_moved() {
    assert_eq!(
        lines(&stopped_card(Some("Die With A Smile"))),
        ["Stopped · Die With A Smile"]
    );
    assert_eq!(lines(&stopped_card(None)), ["Stopped"]);
    assert_eq!(lines(&moved_card()), ["The player moved down ↓"]);
    assert!(moved_card().thumbnail.is_none() && moved_card().buttons.is_empty());
}

#[test]
fn long_titles_are_cut() {
    let mut long = smile();
    long.title = format!(
        "P!nk - Just Give Me a Reason (Official Video) ft. Nate Ruess {}",
        "x".repeat(60)
    );
    long.artist = "a".repeat(100);
    let line = added_card(&long, None, "Al!").lines[0].clone();
    let title = line.strip_prefix("Playing **").unwrap().split("**").next().unwrap();
    assert_eq!(title.chars().count(), 80);
    assert!(title.ends_with('…'));
    assert_eq!(line.split("** · ").nth(1).unwrap().chars().count(), 80);
    assert!(player_card(&np(long, vec![], true), "Jam", 1, &|_| None).lines[1].len() < 400);
}

#[test]
fn loading_shows_playing() {
    let mut n = np(smile(), vec![], false);
    n.wants_play = true;
    let card = player_card(&n, "Jam", 1, &|_| None);
    assert_eq!(card.lines[0], "NOW PLAYING");
    assert_eq!(card.buttons[0], btn("mb:pause", "Pause", false));
}

#[test]
fn ordinals() {
    let got: Vec<_> = [1, 2, 3, 4, 11, 12, 13, 21, 112].map(ordinal).into();
    assert_eq!(
        got,
        ["1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "112th"]
    );
}

#[test]
fn card_message() {
    let j = message_json(&player_card(&np_playing(), "Jam", 1, &|_| None));
    assert_eq!(j["flags"], 32768);
    assert_eq!(j["allowed_mentions"], json!({"parse": []}));
    let c = &j["components"][0];
    assert_eq!(c["type"], 17);
    assert_eq!(c["accent_color"], 16747069);
    assert_eq!(c["components"][0]["type"], 9);
    assert_eq!(
        c["components"][0]["accessory"],
        json!({"type":11,"media":{"url":"https://img/smile.jpg"}})
    );
    assert!(
        c["components"][0]["components"][0]["content"]
            .as_str()
            .unwrap()
            .starts_with("-# NOW PLAYING\n**Die With A Smile**")
    );
    let b = &c["components"][1];
    assert_eq!(b["type"], 1);
    assert_eq!(
        b["components"][0],
        json!({"type":2,"style":2,"label":"Pause","custom_id":"mb:pause","emoji":{"name":"⏸️"},"disabled":false})
    );
    assert_eq!(b["components"][3]["style"], 4);
}

#[test]
fn no_thumbnail_is_plain_text() {
    let j = message_json(&moved_card());
    let c = &j["components"][0];
    assert_eq!(c["components"][0]["type"], 10);
    assert_eq!(c["components"].as_array().unwrap().len(), 1);
}
