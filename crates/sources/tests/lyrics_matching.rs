use model::{Song, SongId};
use serde_json::{Value, json};
use sources::lyrics::*;

fn song(title: &str, artist: &str) -> Song {
    Song {
        id: SongId("x".into()),
        title: title.into(),
        artist: artist.into(),
        duration_sec: 300,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn hit(title: &str, duration: f64, line: &str) -> Value {
    json!({"trackName": title, "duration": duration, "syncedLyrics": format!("[00:01.00] {line}"), "plainLyrics": null})
}

fn first_line(l: Option<Lyrics>) -> String {
    match l {
        Some(Lyrics::Timed { lines, .. }) => lines[0].text.clone(),
        other => panic!("not timed: {other:?}"),
    }
}

#[test]
fn a_sequel_as_long_as_the_video_is_not_taken() {
    let results = json!([
        hit("Satru", 311.0, "unine batin"),
        hit("Satru 2", 336.0, "wis tak pupuk")
    ]);
    assert_eq!(pick_closest(&results, 332, "SATRU"), None);
}

#[test]
fn the_same_song_with_credits_is_taken() {
    let results = json!([
        hit("Satru 2", 309.0, "wis tak pupuk"),
        hit("Satru (feat. Happy Asmara)", 311.0, "unine batin")
    ]);
    assert_eq!(first_line(pick_closest(&results, 310, "SATRU")), "unine batin");
}

#[test]
fn prefers_timed_within_five_seconds_of_the_song() {
    let results = json!([
        {"trackName": "Song", "duration": 262.0, "syncedLyrics": "[00:01.00]music video cut", "plainLyrics": "x"},
        {"trackName": "Song", "duration": 248.0, "syncedLyrics": null, "plainLyrics": "plain one"},
        {"trackName": "Song", "duration": 246.0, "syncedLyrics": "[00:02.00]album cut", "plainLyrics": "y"}]);
    assert_eq!(first_line(pick_closest(&results, 248, "Song")), "album cut");
}

fn plain_entry(lines: &[&str]) -> Value {
    json!({"trackName": "GLORY", "duration": 149.0, "syncedLyrics": null, "plainLyrics": lines.join("\n")})
}

#[test]
fn search_skips_repeated_line_junk_and_takes_the_next_one() {
    let junk = vec!["1nst pinar.tncc"; 16];
    let both = json!([plain_entry(&junk), plain_entry(&["real", "words"])]);
    assert_eq!(
        pick_closest(&both, 149, "GLORY"),
        Some(Lyrics::Plain(vec!["real".into(), "words".into()]))
    );
    assert_eq!(pick_closest(&json!([plain_entry(&junk)]), 149, "GLORY"), None);
}

#[test]
fn search_keeps_synced_even_if_repeated_and_short_repeats_plain() {
    let synced = (1..=20)
        .map(|i| format!("[00:{i:02}.00]la"))
        .collect::<Vec<_>>()
        .join("\n");
    let e = json!({"trackName": "GLORY", "duration": 149.0, "plainLyrics": null, "syncedLyrics": synced});
    assert!(matches!(
        pick_closest(&json!([e]), 149, "GLORY"),
        Some(Lyrics::Timed { .. })
    ));
    assert!(matches!(
        pick_closest(&json!([plain_entry(&["la"; 5])]), 149, "GLORY"),
        Some(Lyrics::Plain(_))
    ));
}

#[test]
fn junk_needs_six_lines_and_ninety_percent() {
    assert!(is_junk(&Lyrics::Plain(vec!["la".into(); 6])));
    assert!(!is_junk(&Lyrics::Plain(vec!["la".into(); 5])));
    let mut mixed = vec!["la".to_string(); 8];
    mixed.extend(["a".into(), "b".into()]);
    assert!(!is_junk(&Lyrics::Plain(mixed)));
}

#[test]
fn lrc_red_hit_must_be_the_same_recording() {
    let hits = json!([
        {"isrc":"GBUM71029604","title":"Bohemian Rhapsody (Live)","artist":"Queen","duration":352.0},
        {"isrc":"GBUM71029605","title":"Bohemian Rhapsody - 2011 Remaster","artist":"Queen","duration":356.0},
        {"isrc":"GBUM71029606","title":"Bohemian Rhapsody","artist":"Someone Else","duration":355.0}]);
    assert_eq!(
        best_hit(&hits, "Bohemian Rhapsody", "Queen", 355).as_deref(),
        Some("GBUM71029605")
    );
    assert_eq!(best_hit(&hits, "Bohemian Rhapsody", "Queen", 300), None);
    assert_eq!(
        best_hit(&hits, "Bohemian Rhapsody (Live)", "Queen", 352).as_deref(),
        Some("GBUM71029604")
    );
}

#[test]
fn netease_and_deezer_hits_must_be_the_same_recording() {
    let ne = json!([
        {"id":1,"name":"Numb (Live)","duration":187000,"artists":[{"name":"Linkin Park"}]},
        {"id":2,"name":"Numb","duration":195000,"artists":[{"name":"Linkin Park"}]},
        {"id":3,"name":"Numb","duration":187500,"artists":[{"name":"Cover Band"}]},
        {"id":4,"name":"Numb","duration":188000,"artists":[{"name":"Linkin Park"}]}]);
    assert_eq!(netease_id(&ne, "Numb", "Linkin Park", 187), Some(4));
    assert_eq!(netease_id(&ne, "Numb", "Linkin Park", 170), None);
    let dz = json!([{"id":9,"title":"Numb - Remastered","title_short":"Numb","duration":187,"artist":{"name":"Linkin Park"}}]);
    assert_eq!(deezer_id(&dz, "Numb", "Linkin Park", 188), Some(9));
    assert_eq!(deezer_id(&dz, "Numb", "Someone Else", 188), None);
}

#[test]
fn same_recording_checks_title_version_artist_and_length() {
    assert!(same_recording(
        "Song (Live)",
        "A & B",
        Some(200.0),
        "Song (Live)",
        "B",
        202
    ));
    assert!(!same_recording("Song (Live)", "A", Some(200.0), "Song", "A", 200));
    assert!(!same_recording("Song", "A", Some(200.0), "Song", "A", 204));
    assert!(same_recording("Song", "A", None, "Song", "A", 204));
}

#[test]
fn kugou_hashes_are_this_songs_nearest_cuts_within_8_seconds() {
    let lists = json!([
        {"SongName":"Konco Mesra","SingerName":"Nella Kharisma","Duration":330,"FileHash":"far"},
        {"SongName":"Konco Mesra","SingerName":"Someone Else","Duration":301,"FileHash":"other artist"},
        {"SongName":"Menggapai Cinta","SingerName":"Nella Kharisma","Duration":301,"FileHash":"other song"},
        {"SongName":"Konco Mesra","SingerName":"Nella Kharisma","Duration":305,"FileHash":"close"},
        {"SongName":"Konco Mesra","SingerName":"Nella Kharisma、Various Artists","Duration":301,"FileHash":"near"}]);
    assert_eq!(
        kugou_hashes(&lists, "Konco Mesra", "Nella Kharisma", 301),
        ["near", "close"]
    );
}

#[test]
fn kugou_candidates_need_the_same_title_artist_and_length() {
    let c = json!([
        {"id":"1","song":"Konco Mesra","singer":"Nella Kharisma","duration":309000},
        {"id":"2","song":"Konco Mesra","singer":"Nella Kharisma","duration":302000},
        {"id":"3","song":"Konco Mesra","singer":"Nella Kharisma","duration":301000},
        {"id":"4","song":"Another","singer":"Nella Kharisma","duration":301000}]);
    let picked = kugou_pick(&c, "Konco Mesra", "Nella Kharisma", 301);
    let ids: Vec<&str> = picked.iter().map(|o| o["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["3", "2"]);
}

#[test]
fn title_only_search_needs_the_same_title_length_and_a_word_of_the_artist() {
    let h = |t: &str, a: &str, s: i64| json!({"trackName": t, "artistName": a, "duration": s, "syncedLyrics": "[00:01.00] words"});
    let results = json!([
        h("Love Story", "Taylor Swift", 235),
        h("Love Story", "Indila", 180),
        h("Love Story", "Indila", 236)
    ]);
    assert_eq!(pick_same_title(&results, "Love Story", "Someone Else", 235), None);
    assert!(matches!(
        pick_same_title(&results, "Love Story", "Indila Official", 236),
        Some(Lyrics::Timed { .. })
    ));
    assert_eq!(pick_same_title(&results, "Love Story", "Indila Official", 200), None);
}

#[test]
fn tempo_words_come_off() {
    assert_eq!(without_tempo("Cinderella (Slowed + Reverb)"), "Cinderella");
    assert_eq!(without_tempo("Cinderella - Sped Up"), "Cinderella");
    assert_eq!(without_tempo("Cinderella slowed and reverb"), "Cinderella");
    assert!(changed_tempo(&song("Mac Miller - Cinderella", "SLOWED")));
    assert!(changed_tempo(&song("Song (nightcore)", "A")));
    assert!(changed_tempo(&song("Song sped up", "A")));
    assert!(!changed_tempo(&song("Negoro Angin", "Muslih Fvnky")));
}
