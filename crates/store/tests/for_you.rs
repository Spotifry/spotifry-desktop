use std::collections::{BTreeMap, HashMap, HashSet};

use jiff::civil::date;
use jiff::tz::TimeZone;
use model::{Song, SongId};
use rand::SeedableRng;
use rand::rngs::StdRng;
use store::*;

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const EPS: f64 = 1e-6;
const SIX_H: i64 = 6 * HOUR;

fn now() -> i64 {
    date(2027, 3, 20)
        .at(12, 0, 0, 0)
        .to_zoned(TimeZone::UTC)
        .unwrap()
        .timestamp()
        .as_millisecond()
}

fn s(id: &str, artist: &str, duration: u32) -> Song {
    Song {
        id: SongId(id.into()),
        title: format!("Song {id}"),
        artist: artist.into(),
        duration_sec: duration,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn song(id: &str) -> Song {
    s(id, &format!("Artist {id}"), 200)
}

fn row_full(ago: i64, id: &str, seconds: u32, skipped: bool, artist: &str, duration: u32) -> ListenRow {
    ListenRow {
        started_at: now() - ago,
        song_id: SongId(id.into()),
        seconds_heard: seconds,
        skipped,
        song: Some(s(id, artist, duration)),
    }
}

fn row(ago: i64, id: &str) -> ListenRow {
    row_full(ago, id, 200, false, &format!("Artist {id}"), 200)
}

fn set(v: &[&str]) -> HashSet<String> {
    v.iter().map(|x| x.to_string()).collect()
}

fn score(rows: &[ListenRow], saved: &[&str], lists: &[&str]) -> HashMap<String, f64> {
    taste_scores(rows, &set(saved), &set(lists), now(), &TimeZone::UTC)
}

fn fade_six() -> f64 {
    (-0.25_f64 / 14.0).exp()
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < EPS, "{a} != {b}");
}

#[test]
fn full_listen_today_scores_about_one() {
    near(score(&[row(SIX_H, "a")], &[], &[])["a"], fade_six());
}

#[test]
fn half_listen_scores_half() {
    near(
        score(&[row_full(SIX_H, "a", 100, false, "Artist a", 200)], &[], &[])["a"],
        fade_six() / 2.0,
    );
}

#[test]
fn fades_with_age() {
    near(
        score(&[row(14 * DAY + SIX_H, "a")], &[], &[])["a"],
        (-14.25_f64 / 14.0).exp(),
    );
}

#[test]
fn older_than_90_days_and_skipped_dont_count() {
    let m = score(
        &[
            row(91 * DAY, "old"),
            row_full(SIX_H, "skip", 10, true, "Artist skip", 200),
        ],
        &[],
        &[],
    );
    assert!(!m.contains_key("old") && !m.contains_key("skip"));
}

#[test]
fn same_hour_counts_one_and_a_half() {
    near(
        score(&[row(HOUR, "a")], &[], &[])["a"],
        1.5 * (-(1.0 / 24.0) / 14.0_f64).exp(),
    );
}

#[test]
fn hour_window_wraps_around_midnight() {
    let midnight = date(2027, 3, 20)
        .at(0, 30, 0, 0)
        .to_zoned(TimeZone::UTC)
        .unwrap()
        .timestamp()
        .as_millisecond();
    let r = ListenRow {
        started_at: midnight - HOUR,
        song_id: SongId("a".into()),
        seconds_heard: 200,
        skipped: false,
        song: Some(song("a")),
    };
    let m = taste_scores(&[r], &set(&[]), &set(&[]), midnight, &TimeZone::UTC);
    near(m["a"], 1.5 * (-(1.0 / 24.0) / 14.0_f64).exp());
}

#[test]
fn unknown_length_uses_180_seconds() {
    near(
        score(&[row_full(SIX_H, "a", 90, false, "Artist a", 0)], &[], &[])["a"],
        fade_six() / 2.0,
    );
}

#[test]
fn saved_and_playlist_bonus_only_with_a_listen() {
    let m = score(&[row(SIX_H, "a")], &["a", "never"], &["a", "never"]);
    near(m["a"], fade_six() + 1.5 + 1.0);
    assert!(!m.contains_key("never"));
}

#[test]
fn skip_in_last_14_days_blocks_the_song() {
    let b = blocked(
        &[
            row_full(13 * DAY, "recent", 5, true, "A1", 200),
            row_full(15 * DAY, "old", 5, true, "A2", 200),
        ],
        &set(&[]),
        now(),
    );
    assert!(b.songs.contains("recent") && !b.songs.contains("old"));
}

#[test]
fn three_skips_block_the_artist() {
    let rows: Vec<_> = (1..=3)
        .map(|i| row_full(i * DAY, &format!("s{i}"), 5, true, "Artist X - Topic", 200))
        .collect();
    let b = blocked(&rows, &set(&[]), now());
    assert!(b.artists.contains("artist x"));
    assert!(b.blocks(&s("other", "artist x", 100)));
    assert!(!blocked(&rows[..2], &set(&[]), now()).blocks(&s("other", "artist x", 100)));
}

#[test]
fn not_suggested_is_always_blocked() {
    assert!(blocked(&[], &set(&["n"]), now()).blocks(&s("n", "A", 100)));
}

#[test]
fn weighted_order_favours_heavier_but_not_always() {
    let mut rng = StdRng::seed_from_u64(7);
    let first_a = (0..1000)
        .filter(|_| weighted_order(&["a", "b"], |x| if *x == "a" { 10.0 } else { 1.0 }, &mut rng)[0] == "a")
        .count();
    assert!((850..=960).contains(&first_a), "a first {first_a} times");
}

#[test]
fn weighted_order_puts_zero_weights_last() {
    let mut rng = StdRng::seed_from_u64(1);
    for _ in 0..50 {
        let o = weighted_order(&["z", "a", "b"], |x| if *x == "z" { 0.0 } else { 1.0 }, &mut rng);
        assert_eq!(o[2], "z");
    }
}

fn w(id: &str, weight: f64, artist: &str) -> Weighted {
    Weighted {
        song: s(id, artist, 200),
        weight,
    }
}

fn wd(id: &str, weight: f64) -> Weighted {
    w(id, weight, &format!("Artist {id}"))
}

#[test]
fn seeds_are_one_per_artist_and_at_most_eight() {
    let scored: Vec<_> = (0..20)
        .map(|i| w(&format!("s{i}"), 100.0 - i as f64, &format!("A{}", i % 10)))
        .collect();
    let top: HashSet<String> = (0..10).map(|i| format!("s{i}")).collect();
    for seed in 0..20 {
        let seeds = pick_seeds(&scored, &mut StdRng::seed_from_u64(seed));
        assert_eq!(seeds.len(), 8);
        assert_eq!(seeds.iter().map(|x| x.artist.clone()).collect::<HashSet<_>>().len(), 8);
        assert!(seeds.iter().all(|x| top.contains(&x.id.0)));
    }
}

#[test]
fn seeds_come_from_the_top_14_only() {
    let scored: Vec<_> = (0..30).map(|i| wd(&format!("s{i}"), 100.0 - i as f64)).collect();
    for seed in 0..20 {
        assert!(
            pick_seeds(&scored, &mut StdRng::seed_from_u64(seed))
                .iter()
                .all(|x| x.id.0[1..].parse::<usize>().unwrap() < 14)
        );
    }
}

fn none() -> Blocked {
    Blocked::default()
}

fn songs(ids: &[&str]) -> Vec<Song> {
    ids.iter().map(|i| song(i)).collect()
}

fn cand(related: &BTreeMap<String, Vec<Song>>, taste: &HashMap<String, f64>) -> HashMap<String, f64> {
    new_candidates(related, &set(&[]), &set(&[]), &none(), taste)
        .into_iter()
        .map(|w| (w.song.id.0, w.weight))
        .collect()
}

#[test]
fn candidate_shared_by_seeds_ranks_higher() {
    let related = BTreeMap::from([
        ("x".to_string(), songs(&["c1", "c2"])),
        ("y".to_string(), songs(&["c1", "q"])),
        ("z".to_string(), songs(&["c1", "q2"])),
    ]);
    let c = cand(&related, &HashMap::new());
    assert!(c["c1"] > c["c2"]);
}

#[test]
fn candidate_weight_formula() {
    let list: Vec<Song> = (0..10)
        .map(|i| {
            s(
                &format!("c{i}"),
                &if i == 0 {
                    "Fav".to_string()
                } else {
                    format!("Other {i}")
                },
                200,
            )
        })
        .collect();
    let related = BTreeMap::from([("x".to_string(), list.clone()), ("y".to_string(), list)]);
    let taste = HashMap::from([("fav".to_string(), 4.0), ("other 1".to_string(), 2.0)]);
    let c = cand(&related, &taste);
    near(c["c0"], 2.0 + 0.5 + 0.3);
    near(c["c1"], 2.0 + 0.25 + 0.3 * 0.9);
}

#[test]
fn heard_known_blocked_and_seeds_are_not_new() {
    let related = BTreeMap::from([
        ("x".to_string(), songs(&["h", "k", "b", "y", "ok"])),
        ("y".to_string(), songs(&["x"])),
    ]);
    let b = Blocked {
        songs: set(&["b"]),
        artists: HashSet::new(),
    };
    let c: Vec<String> = new_candidates(&related, &set(&["h"]), &set(&["k"]), &b, &HashMap::new())
        .into_iter()
        .map(|w| w.song.id.0)
        .collect();
    assert_eq!(c, vec!["ok".to_string()]);
}

#[test]
fn known_leaves_out_last_24h_and_blocked() {
    let entities = songs(&["p", "recent", "blocked", "savedNever", "listNever"]);
    let scores = HashMap::from([
        ("p".to_string(), 2.0),
        ("recent".to_string(), 3.0),
        ("blocked".to_string(), 1.0),
    ]);
    let b = Blocked {
        songs: set(&["blocked"]),
        artists: HashSet::new(),
    };
    let k: HashMap<String, f64> = known_songs(
        &scores,
        &entities,
        &set(&["savedNever"]),
        &set(&["listNever"]),
        &set(&["recent"]),
        &b,
    )
    .into_iter()
    .map(|w| (w.song.id.0, w.weight))
    .collect();
    assert_eq!(
        k,
        HashMap::from([
            ("p".to_string(), 2.0),
            ("savedNever".to_string(), 1.5),
            ("listNever".to_string(), 1.0)
        ])
    );
}

fn many(prefix: &str, n: usize) -> Vec<Weighted> {
    (0..n).map(|i| wd(&format!("{prefix}{i}"), 1.0)).collect()
}

#[test]
fn list_is_18_new_and_6_known() {
    let l = build_list(&many("n", 40), &many("k", 20), &mut StdRng::seed_from_u64(3));
    assert_eq!((l.songs.len(), l.new_count), (24, 18));
    assert_eq!(l.songs.iter().filter(|x| x.id.0.starts_with('n')).count(), 18);
}

#[test]
fn few_new_fills_with_known_and_back() {
    let a = build_list(&many("n", 5), &many("k", 30), &mut StdRng::seed_from_u64(3));
    assert_eq!((a.songs.len(), a.new_count), (24, 5));
    let b = build_list(&many("n", 30), &many("k", 2), &mut StdRng::seed_from_u64(3));
    assert_eq!((b.songs.len(), b.new_count), (24, 22));
}

#[test]
fn at_most_two_per_artist_never_back_to_back() {
    let fresh: Vec<_> = (0..60)
        .map(|i| {
            if i < 40 {
                w(&format!("n{i}"), 5.0, "Big")
            } else {
                w(&format!("n{i}"), 1.0, &format!("A{i}"))
            }
        })
        .collect();
    for seed in 0..10 {
        let l = build_list(&fresh, &[], &mut StdRng::seed_from_u64(seed)).songs;
        assert!(l.iter().filter(|x| x.artist == "Big").count() <= 2);
        assert!(!l.windows(2).any(|p| p[0].artist == p[1].artist));
    }
}

#[test]
fn under_eight_songs_gives_empty() {
    let l = build_list(&many("n", 4), &many("k", 3), &mut StdRng::seed_from_u64(3));
    assert!(l.songs.is_empty());
}

#[test]
fn artist_taste_sums_by_artist_key() {
    let scores = HashMap::from([("a".to_string(), 1.0), ("b".to_string(), 2.0), ("c".to_string(), 4.0)]);
    let t = artist_taste(&scores, |id| match id {
        "a" => Some("X - Topic".to_string()),
        "b" => Some("x".to_string()),
        _ => None,
    });
    assert_eq!(t, HashMap::from([("x".to_string(), 3.0)]));
}
