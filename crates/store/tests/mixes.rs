use jiff::civil::date;
use jiff::tz::TimeZone;
use model::{Song, SongId};
use store::*;

fn at(hour: i8, day: i8) -> i64 {
    date(2027, 3, day)
        .at(hour, 0, 0, 0)
        .to_zoned(TimeZone::UTC)
        .unwrap()
        .timestamp()
        .as_millisecond()
}

fn song(id: &str) -> Song {
    Song {
        id: SongId(id.into()),
        title: format!("Song {id}"),
        artist: format!("Artist {id}"),
        duration_sec: 200,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn row_with(hour: i8, id: &str, seconds: u32, day: i8) -> ListenRow {
    ListenRow {
        started_at: at(hour, day),
        song_id: SongId(id.into()),
        seconds_heard: seconds,
        skipped: false,
        song: Some(song(id)),
    }
}

fn row(hour: i8, id: &str) -> ListenRow {
    row_with(hour, id, 120, 1)
}

/// `songs` different songs at `hour`, the first one played `extra` more times.
fn part(hour: i8, songs: usize, extra: i8, prefix: &str) -> Vec<ListenRow> {
    let mut v: Vec<ListenRow> = (0..songs).map(|i| row(hour, &format!("{prefix}{i}"))).collect();
    v.extend((1..=extra).map(|d| row_with(hour, &format!("{prefix}0"), 120, 1 + d)));
    v
}

fn p(hour: i8, songs: usize) -> Vec<ListenRow> {
    part(hour, songs, 4, &format!("s{hour}-"))
}

fn mixes(rows: &[ListenRow]) -> Vec<TimeMix> {
    time_mixes(rows, &TimeZone::UTC)
}

fn kinds(m: &[TimeMix]) -> Vec<&str> {
    m.iter().map(|m| m.kind).collect()
}

#[test]
fn no_history_no_mixes() {
    assert!(mixes(&[]).is_empty());
}

#[test]
fn too_few_songs_or_plays_give_no_mix() {
    assert!(mixes(&part(8, MIX_MIN_SONGS - 1, 10, "s8-")).is_empty());
    // enough songs, each heard once: too few plays
    assert!(mixes(&part(8, MIX_MIN_SONGS, 0, "s8-")).is_empty());
}

#[test]
fn short_listens_and_removed_songs_dont_count() {
    let short: Vec<_> = (0..20).map(|i| row_with(8, &format!("x{i}"), 29, 1)).collect();
    let gone = (0..20).map(|i| ListenRow {
        started_at: at(8, 1),
        song_id: SongId(format!("g{i}")),
        seconds_heard: 120,
        skipped: false,
        song: None,
    });
    assert!(mixes(&[short, gone.collect()].concat()).is_empty());
}

#[test]
fn mix_is_the_most_played_songs_of_that_part() {
    let mut rows = p(8, 10);
    rows.push(row(9, "s8-3"));
    rows.push(row(10, "s8-3"));
    let all = mixes(&rows);
    assert_eq!(all.len(), 1);
    let m = &all[0];
    assert_eq!(m.kind, "Morning");
    assert_eq!(m.title(), "Your mornings");
    let ids: Vec<_> = m.songs.iter().take(2).map(|s| s.id.0.as_str()).collect();
    assert_eq!(ids, ["s8-0", "s8-3"]);
    assert_eq!(m.songs.len(), 10);
}

#[test]
fn mix_is_capped() {
    let all = mixes(&p(8, MIX_MAX_SONGS + 5));
    assert_eq!(all[0].songs.len(), MIX_MAX_SONGS);
}

#[test]
fn hours_follow_hour_kind() {
    let rows = [p(4, 8), part(23, 8, 4, "n"), p(11, 8)].concat();
    let m = mixes(&rows);
    // 4 a.m. and 11 p.m. are both late night: one mix of 16 songs
    assert_eq!(kinds(&m), ["Night", "Morning"]);
    assert_eq!(m[0].title(), "Your late nights");
    assert_eq!(m[0].line(), "16 songs you play late at night");
    assert_eq!(m[1].line(), "8 songs you play in the morning");
}

#[test]
fn now_comes_first_then_the_strongest_other() {
    let rows = [
        p(8, 8),
        part(13, 8, 20, "s13-"),
        part(19, 8, 10, "s19-"),
        part(23, 8, 6, "s23-"),
    ]
    .concat();
    let all = mixes(&rows);
    assert_eq!(kinds(&all), ["Afternoon", "Evening", "Night", "Morning"]);
    assert_eq!(kinds(&pick_time_mixes(all.clone(), 9)), ["Morning", "Afternoon"]);
    assert_eq!(kinds(&pick_time_mixes(all, 14)), ["Afternoon", "Evening"]);
}

#[test]
fn without_a_mix_for_now_the_strongest_show() {
    let all = mixes(&[part(13, 8, 20, "s13-"), p(19, 8)].concat());
    assert_eq!(kinds(&pick_time_mixes(all, 2)), ["Afternoon", "Evening"]);
}
