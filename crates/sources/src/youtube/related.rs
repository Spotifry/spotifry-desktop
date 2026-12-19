//! The facade: `resolve` with its fallbacks, `related` songs, and the rules that swap music videos for songs.

use super::links::is_youtube_id;
use super::parse::parse_next;
use super::player::now_ms;
use super::ytdlp::{find_ytdlp, resolve_ytdlp};
use super::{WEB_REMIX, YouTube};
use crate::text::{artist_for_lyrics, nearly_same_title, title_for_lyrics};
use crate::{
    ArtistPage, Catalog, PageContent, PageLink, Result, SearchType, Song, SourceError, Stream, Suggestions, Track,
};
use regex::Regex;
use serde_json::json;
use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::sync::Semaphore;

const SWAP_TIMEOUT: Duration = Duration::from_secs(4);
const SWAP_AT_ONCE: usize = 4;

static VIDEO_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bofficial\b|\bvideo\b|\bm/?v\b|\blyrics?\b|\bvisuali[sz]er\b|[|｜]").expect("valid regex")
});

/// The first search result that is the same song as `song` under another id: same title, about the same length, and
/// the same artist, since a cover often has the very same title and length.
pub fn copy_of(song: &Song, results: &[Track]) -> Option<Song> {
    let title = song.title.trim().to_lowercase();
    let artist = |a: &str| a.trim().to_lowercase().trim_end_matches(" - topic").to_string();
    let ours = words(&song.artist);
    results
        .iter()
        .map(|t| &t.song)
        .find(|r| {
            r.id != song.id
                && r.title.trim().to_lowercase() == title
                && r.duration_sec.abs_diff(song.duration_sec) <= 3
                && (artist(&r.artist) == artist(&song.artist) || words(&r.artist).iter().any(|w| ours.contains(w)))
        })
        .cloned()
}

/// A music video upload rather than the song: its name carries packaging ("(Official Music Video)", "Artist - ") a song's doesn't.
pub fn looks_like_video(song: &Song) -> bool {
    !song.id.is_local()
        && !song.artist.ends_with(" - Topic")
        && (song.title.contains(" - ") || VIDEO_WORDS.is_match(&song.title))
}

/// What to search YouTube Music's songs for: the artist and the song's own name.
pub fn song_query(video: &Song) -> String {
    format!(
        "{} {}",
        artist_for_lyrics(&video.artist),
        title_for_lyrics(&video.title, &video.artist)
    )
}

fn words(s: &str) -> HashSet<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .map(String::from)
        .collect()
}

/// The song version of a music video among `results`: the same name ("Satru (feat. X)" for "... - SATRU (Official Music Video)",
/// never "Satru 2"), an artist sharing a word with the video's channel or title, and no longer than the video.
pub fn song_version_of(video: &Song, results: &[Track]) -> Option<Song> {
    let name = title_for_lyrics(&video.title, &video.artist);
    let mut ours = words(&video.artist);
    ours.extend(words(video.title.split_once(" - ").map_or("", |(a, _)| a)));
    let (low, high) = (i64::from(video.duration_sec) - 120, i64::from(video.duration_sec) + 5);
    results
        .iter()
        .map(|t| &t.song)
        .find(|r| {
            r.id != video.id
                && nearly_same_title(&title_for_lyrics(&r.title, &r.artist), &name)
                && words(&r.artist).iter().any(|w| ours.contains(w))
                && (low..=high).contains(&i64::from(r.duration_sec))
        })
        .cloned()
}

impl YouTube {
    async fn resolve_id(&self, id: &str, low: bool) -> Result<Stream> {
        let direct = match self.resolve_direct(id, low).await {
            Ok(s) => return Ok(s),
            Err(e) => e,
        };
        if let Ok(s) = self.resolve_ciphered(id, low).await {
            return Ok(s);
        }
        if let Some(bin) = find_ytdlp(&self.data_dir)
            && let Ok(s) = resolve_ytdlp(&bin, id, low, now_ms()).await
        {
            return Ok(s);
        }
        Err(direct)
    }

