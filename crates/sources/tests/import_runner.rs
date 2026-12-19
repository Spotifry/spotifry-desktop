mod common;
use common::song;
use sources::imports::spotify::{SpotifyPlaylist, SpotifyTrack};
use sources::youtube::YouTubePlaylist;
use sources::{
    ArtistPage, Catalog, ImportSink, ImportSource, ImportState, PageContent, PageLink, PlaylistImport, Result,
    SearchType, Song, SourceError, Suggestions, Track,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::timeout;

#[derive(Default)]
struct Sink {
    /// playlist id -> (name, song ids)
    lists: Mutex<HashMap<i64, (String, Vec<String>)>>,
}

#[async_trait::async_trait]
impl ImportSink for Sink {
    async fn create_playlist(&self, name: &str) -> i64 {
        let mut l = self.lists.lock().unwrap();
        let id = l.len() as i64 + 1;
        l.insert(id, (name.into(), vec![]));
        id
    }
    async fn add_song(&self, playlist: i64, song: &Song) {
        self.lists
            .lock()
            .unwrap()
            .get_mut(&playlist)
            .unwrap()
            .1
            .push(song.id.0.clone());
    }
    async fn delete_playlist(&self, playlist: i64) {
        self.lists.lock().unwrap().remove(&playlist);
    }
}

impl Sink {
    fn names(&self) -> Vec<String> {
        let mut n: Vec<_> = self.lists.lock().unwrap().values().map(|l| l.0.clone()).collect();
        n.sort();
        n
    }
}

/// Searches answer a song named after the query's first word, except "Slow..." which waits on `gate`
/// and "Nope..." which finds nothing.
struct Fake {
    gate: Notify,
    delay_ms: u64,
    spotify: Mutex<Vec<Result<SpotifyPlaylist>>>,
    youtube: Result<YouTubePlaylist>,
}

#[async_trait::async_trait]
impl Catalog for Fake {
    async fn search(&self, query: &str, _kind: SearchType) -> Result<Vec<Track>> {
        if query.starts_with("Slow") {
            self.gate.notified().await;
        }
        if self.delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
        }
        if query.starts_with("Nope") {
            return Ok(vec![]);
        }
        let first = query.split(' ').next().unwrap();
        Ok(vec![Track {
            song: song(&format!("yt-{first}"), first, "A", 200),
            album: None,
            is_video: false,
        }])
    }
    async fn search_pages(&self, _: &str, _: SearchType) -> Result<Vec<PageLink>> {
        unimplemented!()
    }
    async fn suggestions(&self, _: &str) -> Suggestions {
        unimplemented!()
    }
    async fn page(&self, _: &PageLink) -> Result<PageContent> {
        unimplemented!()
    }
    async fn artist(&self, _: &PageLink) -> Result<ArtistPage> {
        unimplemented!()
    }
    async fn playable_songs(&self, _: &PageLink) -> Result<usize> {
        unimplemented!()
    }
    async fn related(&self, _: &Song) -> Result<Vec<Song>> {
        unimplemented!()
    }
}

#[async_trait::async_trait]
impl ImportSource for Fake {
    fn catalog(&self) -> &dyn Catalog {
        self
    }
    async fn spotify(&self, _: &str) -> Result<SpotifyPlaylist> {
        let next = {
            let mut q = self.spotify.lock().unwrap();
            (!q.is_empty()).then(|| q.remove(0))
        };
        match next {
            Some(r) => r,
            None => std::future::pending().await,
        }
    }
    async fn youtube(&self, _: &str) -> Result<YouTubePlaylist> {
        self.youtube.clone()
    }
}

fn tr(title: &str) -> SpotifyTrack {
    SpotifyTrack {
        title: title.into(),
        artist: "A".into(),
        duration_sec: 201,
    }
}

fn list(name: &str, titles: &[&str]) -> Result<SpotifyPlaylist> {
    Ok(SpotifyPlaylist {
        name: name.into(),
        tracks: titles.iter().map(|t| tr(t)).collect(),
    })
}

fn yt(songs: usize, skipped: usize, capped: bool) -> Result<YouTubePlaylist> {
    Ok(YouTubePlaylist {
        name: "Mix".into(),
        songs: (0..songs).map(|i| song(&format!("id{i}"), "t", "a", 100)).collect(),
        skipped,
        capped,
    })
}

fn setup(
    delay_ms: u64,
    spotify: Vec<Result<SpotifyPlaylist>>,
    youtube: Result<YouTubePlaylist>,
) -> (PlaylistImport, Arc<Sink>, Arc<Fake>) {
    let fake = Arc::new(Fake {
        gate: Notify::new(),
        delay_ms,
        spotify: Mutex::new(spotify),
        youtube,
    });
    let sink = Arc::new(Sink::default());
    let imp = PlaylistImport::with_source(fake.clone(), sink.clone(), tokio::runtime::Handle::current());
    (imp, sink, fake)
}

