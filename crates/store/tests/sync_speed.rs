//! Times a sync of an ordinary and of a very large library. Run by hand:
//! `cargo test --release -p store --test sync_speed -- --ignored --nocapture`

use rusqlite::params;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use store::*;

const PHONE: &str = "a1a1";
const PC: &str = "d0d0";

struct Size {
    songs: usize,
    playlists: usize,
    in_each: usize,
    listens: usize,
}

const ORDINARY: Size = Size {
    songs: 2_000,
    playlists: 30,
    in_each: 100,
    listens: 10_000,
};
const VERY_LARGE: Size = Size {
    songs: 20_000,
    playlists: 300,
    in_each: 200,
    listens: 100_000,
};

impl Size {
    fn song(&self, n: usize) -> String {
        format!("song{:07}", n % self.songs)
    }
}

/// `skip` leaves out the first songs, playlists and listens, so the two devices differ a little.
fn device(dir: &tempfile::TempDir, size: &Size, skip: usize) -> Store {
    let song = |n| size.song(n);
    let store = Store::open(DataPaths::at(dir.path().to_path_buf())).unwrap();
    let mut sql = rusqlite::Connection::open(store.paths.music_db()).unwrap();
    let tx = sql.transaction().unwrap();
    for n in 0..size.songs {
        let saved = (n >= skip).then(|| format!("/music/{n}.m4a"));
        tx.execute(
            "INSERT INTO songs (id,title,artist,durationSec,thumbnailUrl,savedAt,filePath) VALUES (?,?,?,200,?,?,?)",
            params![
                song(n),
                format!("A song title of usual length {n}"),
                format!("Artist {}", n % 2000),
                format!("https://lh3.example.com/a-usual-cover-address-of-some-length-{n}=w226-h226"),
                n as i64,
                saved
            ],
        )
        .unwrap();
        tx.execute("INSERT INTO plays VALUES (?,?,?)", params![song(n), 5, 1000 + n as i64])
            .unwrap();
    }
    for p in skip.min(3)..size.playlists {
        tx.execute(
            "INSERT INTO playlists (id, name, createdAt) VALUES (?,?,1)",
            params![p as i64 + 1, format!("Playlist {p}")],
        )
        .unwrap();
        for i in 0..size.in_each {
            tx.execute(
                "INSERT INTO playlist_songs (playlistId, songId, position, addedAt) VALUES (?,?,?,?)",
                params![
                    p as i64 + 1,
                    song(p * 61 + i),
                    i as i64,
                    1_700_000_000_000i64 + i as i64
                ],
            )
            .unwrap();
        }
    }
    for n in skip..size.listens {
        tx.execute(
            "INSERT INTO listens (startedAt, songId, secondsHeard, skipped) VALUES (?,?,120,0)",
            params![1_600_000_000_000i64 + n as i64 * 60_000, song(n * 7)],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    store
}

/// The time `f` takes, and the longest another reader waits meanwhile: it asks over and over, as the screens would.
fn timed<T>(what: &str, s: &Store, f: impl FnOnce() -> T) -> T {
    let stop = AtomicBool::new(false);
    std::thread::scope(|t| {
        let reader = t.spawn(|| {
            let mut longest = 0.0f64;
            while !stop.load(Relaxed) {
                let start = Instant::now();
                s.db.note("song0000001").unwrap();
                longest = longest.max(start.elapsed().as_secs_f64() * 1000.0);
                std::thread::sleep(Duration::from_millis(1));
            }
            longest
        });
        std::thread::sleep(Duration::from_millis(20));
        let start = Instant::now();
        let out = f();
        let took = start.elapsed().as_secs_f64() * 1000.0;
        stop.store(true, Relaxed);
        println!("{what}: {took:.0} ms, longest wait {:.0} ms", reader.join().unwrap());
        out
    })
}

fn sync(what: &str, phone: &Store, pc: &Store) {
    let out = phone.sync_send(PC, false).unwrap();
    let message = serde_json::to_string(&out.changes).unwrap();
    println!("{what}: the phone sends {:.1} MB", message.len() as f64 / 1e6);
    let (id, changes) = (out.sync_id.clone(), out.changes.clone());
    let plan = timed(&format!("{what} plan"), pc, || {
        pc.sync_plan(PHONE, id.as_deref(), changes, None, 5).unwrap()
    });
    let Plan::Apply(r) = plan else { panic!("{plan:?}") };
    phone.sync_receive(PC, (*r).clone(), out).unwrap();
    phone.sync_done(PC, &r.sync_id, 5).unwrap();
    timed(&format!("{what} done"), pc, || {
        pc.sync_done(PHONE, &r.sync_id, 5).unwrap()
    });
}

fn measure(size: &Size, skip: usize) {
    // on a real disk: /tmp is often memory
    let dir = || tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let dirs = [dir(), dir()];
    let (phone, pc) = (device(&dirs[0], size, 0), device(&dirs[1], size, skip));
    phone.sync_add_peer(PC, "pc").unwrap();
    pc.sync_add_peer(PHONE, "Pixel").unwrap();
    sync("first", &phone, &pc);

    for round in ["first", "idle", "after a change"] {
        if round == "after a change" {
            pc.db.count_play(&size.song(9), 1_900_000).unwrap();
        }
        let (_, news) = timed(&format!("light check, {round}"), &pc, || pc.sync_news(PHONE).unwrap());
        assert_eq!(news, round == "after a change");
    }
    for i in 0..5 {
        phone.db.count_play(&size.song(i), 2_000_000).unwrap();
        pc.db
            .remove_from_playlist(model::PlaylistId(10), &size.song(9 * 61 + i))
            .unwrap();
    }
    sync("later", &phone, &pc);
}

#[test]
#[ignore = "only a release build says anything"]
fn an_ordinary_library() {
    measure(&ORDINARY, 50);
}

#[test]
#[ignore = "takes a while, and only a release build says anything"]
fn a_very_large_library() {
    measure(&VERY_LARGE, 500);
}