    /// Direct clients, then ciphered streams, then yt-dlp. A video YouTube has removed is swapped for a working upload
    /// of the same song, found by name.
    pub async fn resolve(&self, song: &Song, low: bool) -> Result<Stream> {
        if song.id.is_local() {
            return Err(SourceError::NotNetwork);
        }
        if !is_youtube_id(&song.id.0) {
            return Err(SourceError::NoAudio(format!("not a youtube id: {}", song.id.0)));
        }
        let first = match self.resolve_id(&song.id.0, low).await {
            Err(e @ SourceError::NoAudio(_)) => e,
            other => return other,
        };
        let found = self
            .search(&format!("{} {}", song.title, song.artist), SearchType::Songs)
            .await;
        let Some(copy) = found.ok().and_then(|r| copy_of(song, &r)) else {
            return Err(first);
        };
        self.resolve_id(&copy.id.0, low).await.map_err(|_| first)
    }

    async fn next(&self, id: &str, mix: bool) -> Result<Vec<Song>> {
        let mut body = json!({"videoId": id, "isAudioOnly": true});
        if mix {
            body["playlistId"] = json!(format!("RDAMVM{id}"));
        }
        Ok(parse_next(&self.tube.post("next", &WEB_REMIX, body).await?))
    }

    /// YouTube Music's mix for the song (the "RDAMVM" list), which holds only music; the plain queue holds talks and
    /// podcasts too, so it is only the fallback when the mix is missing or one song.
    async fn related_of(&self, song: &Song) -> Result<Vec<Song>> {
        if song.id.is_local() {
            let hit = self
                .search(&format!("{} {}", song.title, song.artist), SearchType::Songs)
                .await?;
            return match hit.first() {
                Some(t) if !t.song.id.is_local() => Box::pin(self.related_of(&t.song)).await,
                _ => Ok(Vec::new()),
            };
        }
        let id = &song.id.0;
        let mix = self.next(id, true).await.ok().filter(|m| m.len() > 1);
        let found = match mix {
            Some(m) => m,
            None => self.next(id, false).await?,
        };
        let found: Vec<Song> = found.into_iter().filter(|s| s.id != song.id).collect();
        Ok(self
            .clean_songs_for(found)
            .await
            .into_iter()
            .filter(|s| s.id != song.id)
            .collect())
    }

    /// Music video uploads swapped for the plain song, found in YouTube Music's songs: a clean name, the song's own
    /// length and no video intro. A video with no song version, or a search that fails or takes over 4 s, stays as it was.
    async fn clean_songs_for(&self, songs: Vec<Song>) -> Vec<Song> {
        let gate = Semaphore::new(SWAP_AT_ONCE);
        let swapped = futures_util::future::join_all(songs.into_iter().map(|s| {
            let gate = &gate;
            async move {
                if !looks_like_video(&s) {
                    return s;
                }
                let _permit = gate.acquire().await;
                let swap = tokio::time::timeout(SWAP_TIMEOUT, self.search(&song_query(&s), SearchType::Songs)).await;
                match swap {
                    Ok(Ok(r)) => song_version_of(&s, &r).unwrap_or(s),
                    _ => s,
                }
            }
        }))
        .await;
        let mut seen = HashSet::new();
        swapped.into_iter().filter(|s| seen.insert(s.id.clone())).collect()
    }
}

#[async_trait::async_trait]
impl Catalog for YouTube {
    async fn search(&self, query: &str, kind: SearchType) -> Result<Vec<Track>> {
        YouTube::search(self, query, kind).await
    }
    async fn search_pages(&self, query: &str, kind: SearchType) -> Result<Vec<PageLink>> {
        YouTube::search_pages(self, query, kind).await
    }
    async fn suggestions(&self, query: &str) -> Suggestions {
        YouTube::suggestions(self, query).await
    }
    async fn page(&self, link: &PageLink) -> Result<PageContent> {
        YouTube::page(self, link).await
    }
    async fn artist(&self, link: &PageLink) -> Result<ArtistPage> {
        YouTube::artist(self, link).await
    }
    async fn playable_songs(&self, link: &PageLink) -> Result<usize> {
        YouTube::playable_songs(self, link).await
    }
    async fn related(&self, song: &Song) -> Result<Vec<Song>> {
        self.related_of(song).await
    }
}
