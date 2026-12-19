use jiff::tz::TimeZone;
use std::collections::HashSet;
use store::{Store, fake, listening_stats, time_mixes};

const NOW: i64 = 1_766_000_000_000;

#[test]
fn seeded_store_looks_lived_in() {
    let s = fake::seeded(NOW);
    let songs = s.db.all_songs().unwrap();
    assert_eq!(songs.len(), 40);
    assert_eq!(songs.iter().map(|x| x.artist.clone()).collect::<HashSet<_>>().len(), 12);
    assert!(
        songs
            .iter()
            .all(|x| (150..=420).contains(&x.duration_sec) && x.thumbnail_url.is_none())
    );
    assert!(songs.iter().any(|x| x.id.0 == "fake00") && songs.iter().any(|x| x.id.0 == "fake39"));
    assert_eq!(s.db.saved_count().unwrap(), 10);
    assert!(s.db.saved_songs().unwrap().iter().all(|x| x.saved_at.is_some()));

    let lists = s.db.playlists().unwrap();
    let names: Vec<_> = lists.iter().map(|p| p.playlist.name.as_str()).collect();
    for n in ["Road trip", "Late", "Focus", "Rain"] {
        assert!(names.contains(&n), "{n}");
    }
    assert!(lists.iter().all(|p| (6..=15).contains(&p.song_count)));
    assert_eq!(lists.iter().filter(|p| p.playlist.cover.is_some()).count(), 1);

    let rows = s.db.all_listens().unwrap();
    assert!(rows.len() >= 600);
    assert!(rows.iter().any(|r| r.skipped) && rows.iter().any(|r| r.seconds_heard < 30));
    assert!(
        rows.iter()
            .all(|r| r.started_at <= NOW && r.started_at > NOW - 91 * 86_400_000)
    );
    let tz = TimeZone::UTC;
    let hours: HashSet<_> = rows
        .iter()
        .map(|r| {
            jiff::Timestamp::from_millisecond(r.started_at)
                .unwrap()
                .to_zoned(tz.clone())
                .hour()
        })
        .collect();
    assert_eq!(hours.len(), 24);
    assert!(!s.db.all_plays().unwrap().is_empty());
    assert_eq!(s.db.recent().unwrap().len(), 20);

    assert_eq!(s.db.all_notes().unwrap().len(), 3);
    assert_eq!(s.recent_searches.list().len(), 3);
    let radio: serde_json::Value = serde_json::from_str(&s.radio_favourites.raw().unwrap()).unwrap();
    assert_eq!(radio.as_array().unwrap().len(), 2);
    assert_eq!(s.trims.get_string("fake00").as_deref(), Some("15000,"));
    assert_eq!(s.settings.name(), "Sam");
    assert_eq!(s.settings.accent().0, store::Accent::Ember);
    assert_eq!(s.prefs.get_int("fade_seconds", 0), 5);

    assert_eq!(listening_stats(&rows, NOW, &tz).unwrap().periods.len(), 3);
    assert!(time_mixes(&rows, &tz).len() >= 2);
}

#[test]
fn in_memory_is_empty() {
    let s = Store::in_memory();
    assert_eq!(s.db.all_songs().unwrap().len(), 0);
    assert!(s.db.all_playlists().unwrap().is_empty());
    assert!(!s.db.any_listens().unwrap());
    assert!(s.prefs.all().is_empty());
}
