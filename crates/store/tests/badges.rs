use std::collections::{BTreeSet, HashSet};

use jiff::civil::date;
use jiff::tz::TimeZone;
use model::{Song, SongId};
use store::BadgeId::*;
use store::*;

fn utc() -> TimeZone {
    TimeZone::UTC
}

fn at_in(tz: &TimeZone, y: i16, m: i8, d: i8, h: i8, min: i8) -> i64 {
    date(y, m, d)
        .at(h, min, 0, 0)
        .to_zoned(tz.clone())
        .unwrap()
        .timestamp()
        .as_millisecond()
}

fn at(y: i16, m: i8, d: i8, h: i8, min: i8) -> i64 {
    at_in(&utc(), y, m, d, h, min)
}

fn now() -> i64 {
    at(2027, 3, 11, 21, 44)
}

fn song_full(id: &str, artist: &str, title: &str, duration: u32) -> Song {
    Song {
        id: SongId(id.into()),
        title: title.into(),
        artist: artist.into(),
        duration_sec: duration,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn full(t: i64, id: &str, seconds: u32, artist: &str, title: &str, duration: u32) -> ListenRow {
    ListenRow {
        started_at: t,
        song_id: SongId(id.into()),
        seconds_heard: seconds,
        skipped: false,
        song: Some(song_full(id, artist, title, duration)),
    }
}

fn row_of(t: i64, id: &str, seconds: u32, artist: &str) -> ListenRow {
    full(t, id, seconds, artist, &format!("Song {id}"), 200)
}

fn row(t: i64) -> ListenRow {
    row_of(t, "a", 60, "Artist a")
}

fn id_row(t: i64, id: &str) -> ListenRow {
    row_of(t, id, 60, &format!("Artist {id}"))
}

fn minutes(h: i8, min: i8, count: usize, day: i8) -> Vec<ListenRow> {
    (0..count).map(|i| row(at(2027, 3, day, h, min) + i as i64)).collect()
}

fn badges_of(rows: &[ListenRow]) -> Vec<Badge> {
    badges(rows, &[], &[], now(), &utc())
}

fn of(b: &[Badge], id: BadgeId) -> &Badge {
    b.iter().find(|x| x.id == id).unwrap()
}

#[test]
fn empty_log_earns_nothing() {
    let b = badges(&[], &[], &[], now(), &utc());
    assert_eq!(b.iter().map(|x| x.id).collect::<Vec<_>>(), BadgeId::ALL);
    assert!(b.iter().all(|x| x.earned_at.is_none()));
    assert_eq!(of(&b, FirstNote).note, "0 of 1");
    assert_eq!(of(&b, LongDay).note, format!("best {}", long_duration(0)));
    assert_eq!(of(&b, Plays1000).note, "0 of 1,000");
}

#[test]
fn short_listens_do_not_count() {
    assert!(
        of(
            &badges_of(&[row_of(at(2027, 3, 1, 12, 0), "a", 29, "Artist a")]),
            FirstNote
        )
        .earned_at
        .is_none()
    );
    let b = badges_of(&[row_of(at(2027, 3, 1, 12, 0), "a", 30, "Artist a")]);
    let b = of(&b, FirstNote);
    assert_eq!(b.earned_at, Some(at(2027, 3, 1, 12, 0)));
    assert_eq!(b.song.as_ref().unwrap().id.0, "a");
}

#[test]
fn night_owl_crosses_midnight() {
    let late = minutes(23, 30, 50, 1);
    let after = minutes(2, 0, 50, 2);
    let rows: Vec<_> = late.iter().chain(&after).cloned().chain(minutes(5, 0, 10, 1)).collect();
    let b = badges_of(&rows);
    let b = of(&b, NightOwl);
    assert_eq!(b.earned_at, Some(after.last().unwrap().started_at));
    assert_eq!(b.progress, 100);
    let rows: Vec<_> = late.iter().cloned().chain(minutes(5, 0, 60, 1)).collect();
    assert!(of(&badges_of(&rows), NightOwl).earned_at.is_none());
}

#[test]
fn early_bird_window() {
    let rows = [
        row(at(2027, 3, 1, 5, 0)),
        row(at(2027, 3, 1, 7, 59)),
        row(at(2027, 3, 1, 8, 0)),
    ];
    assert_eq!(of(&badges_of(&rows), EarlyBird).note, "2 of 100");
}

#[test]
fn week_run() {
    let week: Vec<_> = (1..=7).map(|d| row(at(2027, 3, d, 12, 0))).collect();
    let b = badges_of(&week);
    assert_eq!(of(&b, Week).earned_at, Some(at(2027, 3, 7, 12, 0)));
    assert!(of(&b, Month).earned_at.is_none());
    let gap: Vec<_> = [1, 2, 3, 5, 6, 7].iter().map(|d| row(at(2027, 3, *d, 12, 0))).collect();
    let b = badges_of(&gap);
    assert!(of(&b, Week).earned_at.is_none());
    assert_eq!(of(&b, Week).note, "3 of 7 days");
}

#[test]
fn on_repeat_names_the_song() {
    let rows = minutes(10, 0, 50, 1);
    let b = badges_of(&rows);
    let b = of(&b, OnRepeat);
    assert_eq!(b.song.as_ref().unwrap().id.0, "a");
    assert_eq!(b.earned_at, Some(rows.last().unwrap().started_at));
}

#[test]
fn long_day_sums_one_day() {
    let hourly = |split: bool| -> Vec<ListenRow> {
        (0..8i8)
            .map(|i| {
                row_of(
                    at(2027, 3, 1 + if split { i / 4 } else { 0 }, i, 0),
                    "a",
                    3600,
                    "Artist a",
                )
            })
            .collect()
    };
    assert!(of(&badges_of(&hourly(false)), LongDay).earned_at.is_some());
    let b = badges_of(&hourly(true));
    assert!(of(&b, LongDay).earned_at.is_none());
    assert_eq!(of(&b, LongDay).note, "best 4 h 0 min");
}

#[test]
fn fresh_ears_per_month() {
    let songs = |m: i8, from: usize, n: usize| -> Vec<ListenRow> {
        (0..n)
            .map(|i| id_row(at(2027, m, 1, 10, 0) + i as i64, &format!("s{}", from + i)))
            .collect()
    };
    assert!(of(&badges_of(&songs(3, 0, 50)), FreshEars).earned_at.is_some());
    let split: Vec<_> = songs(3, 0, 30).into_iter().chain(songs(4, 30, 30)).collect();
    assert!(of(&badges_of(&split), FreshEars).earned_at.is_none());
    assert_eq!(of(&badges_of(&songs(3, 0, 30)), FreshEars).note, "30 this month");
}

#[test]
fn explorer_counts_clean_artists() {
    let rows = [
        row_of(at(2027, 3, 1, 12, 0), "a", 60, "X - Topic"),
        row_of(at(2027, 3, 1, 13, 0), "b", 60, "X"),
    ];
    assert_eq!(of(&badges_of(&rows), Explorer).note, "1 of 100");
}

#[test]
fn collector_and_playlist_dates() {
    let saved: Vec<i64> = (1..=100).map(|i| i * 10).rev().collect();
    let lists: Vec<i64> = (1..=5).map(|i| i * 7).collect();
    let b = badges(&[], &saved, &lists, now(), &utc());
    assert_eq!(of(&b, Collector).earned_at, Some(1000));
    assert_eq!(of(&b, PlaylistMaker).earned_at, Some(35));
}

#[test]
fn twenty_nine_badges_in_order_with_tiers() {
    let b = badges_of(&[]);
    assert_eq!(b.len(), 29);
    assert_eq!(Month.tier(), Tier::Rare);
    assert_eq!(Plays1000.tier(), Tier::Rare);
    assert_eq!(BadgeId::ALL.iter().filter(|i| i.riddle().is_some()).count(), 7);
    assert_eq!(LeapDay.tier(), Tier::Legendary);
    assert_eq!(of(&b, TurnOfDay).note, "Be there when the day turns over.");
    assert_eq!(Plays10000.name(), "PLAYS_10000");
    assert_eq!(Plays10000.art(), "10000_plays");
    assert_eq!(Tier::Rare.label(), "Rare");
}

#[test]
fn turn_of_the_day_crosses_midnight_in_zone() {
    let jakarta = TimeZone::get("Asia/Jakarta").unwrap();
    let local = |h, m| at_in(&jakarta, 2027, 3, 1, h, m);
    let run = |r: ListenRow, tz: &TimeZone| badges(&[r], &[], &[], now(), tz);
    let at_2358 = row_of(local(23, 58), "a", 180, "Artist a");
    assert!(of(&run(at_2358.clone(), &jakarta), TurnOfDay).earned_at.is_some());
    assert!(
        of(&run(row_of(local(23, 50), "a", 60, "Artist a"), &jakarta), TurnOfDay)
            .earned_at
            .is_none()
    );
    // the same instant is 16:58 in UTC: no midnight there
    assert!(of(&run(at_2358, &utc()), TurnOfDay).earned_at.is_none());
}

#[test]
fn right_on_the_day_matches_the_weekday_word() {
    let friday = |d| badges_of(&[full(at(2027, 3, d, 12, 0), "f", 60, "A", "Friday I'm in Love", 200)]);
    assert!(of(&friday(5), RightOnDay).earned_at.is_some());
    assert!(of(&friday(4), RightOnDay).earned_at.is_none());
    let b = badges_of(&[full(at(2027, 3, 5, 12, 0), "f", 60, "A", "Fridays", 200)]);
    assert!(of(&b, RightOnDay).earned_at.is_none());
}

#[test]
fn a_to_z_needs_every_letter() {
    let mut rows: Vec<_> = ('A'..='Y')
        .enumerate()
        .map(|(i, c)| row_of(at(2027, 3, 1, 12, 0) + i as i64, &format!("s{c}"), 60, &format!("{c}x")))
        .collect();
    let b = badges_of(&rows);
    assert_eq!(of(&b, AToZ).progress, 25);
    assert!(of(&b, AToZ).earned_at.is_none());
    rows.push(row_of(at(2027, 3, 2, 12, 0), "sZ", 60, "zed"));
    assert!(of(&badges_of(&rows), AToZ).earned_at.is_some());
}

#[test]
fn that_one_song_ten_times_in_one_day() {
    assert!(of(&badges_of(&minutes(10, 0, 10, 1)), ThatOneSong).earned_at.is_some());
    let split: Vec<_> = minutes(10, 0, 5, 1).into_iter().chain(minutes(10, 0, 5, 2)).collect();
    assert!(of(&badges_of(&split), ThatOneSong).earned_at.is_none());
}

#[test]
fn patient_ear_needs_the_end() {
    let go = |seconds, duration| badges_of(&[full(at(2027, 3, 1, 12, 0), "l", seconds, "A", "Long", duration)]);
    assert!(of(&go(596, 600), PatientEar).earned_at.is_some());
    assert!(of(&go(590, 600), PatientEar).earned_at.is_none());
    assert!(of(&go(599, 599), PatientEar).earned_at.is_none());
}

#[test]
fn comeback_after_thirty_days() {
    let go = |m2, d2| badges_of(&[row(at(2027, 1, 1, 12, 0)), row(at(2027, m2, d2, 12, 0))]);
    assert!(of(&go(2, 1), Comeback).earned_at.is_some());
    assert!(of(&go(1, 31), Comeback).earned_at.is_none());
}

#[test]
fn leap_day() {
    assert_eq!(
        of(&badges_of(&[row(at(2028, 2, 29, 12, 0))]), LeapDay).earned_at,
        Some(at(2028, 2, 29, 12, 0))
    );
    assert!(
        of(&badges_of(&[row(at(2027, 3, 1, 12, 0))]), LeapDay)
            .earned_at
            .is_none()
    );
}

#[test]
fn first_of_the_year() {
    assert!(
        of(&badges_of(&[row(at(2028, 1, 1, 0, 4))]), FirstOfYear)
            .earned_at
            .is_some()
    );
    assert!(
        of(&badges_of(&[row(at(2028, 1, 1, 0, 6))]), FirstOfYear)
            .earned_at
            .is_none()
    );
    let note = |m, d| {
        of(&badges(&[], &[], &[], at(2026, m, d, 12, 0), &utc()), FirstOfYear)
            .note
            .clone()
    };
    assert_eq!(note(12, 16), "Next chance 1 Jan, in 16 days");
    assert_eq!(note(12, 31), "Next chance 1 Jan, tomorrow");
}

#[test]
fn completionist_needs_the_other_28() {
    let mut rows = vec![row(at(2027, 10, 1, 12, 0))];
    let start = date(2027, 12, 1);
    for d in 0..400i32 {
        for j in 0..25i32 {
            let day = start.checked_add(jiff::Span::new().days(d)).unwrap();
            let t = at(
                day.year(),
                day.month(),
                day.day(),
                (j % 24) as i8,
                if j == 24 { 30 } else { 0 },
            );
            let k = d * 25 + j;
            let artist = if j == 1 {
                "Loyal".to_string()
            } else {
                format!("{}rtist{k}", (b'A' + (k % 26) as u8) as char)
            };
            let id = if j == 0 && d < 200 {
                "rep".to_string()
            } else {
                format!("s{k}")
            };
            rows.push(row_of(t, &id, 60, &artist));
        }
    }
    rows.extend(minutes(12, 5, 10, 1).into_iter().map(|mut r| {
        r.started_at += 300 * 24 * 3600 * 1000;
        r
    }));
    rows.extend((0..8i8).map(|i| row_of(at(2028, 3, 3, i, 10), &format!("long{i}"), 3600, "Artist long")));
    rows.push(row_of(at(2028, 3, 4, 23, 58), "midnight", 180, "Artist midnight"));
    rows.push(full(at(2028, 3, 3, 12, 10), "fri", 60, "Artist fri", "Friday", 200));
    rows.push(full(
        at(2028, 3, 3, 12, 20),
        "slow",
        600,
        "Artist slow",
        "Song slow",
        600,
    ));
    let saved: Vec<i64> = (1..=100).collect();
    let lists: Vec<i64> = (1..=5).collect();
    let end = at(2029, 1, 10, 12, 0);
    let all = badges(&rows, &saved, &lists, end, &utc());
    let others: Vec<_> = all.iter().filter(|b| b.id != Completionist).collect();
    let unearned: Vec<_> = others.iter().filter(|b| b.earned_at.is_none()).map(|b| b.id).collect();
    assert!(unearned.is_empty(), "{unearned:?}");
    assert_eq!(
        of(&all, Completionist).earned_at,
        others.iter().map(|b| b.earned_at.unwrap()).max()
    );
    let missing = badges(&rows, &saved[..99], &lists, end, &utc());
    let missing = of(&missing, Completionist);
    assert!(missing.earned_at.is_none());
    assert_eq!(missing.progress, 27);
}

#[test]
fn missing_song_row_is_skipped() {
    let mut r = row(at(2028, 2, 29, 12, 0));
    r.song = None;
    let b = badges_of(&[r]);
    assert!(of(&b, LeapDay).earned_at.is_some());
    assert!(of(&b, FirstNote).earned_at.is_some());
    assert_eq!(of(&b, Explorer).progress, 0);
    assert_eq!(of(&b, AToZ).progress, 0);
}

#[test]
fn single_listen_today() {
    let b = badges_of(&[row_of(now(), "a", 40, "Artist a")]);
    assert!(of(&b, FirstNote).earned_at.is_some());
    assert_eq!(of(&b, OneYear).note, "0 of 365 days");
}

fn set(v: &[&str]) -> BTreeSet<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn joined(n: &BadgeNews) -> String {
    n.seen.iter().cloned().collect::<Vec<_>>().join(",")
}

#[test]
fn first_run_sees_old_badges_silently() {
    let n = badge_news(&[FirstNote, Week, LoyalFan, WorldTour], None);
    assert!(n.shows.is_empty());
    assert_eq!(n.summary, [WorldTour, LoyalFan]);
    assert_eq!(n.seen, set(&["FIRST_NOTE", "WEEK", "LOYAL_FAN", "WORLD_TOUR"]));
}

#[test]
fn first_run_with_one_new_badge_is_a_full_show() {
    let n = badge_news(&[FirstNote, LoyalFan], None);
    assert_eq!(n.shows, [LoyalFan]);
    assert!(n.summary.is_empty());
}

#[test]
fn after_restore_everything_earned_is_seen() {
    let n = badge_news(&[FirstNote, LoyalFan, LeapDay], Some(BADGES_SEEN_ALL));
    assert!(n.shows.is_empty() && n.summary.is_empty());
    assert_eq!(n.seen, set(&["FIRST_NOTE", "LOYAL_FAN", "LEAP_DAY"]));
    assert_eq!(badge_news(&[FirstNote, Week], Some(&joined(&n))).shows, [Week]);
}

#[test]
fn new_badges_rarest_first() {
    let n = badge_news(&[FirstNote, LoyalFan, HeavyRotation, LeapDay], Some("FIRST_NOTE"));
    assert_eq!(n.shows, [LeapDay, HeavyRotation, LoyalFan]);
}

#[test]
fn mark_seen_before_showing() {
    let n = badge_news(&[FirstNote, Week, Comeback], Some("FIRST_NOTE"));
    assert!(n.shows.iter().all(|s| n.seen.contains(s.name())));
    assert!(
        badge_news(&[FirstNote, Week, Comeback], Some(&joined(&n)))
            .shows
            .is_empty()
    );
}

#[test]
fn later_shows_stay_unseen_until_they_start() {
    let earned = [FirstNote, Week, Comeback];
    let (now, items) = badge_news(&earned, Some("FIRST_NOTE")).plan(Some("FIRST_NOTE"), &HashSet::new());
    assert_eq!(now.as_deref(), Some("FIRST_NOTE"));
    assert_eq!(
        items.iter().map(|i| i.ids.clone()).collect::<Vec<_>>(),
        [vec![Comeback], vec![Week]]
    );
    let after_first = seen_with(now.as_deref(), &items[0].seen_at_start);
    assert_eq!(after_first, "COMEBACK,FIRST_NOTE");
    assert_eq!(badge_news(&earned, Some(&after_first)).shows, [Week]);
}

#[test]
fn waiting_badges_are_not_queued_twice() {
    let waiting = HashSet::from([Week]);
    let (_, items) = badge_news(&[FirstNote, Week, Comeback], Some("FIRST_NOTE")).plan(Some("FIRST_NOTE"), &waiting);
    assert_eq!(
        items.iter().map(|i| i.ids.clone()).collect::<Vec<_>>(),
        [vec![Comeback]]
    );
}

#[test]
fn first_run_summary_stores_old_badges_when_it_starts() {
    let earned = [FirstNote, Week, LoyalFan, WorldTour];
    let (now, items) = badge_news(&earned, None).plan(None, &HashSet::new());
    assert_eq!(now, None);
    let after = seen_with(None, &items[0].seen_at_start);
    assert!(badge_news(&earned, Some(&after)).shows.is_empty());
    let (quiet, none) = badge_news(&[FirstNote], None).plan(None, &HashSet::new());
    assert_eq!(quiet.as_deref(), Some("FIRST_NOTE"));
    assert!(none.is_empty());
}
