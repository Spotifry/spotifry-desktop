use jiff::civil::date;
use jiff::tz::TimeZone;
use model::{Song, SongId};
use store::*;

fn at(y: i16, m: i8, d: i8, h: i8, mi: i8) -> i64 {
    date(y, m, d)
        .at(h, mi, 0, 0)
        .to_zoned(TimeZone::UTC)
        .unwrap()
        .timestamp()
        .as_millisecond()
}

// 2027-03-20 12:00, a Saturday
fn now() -> i64 {
    at(2027, 3, 20, 12, 0)
}

fn song(id: &str, artist: &str) -> Song {
    Song {
        id: SongId(id.into()),
        title: id.into(),
        artist: artist.into(),
        duration_sec: 200,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn row(started_at: i64, id: &str, artist: &str, secs: u32) -> ListenRow {
    ListenRow {
        started_at,
        song_id: SongId(id.into()),
        seconds_heard: secs,
        skipped: false,
        song: Some(song(id, artist)),
    }
}

fn stats(rows: &[ListenRow]) -> ListeningStats {
    listening_stats(rows, now(), &TimeZone::UTC).unwrap()
}

fn ids(s: &ListeningStats) -> Vec<PeriodId> {
    s.periods.iter().map(|p| p.id).collect()
}

#[test]
fn empty_log_is_none() {
    assert!(listening_stats(&[], now(), &TimeZone::UTC).is_none());
}

#[test]
fn single_listen_today() {
    let s = stats(&[row(at(2027, 3, 20, 9, 0), "a", "X", 200)]);
    assert_eq!(s.periods.len(), 1);
    assert_eq!(s.periods[0].id, PeriodId::All);
    assert_eq!(s.periods[0].label, "So far");
    assert!(s.first_day);
    assert_eq!(s.days, vec![200]);
    assert_eq!(s.first_at, "Today, 09:00");
    assert_eq!(s.longest_run, 1);
}

#[test]
fn week_month_all_split() {
    let s = stats(&[
        row(at(2027, 2, 1, 21, 14), "a", "X", 100),
        row(at(2027, 3, 3, 10, 0), "b", "X", 200),
        row(at(2027, 3, 17, 10, 0), "c", "X", 300),
    ]);
    assert_eq!(ids(&s), [PeriodId::Week, PeriodId::Month, PeriodId::All]);
    assert_eq!(s.periods[0].seconds, 300);
    assert_eq!(s.periods[1].seconds, 500);
    assert_eq!(s.periods[2].label, "All time");
    assert_eq!(s.first_at, "1 February, 21:14");
}

#[test]
fn month_equal_to_week_is_dropped() {
    let s = stats(&[
        row(at(2027, 3, 2, 10, 0), "a", "X", 100),
        row(at(2027, 3, 17, 10, 0), "b", "X", 100),
    ]);
    assert_eq!(ids(&s), [PeriodId::Week, PeriodId::All]);
    // first listen before this month, but all of it this week
    let s = stats(&[row(at(2027, 2, 27, 10, 0), "a", "X", 100)]);
    assert_eq!(ids(&s), [PeriodId::Week, PeriodId::All]);
}

#[test]
fn plays_songs_artists_count_30s_or_more() {
    let s = stats(&[
        row(at(2027, 3, 20, 9, 0), "a", "X", 29),
        row(at(2027, 3, 20, 10, 0), "b", "Y", 30),
    ]);
    let p = &s.periods[0];
    assert_eq!((p.seconds, p.plays, p.songs, p.artist_count), (59, 1, 1, 1));
    assert_eq!(p.minutes(), 1);
}

#[test]
fn new_songs_count_first_heard_in_period() {
    let s = stats(&[
        row(at(2027, 2, 10, 9, 0), "old", "X", 100),
        row(at(2027, 3, 3, 9, 0), "mid", "X", 100),
        row(at(2027, 3, 17, 9, 0), "old", "X", 100),
        row(at(2027, 3, 18, 9, 0), "new", "X", 100),
        row(at(2027, 3, 18, 10, 0), "short", "X", 10),
    ]);
    assert_eq!(ids(&s), [PeriodId::Week, PeriodId::Month, PeriodId::All]);
    assert_eq!(s.periods[0].new_songs, 1);
    assert_eq!(s.periods[1].new_songs, 2);
    assert_eq!(s.periods[2].new_songs, 0);
}

#[test]
fn top_lists_are_10_and_7() {
    let rows: Vec<ListenRow> = (0..12)
        .map(|i| {
            row(
                at(2027, 3, 20, 9, 0) + i,
                &format!("s{i}"),
                &format!("A{}", i % 9),
                100 + i as u32,
            )
        })
        .collect();
    let p = &stats(&rows).periods[0];
    assert_eq!(p.top_songs.len(), 10);
    assert_eq!(p.artists.len(), 7);
    assert_eq!(p.top_songs[0].song.id, SongId("s11".into()));
    assert!(p.top_songs.windows(2).all(|w| w[0].seconds >= w[1].seconds));
    assert!(p.artists.windows(2).all(|w| w[0].seconds >= w[1].seconds));
}

#[test]
fn topic_suffix_merges_artists() {
    let s = stats(&[
        row(at(2027, 3, 20, 9, 0), "a", "Queen - Topic", 60),
        row(at(2027, 3, 20, 10, 0), "b", "Queen", 60),
    ]);
    let p = &s.periods[0];
    assert_eq!(p.artist_count, 1);
    assert_eq!(
        p.artists,
        vec![TopArtist {
            name: "Queen".into(),
            seconds: 120
        }]
    );
}

#[test]
fn future_dated_listen_is_clamped_into_today() {
    let s = stats(&[
        row(at(2027, 3, 19, 9, 0), "a", "X", 100),
        row(at(2027, 3, 23, 9, 0), "b", "X", 50),
    ]);
    assert_eq!(s.days.len(), 2);
    assert_eq!(*s.days.last().unwrap(), 50);
}

#[test]
fn longest_run_and_days_played() {
    let rows: Vec<ListenRow> = [10, 11, 12, 13, 15, 16]
        .iter()
        .map(|d| row(at(2027, 3, *d, 9, 0), "a", "X", 100))
        .collect();
    let s = stats(&rows);
    assert_eq!((s.longest_run, s.days_played()), (4, 6));
    assert_eq!(s.periods[0].active_days, 2);
}

#[test]
fn hours_and_opens_on() {
    let s = stats(&[
        row(at(2027, 2, 10, 22, 0), "a", "X", 100),
        row(at(2027, 2, 10, 9, 0), "b", "X", 50),
    ]);
    assert_eq!(ids(&s), [PeriodId::Week, PeriodId::All]);
    assert_eq!(s.opens_on(), PeriodId::All);
    assert_eq!(s.periods[1].peak_hour(), 22);
    assert_eq!(s.periods[1].hour_songs[22].as_ref().unwrap().id, SongId("a".into()));
    assert_eq!(week_start(date(2027, 3, 20)), date(2027, 3, 15));
}

#[test]
fn helpers_read_like_the_mockup() {
    assert_eq!(long_duration(4), "4 min");
    assert_eq!(long_duration(372), "6 h 12 min");
    assert_eq!(long_duration(18240), "12 days, 16 hours");
    assert_eq!(long_duration(1500), "1 day, 1 hour");
    assert_eq!(minutes_of(1), 1);
    assert_eq!(minutes_of(0), 0);
    assert_eq!(hour_name(0), "12 am");
    assert_eq!(hour_name(22), "10 pm");
    assert_eq!(hour_kind(11), "Morning");
    assert_eq!(hour_kind(4), "Night");
    assert_eq!(sun_scale(120), 1.0);
    assert_eq!(sun_scale(0), 0.0);
}