const SP: &str = "https://open.spotify.com/playlist/abc123";
const YT: &str = "https://www.youtube.com/playlist?list=PLabcdefghijklmnop";

async fn until(imp: &PlaylistImport, f: impl Fn(&ImportState) -> bool) -> ImportState {
    let mut rx = imp.state();
    timeout(Duration::from_secs(5), async {
        loop {
            let s = rx.borrow_and_update().clone();
            if f(&s) {
                return s;
            }
            rx.changed().await.unwrap();
        }
    })
    .await
    .expect("state never reached")
}

fn failed(m: &str) -> ImportState {
    ImportState::Failed { message: m.into() }
}

#[tokio::test]
async fn cancel_after_a_closed_import_keeps_the_earlier_playlist() {
    let first = list("kept", &["Found1", "Found2", "Found3", "Slow"]);
    let (imp, sink, _fake) = setup(0, vec![first], yt(1, 0, false));
    imp.start(SP);
    until(&imp, |s| matches!(s, ImportState::Running { done: 3, .. })).await;
    imp.close();
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(sink.names(), vec!["kept"]);

    imp.start("https://open.spotify.com/playlist/def456");
    until(&imp, |s| *s == ImportState::Opening).await;
    imp.cancel();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(sink.names(), vec!["kept"]);
}

#[tokio::test]
async fn close_with_nothing_added_removes_the_playlist() {
    let (imp, sink, _f) = setup(0, vec![list("empty", &["Slow1", "Slow2"])], yt(1, 0, false));
    imp.start(SP);
    until(&imp, |s| matches!(s, ImportState::Running { .. })).await;
    imp.close();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(sink.names().is_empty());
}

#[tokio::test]
async fn cancel_deletes_close_keeps() {
    let mk = || list("half", &["Found1", "Found2", "Found3", "Slow"]);
    let (imp, sink, _f) = setup(0, vec![mk(), mk()], yt(1, 0, false));
    imp.start(SP);
    until(&imp, |s| matches!(s, ImportState::Running { done: 3, .. })).await;
    imp.close();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(sink.names(), vec!["half"]);
    imp.start(SP);
    until(&imp, |s| matches!(s, ImportState::Running { done: 3, .. })).await;
    imp.cancel();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(sink.names(), vec!["half"]);
    assert_eq!(*imp.state().borrow(), ImportState::Closed);
}

#[tokio::test]
async fn bad_link_asks_again() {
    let (imp, _s, _f) = setup(0, vec![], yt(1, 0, false));
    imp.open();
    assert_eq!(*imp.state().borrow(), ImportState::Input { error: None });
    imp.start("hello");
    assert_eq!(
        *imp.state().borrow(),
        ImportState::Input {
            error: Some("That isn't a Spotify or YouTube playlist link".into())
        }
    );
    imp.retry();
    assert_eq!(*imp.state().borrow(), ImportState::Input { error: None });
}

#[tokio::test]
async fn spotify_failures_have_plain_messages() {
    let (imp, ..) = setup(0, vec![Err(SourceError::NotFound), list("x", &[])], yt(1, 0, false));
    imp.start(SP);
    until(&imp, |s| {
        *s == failed("Couldn't open that playlist. Check it's public and you're online.")
    })
    .await;
    imp.start(SP);
    until(&imp, |s| *s == failed("That playlist has no songs.")).await;
}

#[tokio::test]
async fn youtube_failures_have_plain_messages() {
    let (imp, ..) = setup(0, vec![], Err(SourceError::Refused("needs sign-in".into())));
    imp.start(YT);
    until(&imp, |s| {
        *s == failed("That playlist is private or needs sign-in. Only public playlists can be imported.")
    })
    .await;
    let (imp, ..) = setup(0, vec![], Err(SourceError::Network("x".into())));
    imp.start(YT);
    until(&imp, |s| {
        *s == failed("Couldn't open that playlist. Check it's public and you're online.")
    })
    .await;
    let (imp, ..) = setup(0, vec![], yt(0, 2, false));
    imp.start(YT);
    until(&imp, |s| *s == failed("That playlist has no songs.")).await;
}

