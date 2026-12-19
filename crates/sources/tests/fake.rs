use sources::*;

#[tokio::test]
async fn search_filters_by_words() {
    let f = FakeSources::sample();
    let r = Catalog::search(&f, "ivy", SearchType::Songs).await.unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].song.title, "Ivy");
    assert_eq!(
        Catalog::search(&f, "frank ocean", SearchType::Songs)
            .await
            .unwrap()
            .len(),
        3
    );
}

#[tokio::test]
async fn fail_makes_every_call_fail() {
    let mut f = FakeSources::sample();
    f.fail = Some(SourceError::Network("x".into()));
    let e = SourceError::Network("x".into());
    assert_eq!(Catalog::search(&f, "ivy", SearchType::Songs).await, Err(e.clone()));
    let song = f.tracks[0].song.clone();
    assert_eq!(Streams::get(&f, &song, ResolveRequest::default()).await, Err(e.clone()));
    assert_eq!(LyricsLookup::get(&f, &song, None).await, Err(e));
    assert!(f.suggestions("ivy").await.is_empty());
}

#[tokio::test]
async fn get_returns_registered_stream() {
    let f = FakeSources::sample();
    let song = f.tracks[0].song.clone();
    let s = Streams::get(&f, &song, ResolveRequest::default()).await.unwrap();
    assert_eq!(s, f.streams[&song.id.0]);
    assert_eq!(f.known(&song.id), Some(s));
    f.invalidate(&song.id);
    assert_eq!(f.known(&song.id), None);
}

#[tokio::test]
async fn unknown_song_is_no_audio() {
    let f = FakeSources::sample();
    let mut song = f.tracks[0].song.clone();
    song.id = SongId("nope".into());
    assert!(matches!(
        Streams::get(&f, &song, ResolveRequest::default()).await,
        Err(SourceError::NoAudio(_))
    ));
}

#[tokio::test]
async fn radio_search_by_country() {
    let f = FakeSources::sample();
    let r = RadioLookup::search(&f, "", "ID", "", 10).await.unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].name, "Prambors FM");
    assert!(RadioLookup::search(&f, "", "US", "", 10).await.unwrap().is_empty());
}
