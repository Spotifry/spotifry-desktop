//! In-memory sources so UI and player lanes can run without a network.

use crate::{
    ArtistPage, Catalog, Lyrics, LyricsLookup, PageContent, PageLink, RadioLookup, ResolveRequest, Result, SearchType,
    Song, SongId, SourceError, Stream, Streams, Suggestions, Track,
};
use model::RadioStation;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Default)]
pub struct FakeSources {
    pub tracks: Vec<Track>,
    /// By url.
    pub pages: HashMap<String, PageContent>,
    /// By url.
    pub artists: HashMap<String, ArtistPage>,
    /// By song id.
    pub streams: HashMap<String, Stream>,
    /// By song id.
    pub lyrics: HashMap<String, Lyrics>,
    pub stations: Vec<RadioStation>,
    /// Makes every fallible call fail with this.
    pub fail: Option<SourceError>,
    /// Slept before every answer, so screens can show their loading state.
    pub delay_ms: u64,
    cache: Mutex<HashMap<SongId, Stream>>,
}

fn matches(query: &str, hay: &[&str]) -> bool {
    let hay = hay.join(" ").to_lowercase();
    query.to_lowercase().split_whitespace().all(|w| hay.contains(w))
}

fn track_matches(q: &str, t: &Track) -> bool {
    matches(q, &[&t.song.title, &t.song.artist, t.album.as_deref().unwrap_or("")])
}

fn link(kind: SearchType, url: &str, name: &str, by: &str, songs: u32) -> PageLink {
    PageLink {
        kind,
        url: url.into(),
        name: name.into(),
        by: by.into(),
        thumbnail_url: None,
        songs: Some(songs),
        year: Some(2016),
    }
}

impl FakeSources {
    async fn answer(&self) -> Result<()> {
        if self.delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
        }
        self.fail.clone().map_or(Ok(()), Err)
    }

    pub fn sample() -> Self {
        let mk = |id: &str, title: &str, secs: u32| Track {
            song: Song {
                id: SongId(id.into()),
                title: title.into(),
                artist: "Frank Ocean".into(),
                duration_sec: secs,
                thumbnail_url: None,
                saved_at: None,
                file_path: None,
                thumb_path: None,
                album: Some("Blonde".into()),
            },
            album: Some("Blonde".into()),
            is_video: false,
        };
        let tracks = vec![
            mk("fake-nights", "Nights", 307),
            mk("fake-ivy", "Ivy", 249),
            mk("fake-pink", "Pink + White", 184),
        ];
        let album_url = "https://www.youtube.com/playlist?list=blonde";
        let page = |name: &str, kind: &str| PageContent {
            name: name.into(),
            by: "Frank Ocean".into(),
            kind: kind.into(),
            year: Some(2016),
            thumbnail_url: None,
            songs: tracks.clone(),
        };
        let pages = HashMap::from([
            (album_url.to_string(), page("Blonde", "Album")),
            (
                "https://www.youtube.com/playlist?list=essentials".into(),
                page("Frank Ocean essentials", "Playlist"),
            ),
            (
                "https://www.youtube.com/playlist?list=nights".into(),
                page("Nights", "Single"),
            ),
        ]);
        let artist = |url: &str, name: &str| {
            (
                url.to_string(),
                ArtistPage {
                    link: link(SearchType::Artists, url, name, "", 3),
                    photo_url: None,
                    songs_total: Some(3),
                    top_songs: tracks.clone(),
                    all_songs: None,
                    albums: vec![link(SearchType::Albums, album_url, "Blonde", name, 3)],
                    singles: vec![],
                    videos: vec![],
                    fans_also_like: vec![],
                },
            )
        };
        let artists = HashMap::from([
            artist("https://www.youtube.com/channel/UCfrank", "Frank Ocean"),
            artist("https://www.youtube.com/channel/UCtyler", "Tyler, the Creator"),
            artist("https://www.youtube.com/channel/UClacy", "Steve Lacy"),
        ]);
        let streams = tracks
            .iter()
            .map(|t| {
                let id = t.song.id.0.clone();
                let s = Stream {
                    url: format!("https://example.invalid/{id}.m4a"),
                    mime: "audio/mp4".into(),
                    bitrate: Some(128),
                    sample_rate: Some(44100),
                    headers: vec![],
                    origin: "fake".into(),
                    expires_at: None,
                };
                (id, s)
            })
            .collect();
        let lyrics = tracks
            .iter()
            .map(|t| {
                (
                    t.song.id.0.clone(),
                    Lyrics::Plain(vec![format!("{} (fake lyrics)", t.song.title)]),
                )
            })
            .collect();
        let stations = vec![RadioStation {
            uuid: "fake-prambors".into(),
            name: "Prambors FM".into(),
            url: "https://example.invalid/prambors".into(),
            logo: None,
            country: "ID".into(),
            tags: "pop".into(),
            codec: "MP3".into(),
            bitrate: 128,
        }];
        Self {
            tracks,
            pages,
            artists,
            streams,
            lyrics,
            stations,
            ..Default::default()
        }
    }
}

