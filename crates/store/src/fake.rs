//! A made-up, lived-in library for building screens before real data is wired. No real person's data.

use crate::{Listen, Store};
use model::{PlaylistId, Song, SongId};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use std::path::PathBuf;

const DAY: i64 = 86_400_000;
const ARTISTS: [&str; 12] = [
    "Nova Lane",
    "The Quiet Hours",
    "Marlo Reyes",
    "Static Bloom",
    "Juniper Row",
    "Coastline Club",
    "Ivo Park",
    "Velvet Harbor",
    "Sunday Static",
    "Tala Moon",
    "Paper Kites Club",
    "Dune Radio",
];
const TITLES: [&str; 40] = [
    "Slow Lights",
    "Paper Planes",
    "Night Bus Home",
    "Golden Hour Loop",
    "Salt and Smoke",
    "Weekend Static",
    "Glass Rooms",
    "Window Seat",
    "Low Tide",
    "Cold Coffee",
    "Neon Rain",
    "Second Wind",
    "Hollow Streets",
    "Blue Hour",
    "Small Hours",
    "Long Way Round",
    "Loose Ends",
    "Warm Static",
    "Highway Hum",
    "Silver Lining Maybe",
    "Lantern",
    "Half Awake",
    "Quiet Fire",
    "Open Road Radio",
    "Tin Roof",
    "Moth to Lamp",
    "Afterglow",
    "Drift",
    "Sleepwalker",
    "Rooftop Season",
    "Undertow",
    "Pocket Sun",
    "Paper Moon",
    "Last Train Out",
    "Hush",
    "Fever Dream Cafe",
    "Rain on Tin",
    "Maps and Margins",
    "Spare Change",
    "Daylight Saving",
];

/// The same library every run for the same `now` (fixed seed 7).
pub fn seeded(now: i64) -> Store {
    let s = Store::in_memory();
    let mut rng = StdRng::seed_from_u64(7);

    let songs: Vec<Song> = (0..40)
        .map(|i| Song {
            id: SongId(format!("fake{i:02}")),
            title: TITLES[i].into(),
            artist: ARTISTS[i % 12].into(),
            duration_sec: rng.random_range(150..=420),
            thumbnail_url: None,
            saved_at: None,
            file_path: None,
            thumb_path: None,
            album: None,
        })
        .collect();
    for song in &songs {
        s.db.upsert_song(song).expect("fake song");
    }
    for (i, song) in songs.iter().enumerate().take(10) {
        let file: PathBuf = s.paths.songs_dir().join(format!("{}.m4a", song.id.0));
        s.db.mark_saved(&song.id.0, &file, None, now - (i as i64 + 1) * 3 * DAY)
            .expect("fake saved");
    }

    for (n, (name, size)) in [("Road trip", 15), ("Late", 9), ("Focus", 12), ("Rain", 6)]
        .into_iter()
        .enumerate()
    {
        let id: PlaylistId =
            s.db.create_playlist(name, now - (n as i64 + 20) * DAY)
                .expect("fake playlist");
        let mut pool: Vec<usize> = (0..40).collect();
        for k in 0..size {
            let pick = pool.swap_remove(rng.random_range(0..pool.len()));
            s.db.add_to_playlist(id, &songs[pick].id.0, now - (n as i64 + 20) * DAY + k * 60_000)
                .expect("fake playlist song");
        }
        if n == 0 {
            s.db.set_cover(id, Some("fake-cover.jpg")).expect("fake cover");
        }
    }

    // 8 listens a day for 90 days; the hour steps by 7 so every hour of the day shows up
    let mut listens = Vec::new();
    for n in 0..720i64 {
        let day = n / 8;
        let hours_back = day * 24 + (n * 7) % 24;
        let song = &songs[rng.random_range(0..40)];
        let skipped = rng.random_range(0..6) == 0;
        let seconds_heard = if skipped || rng.random_range(0..8) == 0 {
            rng.random_range(2..30)
        } else {
            song.duration_sec
        };
        listens.push(Listen {
            started_at: now - hours_back * 3_600_000 - rng.random_range(0..3_000_000) - n,
            song_id: song.id.clone(),
            seconds_heard,
            skipped,
        });
    }
    listens.sort_by_key(|l| l.started_at);
    for l in &listens {
        s.db.insert_listen(l).expect("fake listen");
        if l.seconds_heard >= crate::LISTEN_SEC {
            s.db.count_play(&l.song_id.0, l.started_at).expect("fake play");
        }
        let song = songs.iter().find(|x| x.id == l.song_id).expect("fake song");
        s.db.record_played(song, l.started_at).expect("fake history");
    }

    for (id, text) in [
        ("fake03", "Heard this on the night bus."),
        ("fake11", "Play loud."),
        ("fake25", "For the long drive."),
    ] {
        s.db.put_note(&crate::SongNote {
            song_id: SongId(id.into()),
            text: text.into(),
            edited_at: now - DAY,
        })
        .expect("fake note");
    }
    for q in ["nova lane", "rain", "slow lights"] {
        s.recent_searches.add(q);
    }
    s.radio_favourites.change(|l| {
        l.extend([
            serde_json::json!({"stationuuid": "fake-radio-1", "name": "Harbor FM", "url_resolved": "https://radio.example/harbor",
             "favicon": "", "country": "Norway", "tags": "chill,ambient", "codec": "MP3", "bitrate": 128}),
            serde_json::json!({"stationuuid": "fake-radio-2", "name": "Dune Radio One", "url_resolved": "https://radio.example/dune",
             "favicon": "", "country": "Chile", "tags": "indie,pop", "codec": "AAC", "bitrate": 96}),
        ]);
    });
    s.trims
        .edit()
        .put_string("fake00", Some("15000,"))
        .commit()
        .expect("fake trim");

    s.settings.set_name("Sam");
    s.settings.set_accent(crate::Accent::Ember, 0xFFFF_8A3D);
    s.prefs.edit().put_int("fade_seconds", 5).commit().expect("fake fade");
    s
}
