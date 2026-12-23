//! Times a sync of a very large library. Run by hand:
//! `cargo test --release -p store --test sync_speed -- --ignored --nocapture`

use rusqlite::params;
use std::time::Instant;
use store::*;

const PHONE: &str = "a1a1";
const PC: &str = "d0d0";
const SONGS: usize = 20_000;
const PLAYLISTS: usize = 300;
const IN_EACH: usize = 200;
const LISTENS: usize = 100_000;

fn song(n: usize) -> String {
    format!("song{:07}", n % SONGS)
}

/// 20,000 saved songs, 300 playlists of 200 songs, 100,000 listens. `skip` leaves out the first songs, playlists and
/// listens, so the two devices differ a little.
fn device(dir: &tempfile::TempDir, skip: usize) -> Store {
    let store = Store::open(DataPaths::at(dir.path().to_path_buf())).unwrap();
    let mut sql = rusqlite::Connection::open(store.paths.music_db()).unwrap();
    let tx = sql.transaction().unwrap();
    for n in 0..SONGS {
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
    for p in skip.min(3)..PLAYLISTS {
        tx.execute(
            "INSERT INTO playlists (id, name, createdAt) VALUES (?,?,1)",
            params![p as i64 + 1, format!("Playlist {p}")],
        )
        .unwrap();
        for i in 0..IN_EACH {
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
    for n in skip..LISTENS {
        tx.execute(
            "INSERT INTO listens (startedAt, songId, secondsHeard, skipped) VALUES (?,?,120,0)",
            params![1_600_000_000_000i64 + n as i64 * 60_000, song(n * 7)],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    store
}

fn timed<T>(what: &str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = f();
    println!("{what}: {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
    out
}

fn sync(what: &str, phone: &Store, pc: &Store) {
    let out = phone.sync_send(PC, false).unwrap();
    let message = serde_json::to_string(&out.changes).unwrap();
    println!("{what}: the phone sends {:.1} MB", message.len() as f64 / 1e6);
    let plan = timed(&format!("{what}: plan"), || {
        pc.sync_plan(PHONE, out.sync_id.as_deref(), out.changes.clone(), None, 5)
            .unwrap()
    });
    let Plan::Apply(r) = plan else { panic!("{plan:?}") };
    phone.sync_receive(PC, (*r).clone(), out).unwrap();
    phone.sync_done(PC, &r.sync_id, 5).unwrap();
    timed(&format!("{what}: done"), || pc.sync_done(PHONE, &r.sync_id, 5).unwrap());
}

#[test]
#[ignore = "takes a while, and only a release build says anything"]
fn a_very_large_library() {
    // on a real disk: /tmp is often memory
    let dir = || tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let dirs = [dir(), dir()];
    let (phone, pc) = (device(&dirs[0], 0), device(&dirs[1], 500));
    phone.sync_add_peer(PC, "pc").unwrap();
    pc.sync_add_peer(PHONE, "Pixel").unwrap();
    sync("first", &phone, &pc);

    for round in ["first", "idle", "after a change"] {
        if round == "after a change" {
            pc.db.count_play(&song(9), 1_900_000).unwrap();
        }
        // another thread asks for the lock over and over, as the screens would
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|t| {
            let ui = t.spawn(|| {
                let mut longest = 0.0f64;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    let start = Instant::now();
                    pc.db.note("song0000001").unwrap();
                    longest = longest.max(start.elapsed().as_secs_f64() * 1000.0);
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                longest
            });
            let (_, news) = timed(&format!("light check, {round}"), || pc.sync_news(PHONE).unwrap());
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            println!(
                "light check: news {news}, longest wait for the database {:.0} ms",
                ui.join().unwrap()
            );
        });
    }
    for i in 0..5 {
        phone.db.count_play(&song(i), 2_000_000).unwrap();
        pc.db
            .remove_from_playlist(model::PlaylistId(10), &song(9 * 61 + i))
            .unwrap();
    }
    sync("later", &phone, &pc);
}