#[async_trait::async_trait]
impl Catalog for FakeSources {
    async fn search(&self, query: &str, kind: SearchType) -> Result<Vec<Track>> {
        self.answer().await?;
        let video = kind == SearchType::Videos;
        Ok(self
            .tracks
            .iter()
            .filter(|t| t.is_video == video && track_matches(query, t))
            .cloned()
            .collect())
    }

    async fn search_pages(&self, query: &str, kind: SearchType) -> Result<Vec<PageLink>> {
        self.answer().await?;
        let mut out: Vec<PageLink> = match kind {
            SearchType::Artists => self.artists.values().map(|a| a.link.clone()).collect(),
            SearchType::Albums | SearchType::Playlists => self
                .pages
                .iter()
                .filter(|(_, p)| (p.kind == "Playlist") == (kind == SearchType::Playlists))
                .map(|(u, p)| link(kind, u, &p.name, &p.by, p.songs.len() as u32))
                .collect(),
            _ => vec![],
        };
        out.retain(|l| matches(query, &[&l.name, &l.by]));
        out.sort_by(|a, b| a.url.cmp(&b.url));
        Ok(out)
    }

    async fn suggestions(&self, query: &str) -> Suggestions {
        if self.answer().await.is_err() || query.trim().is_empty() {
            return Suggestions::default();
        }
        let songs: Vec<Song> = self
            .tracks
            .iter()
            .filter(|t| track_matches(query, t))
            .map(|t| t.song.clone())
            .collect();
        Suggestions {
            words: songs.iter().map(|s| s.title.to_lowercase()).collect(),
            songs,
            ..Default::default()
        }
    }

    async fn page(&self, link: &PageLink) -> Result<PageContent> {
        self.answer().await?;
        self.pages.get(&link.url).cloned().ok_or(SourceError::NotFound)
    }

    async fn artist(&self, link: &PageLink) -> Result<ArtistPage> {
        self.answer().await?;
        self.artists.get(&link.url).cloned().ok_or(SourceError::NotFound)
    }

    async fn playable_songs(&self, link: &PageLink) -> Result<usize> {
        Ok(self.page(link).await?.songs.len())
    }

    async fn related(&self, song: &Song) -> Result<Vec<Song>> {
        self.answer().await?;
        Ok(self
            .tracks
            .iter()
            .filter(|t| t.song.id != song.id)
            .map(|t| t.song.clone())
            .collect())
    }
}

#[async_trait::async_trait]
impl Streams for FakeSources {
    async fn get(&self, song: &Song, _req: ResolveRequest) -> Result<Stream> {
        self.answer().await?;
        if song.id.is_local() {
            return Err(SourceError::NotNetwork);
        }
        let s = self.streams.get(&song.id.0).cloned();
        let s = s
            .or_else(|| self.known(&song.id))
            .ok_or_else(|| SourceError::NoAudio(format!("no audio for {}", song.title)))?;
        self.put(&song.id, s.clone());
        Ok(s)
    }

    async fn prefetch(&self, song: &Song, _low: bool) {
        let _ = Streams::get(self, song, ResolveRequest::default()).await;
    }

    fn warm(&self, _songs: Vec<Song>, _low: bool) {}

    async fn find_better(&self, _song: &Song, _than: Option<&str>) -> Option<Stream> {
        None
    }

    fn put(&self, id: &SongId, stream: Stream) {
        self.cache.lock().unwrap().insert(id.clone(), stream);
    }

    fn known(&self, id: &SongId) -> Option<Stream> {
        self.cache.lock().unwrap().get(id).cloned()
    }

    fn known_kbps(&self, id: &SongId, origin: Option<&str>) -> Option<u32> {
        self.known(id)
            .filter(|s| origin.is_none_or(|o| s.origin == o))
            .and_then(|s| s.bitrate)
    }

    fn known_origin(&self, id: &SongId) -> Option<String> {
        self.known(id).map(|s| s.origin)
    }

    fn invalidate(&self, id: &SongId) {
        self.cache.lock().unwrap().remove(id);
    }

    fn clear(&self) {
        self.cache.lock().unwrap().clear();
    }

    fn best_rank(&self) -> u8 {
        1
    }
}

#[async_trait::async_trait]
impl LyricsLookup for FakeSources {
    async fn get(&self, song: &Song, _pick: Option<&str>) -> Result<Option<Lyrics>> {
        self.answer().await?;
        Ok(self.lyrics.get(&song.id.0).cloned())
    }

    async fn from_source(&self, song: &Song, _source: &str) -> Option<Lyrics> {
        LyricsLookup::get(self, song, None).await.ok().flatten()
    }

    fn enabled_sources(&self) -> Vec<&'static str> {
        vec!["fake"]
    }
}

#[async_trait::async_trait]
impl RadioLookup for FakeSources {
    async fn search(&self, name: &str, country_code: &str, tag: &str, limit: u32) -> Result<Vec<RadioStation>> {
        self.answer().await?;
        Ok(self
            .stations
            .iter()
            .filter(|s| {
                s.name.to_lowercase().contains(&name.to_lowercase())
                    && (country_code.is_empty() || s.country.eq_ignore_ascii_case(country_code))
                    && s.tags.to_lowercase().contains(&tag.to_lowercase())
            })
            .take(limit as usize)
            .cloned()
            .collect())
    }

    async fn click(&self, _uuid: &str) {}
}