#[tokio::test]
async fn youtube_songs_go_straight_in_with_a_note() {
    let (imp, sink, _f) = setup(0, vec![], yt(4, 3, true));
    imp.start(YT);
    let done = until(&imp, |s| matches!(s, ImportState::Done { .. })).await;
    assert_eq!(
        done,
        ImportState::Done {
            playlist_id: 1,
            name: "Mix".into(),
            added: 4,
            total: 7,
            missing: vec![],
            note: Some("3 skipped: unavailable or too long. Mixes never end, so only the first 500 were taken.".into()),
        }
    );
    assert_eq!(sink.lists.lock().unwrap()[&1].1, vec!["id0", "id1", "id2", "id3"]);
}

#[tokio::test]
async fn youtube_note() {
    let (imp, ..) = setup(0, vec![], yt(2, 0, false));
    imp.start(YT);
    let ImportState::Done { note, .. } = until(&imp, |s| matches!(s, ImportState::Done { .. })).await else {
        unreachable!()
    };
    assert_eq!(note, None);
    let (imp, ..) = setup(0, vec![], yt(2, 1, false));
    imp.start(YT);
    let ImportState::Done { note, .. } = until(&imp, |s| matches!(s, ImportState::Done { .. })).await else {
        unreachable!()
    };
    assert_eq!(note.as_deref(), Some("1 skipped: unavailable or too long."));
}

#[tokio::test]
async fn nothing_found_deletes_the_playlist() {
    let (imp, sink, _f) = setup(0, vec![list("gone", &["Nope1", "Nope2"])], yt(1, 0, false));
    imp.start(SP);
    until(&imp, |s| {
        *s == failed("None of the songs were found on YouTube. Check you're online, then try again.")
    })
    .await;
    assert!(sink.names().is_empty());
}

#[tokio::test]
async fn spotify_order_missing_and_recent() {
    let titles = ["A1", "Nope2", "A3", "A4", "A5", "A6", "A7"];
    let (imp, sink, _f) = setup(0, vec![list("L", &titles)], yt(1, 0, false));
    imp.start(SP);
    let done = until(&imp, |s| matches!(s, ImportState::Done { .. })).await;
    assert_eq!(
        done,
        ImportState::Done {
            playlist_id: 1,
            name: "L".into(),
            added: 6,
            total: 7,
            missing: vec![tr("Nope2")],
            note: None,
        }
    );
    assert_eq!(
        sink.lists.lock().unwrap()[&1].1,
        vec!["yt-A1", "yt-A3", "yt-A4", "yt-A5", "yt-A6", "yt-A7"]
    );
}

#[tokio::test(start_paused = true)]
async fn running_shows_five_newest_first_and_the_time_left() {
    let titles = ["T1", "T2", "T3", "T4", "T5", "T6"];
    let (imp, _s, _f) = setup(1000, vec![list("L", &titles)], yt(1, 0, false));
    imp.start(SP);
    let first = until(&imp, |s| matches!(s, ImportState::Running { done: 0, .. })).await;
    let ImportState::Running {
        seconds_left,
        recent,
        total,
        ..
    } = first
    else {
        unreachable!()
    };
    assert_eq!((seconds_left, total), (None, 6));
    assert_eq!(recent, vec![(tr("T3"), None), (tr("T2"), None), (tr("T1"), None)]);
    let second = until(&imp, |s| matches!(s, ImportState::Running { done: 3, .. })).await;
    let ImportState::Running {
        seconds_left, recent, ..
    } = second
    else {
        unreachable!()
    };
    // 1000 ms for 3 songs: 333 ms each, 3 left
    assert_eq!(seconds_left, Some(333 * 3 / 1000));
    assert_eq!(
        recent,
        vec![
            (tr("T6"), None),
            (tr("T5"), None),
            (tr("T4"), None),
            (tr("T3"), Some(true)),
            (tr("T2"), Some(true)),
        ]
    );
}

#[tokio::test]
async fn search_for_keeps_the_rest_as_leftover() {
    let (imp, _s, _f) = setup(0, vec![list("L", &["A1", "Nope2", "Nope3"])], yt(1, 0, false));
    let left = imp.leftover();
    imp.start(SP);
    until(&imp, |s| matches!(s, ImportState::Done { .. })).await;
    imp.search_for(&tr("Nope2"));
    assert_eq!(*imp.state().borrow(), ImportState::Closed);
    let ImportState::Done { missing, .. } = left.borrow().clone().unwrap() else {
        unreachable!()
    };
    assert_eq!(missing, vec![tr("Nope3")]);
    imp.review();
    let ImportState::Done { missing, .. } = imp.state().borrow().clone() else {
        panic!("not shown")
    };
    assert_eq!(missing, vec![tr("Nope3")]);
    // the last one leaves nothing over
    imp.search_for(&tr("Nope3"));
    assert_eq!(*left.borrow(), None);
}
