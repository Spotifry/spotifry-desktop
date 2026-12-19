//! Walks YouTube Music answers. The trees are huge and change often, so nothing here uses data structs.

use super::Json;
use super::links::{artist_url, playlist_url};
use crate::{ArtistPage, PageLink, SearchType, Song, SongId, Suggestions, Track, VideoCard};
use std::collections::HashMap;

const MAX_SECONDS: u32 = 1200;
pub(super) const SEP: &str = " • ";

/// "6:10" or "1:02:03" to seconds; 0 when it isn't a time.
pub fn parse_clock(s: &str) -> u32 {
    s.split(':')
        .try_fold(0u32, |acc, p| p.parse::<u32>().ok().map(|n| acc * 60 + n))
        .unwrap_or(0)
}

pub(super) fn runs(text: &Json) -> Vec<&str> {
    text.get("runs")
        .array()
        .iter()
        .filter_map(|r| r.get("text").str())
        .collect()
}

/// The text runs of each flex column of a list row.
pub(super) fn columns(row: &Json) -> Vec<Vec<&str>> {
    row.get("flexColumns")
        .array()
        .iter()
        .map(|c| runs(c.get("musicResponsiveListItemFlexColumnRenderer").get("text")))
        .collect()
}

fn last_thumb(row: &Json) -> Option<String> {
    let thumbs = row
        .get("thumbnail")
        .get("musicThumbnailRenderer")
        .get("thumbnail")
        .get("thumbnails");
    thumbs.array().last()?.get("url").string()
}

fn shelf_rows(root: &Json) -> impl Iterator<Item = &Json> {
    let sections = root
        .get("contents")
        .get("tabbedSearchResultsRenderer")
        .get("tabs")
        .at(0)
        .get("tabRenderer")
        .get("content")
        .get("sectionListRenderer")
        .get("contents");
    sections
        .array()
        .iter()
        .flat_map(|s| s.get("musicShelfRenderer").get("contents").array())
        .map(|r| r.get("musicResponsiveListItemRenderer"))
        .filter(|r| r.exists())
}

fn page_type(j: &Json) -> Option<&str> {
    j.find_key("pageType").str()
}

/// Songs or videos, longer than 0 s and at most 20 minutes (live streams and mixes drop out).
pub fn parse_search_tracks(root: &Json) -> Vec<Track> {
    shelf_rows(root).filter_map(track_of).collect()
}

fn track_of(row: &Json) -> Option<Track> {
    let id = row
        .get("playlistItemData")
        .get("videoId")
        .str()
        .filter(|s| !s.is_empty())?;
    let cols = columns(row);
    let title = cols.first()?.first().filter(|t| !t.is_empty())?;
    let sub = cols.get(1).map(Vec::as_slice).unwrap_or(&[]);
    let duration_sec = sub.last().map_or(0, |s| parse_clock(s));
    if !(1..=MAX_SECONDS).contains(&duration_sec) {
        return None;
    }
    let artist: String = sub.iter().take_while(|s| **s != SEP).copied().collect();
    let album = second_column(row)
        .iter()
        .find(|r| page_type(r.get("navigationEndpoint")) == Some("MUSIC_PAGE_TYPE_ALBUM"))
        .and_then(|r| r.get("text").string());
    let is_video = row
        .find_key("musicVideoType")
        .str()
        .is_some_and(|t| t != "MUSIC_VIDEO_TYPE_ATV");
    Some(Track {
        song: Song {
            id: SongId(id.to_string()),
            title: title.to_string(),
            artist,
            duration_sec,
            thumbnail_url: Some(
                last_thumb(row).unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")),
            ),
            saved_at: None,
            file_path: None,
            thumb_path: None,
            album: album.clone(),
        },
        album,
        is_video,
    })
}

fn second_column(row: &Json) -> &[Json] {
    row.get("flexColumns")
        .at(1)
        .get("musicResponsiveListItemFlexColumnRenderer")
        .get("text")
        .get("runs")
        .array()
}

/// Albums, artists or playlists. A row without a usable id is left out.
pub fn parse_search_pages(root: &Json, kind: SearchType) -> Vec<PageLink> {
    shelf_rows(root).filter_map(|row| link_of(row, kind)).collect()
}

pub(super) fn link_of(row: &Json, kind: SearchType) -> Option<PageLink> {
    let cols = columns(row);
    let name = *cols.first()?.first().filter(|n| !n.is_empty())?;
    let browse_id = row
        .get("navigationEndpoint")
        .get("browseEndpoint")
        .get("browseId")
        .str()?;
    let thumbnail_url = last_thumb(row);
    let pieces: Vec<String> = cols
        .get(1)
        .map(|c| c.join(""))
        .unwrap_or_default()
        .split(SEP)
        .map(str::to_string)
        .collect();
    if kind == SearchType::Artists {
        let name = name.strip_suffix(" - Topic").unwrap_or(name);
        let url = artist_url(browse_id);
        return Some(PageLink {
            kind,
            url,
            name: name.into(),
            by: String::new(),
            thumbnail_url,
            songs: None,
            year: None,
        });
    }
    // Albums give "Album • Artist • 2016"; playlists "Owner • 12M views" or "Playlist • Owner • 42 songs".
    let pieces = match pieces.first().map(String::as_str) {
        Some("Album" | "Single" | "EP" | "Playlist") => &pieces[1..],
        _ => &pieces[..],
    };
    let is_year = |p: &&String| p.len() == 4 && p.bytes().all(|b| b.is_ascii_digit());
    let digits = |p: &String| {
        p.chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
            .parse::<u32>()
            .ok()
    };
    let year = pieces.iter().find(is_year).and_then(|p| p.parse().ok());
    let songs = pieces
        .iter()
        .find(|p| p.ends_with(" songs"))
        .and_then(digits)
        .filter(|n| *n > 0);
    let by = pieces
        .iter()
        .find(|p| !is_year(p) && !p.ends_with(" songs") && !p.ends_with(" views"))
        .cloned()
        .unwrap_or_default();
    let list_id = row
        .get("overlay")
        .find_key("watchPlaylistEndpoint")
        .get("playlistId")
        .string()
        .unwrap_or_else(|| browse_id.strip_prefix("VL").unwrap_or(browse_id).to_string());
    // An album without a play button has no playlist to open.
    if kind == SearchType::Albums && !list_id.starts_with("OLAK5uy_") {
        return None;
    }
    Some(PageLink {
        kind,
        url: playlist_url(&list_id),
        name: name.into(),
        by,
        thumbnail_url,
        songs,
        year,
    })
}

/// What the search box offers while typing. Words come in one section; artists, songs, albums and videos in the next.
/// Only the first artist and the songs are kept. Not JSON gives nothing.
pub fn parse_suggestions(text: &str) -> Suggestions {
    let Ok(root) = Json::from_str(text) else {
        return Suggestions::default();
    };
    let items: Vec<&Json> = root
        .get("contents")
        .array()
        .iter()
        .flat_map(|s| s.get("searchSuggestionsSectionRenderer").get("contents").array())
        .collect();
    let words = items
        .iter()
        .filter_map(|i| {
            let w: String = runs(i.get("searchSuggestionRenderer").get("suggestion")).concat();
            (!w.trim().is_empty()).then_some(w)
        })
        .collect();
    let (mut artist, mut artist_line) = (None, String::new());
    let (mut songs, mut plays) = (Vec::new(), HashMap::new());
    for r in items
        .iter()
        .map(|i| i.get("musicResponsiveListItemRenderer"))
        .filter(|r| r.exists())
    {
        let cols = columns(r);
        let name: String = cols.first().map(|c| c.concat()).unwrap_or_default();
        if name.trim().is_empty() {
            continue;
        }
        let sub: Vec<&str> = cols
            .get(1)
            .into_iter()
            .flatten()
            .copied()
            .filter(|s| !s.trim().is_empty() && s.trim() != "•")
            .collect();
        let thumb = last_thumb(r);
        let browse = r.get("navigationEndpoint").get("browseEndpoint");
        let browse_id = browse.get("browseId").str().unwrap_or("");
        if (page_type(browse) == Some("MUSIC_PAGE_TYPE_ARTIST") || browse_id.starts_with("UC")) && artist.is_none() {
            artist = Some(PageLink {
                kind: SearchType::Artists,
                url: artist_url(browse_id),
                name,
                by: String::new(),
                thumbnail_url: thumb,
                songs: None,
                year: None,
            });
            artist_line = sub.join(" · ");
        } else if sub.first() == Some(&"Song") {
            let Some(id) = r.find_key("videoId").str() else {
                continue;
            };
            songs.push(Song {
                id: SongId(id.to_string()),
                title: name,
                artist: sub.get(1).copied().unwrap_or("").to_string(),
                duration_sec: 0,
                thumbnail_url: Some(thumb.unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"))),
                saved_at: None,
                file_path: None,
                thumb_path: None,
                album: None,
            });
            if let Some(p) = sub.get(2) {
                plays.insert(id.to_string(), p.to_string());
            }
        }
    }
    Suggestions {
        words,
        artist,
        artist_line,
        songs,
        plays,
    }
}

/// What a playlist or album page says about itself. Albums opened by their playlist id come without it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaylistHeader {
    pub title: Option<String>,
    pub by: Option<String>,
    /// "Album", "Single", "EP" or "Playlist", from the subtitle.
    pub kind: Option<String>,
    pub year: Option<u16>,
    pub thumbnail_url: Option<String>,
}

pub fn parse_playlist_header(root: &Json) -> PlaylistHeader {
    let h = root.find_key("musicResponsiveHeaderRenderer");
    let parts: Vec<&str> = runs(h.get("subtitle")).into_iter().filter(|p| *p != SEP).collect();
    let kind = parts
        .first()
        .filter(|k| matches!(**k, "Album" | "Single" | "EP" | "Playlist"))
        .map(|k| k.to_string());
    let year = parts
        .iter()
        .find(|p| p.len() == 4 && p.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|p| p.parse().ok());
    let by = h
        .get("straplineTextOne")
        .text()
        .or_else(|| {
            h.get("facepile")
                .get("avatarStackViewModel")
                .get("text")
                .get("content")
                .string()
        })
        .filter(|b| !b.trim().is_empty());
    let thumbnail_url = h
        .find_key("thumbnails")
        .array()
        .iter()
        .max_by_key(|t| t.get("height").int().unwrap_or(0))
        .and_then(|t| t.get("url").string());
    PlaylistHeader {
        title: h.get("title").text().filter(|t| !t.trim().is_empty()),
        by,
        kind,
        year,
        thumbnail_url,
    }
}

/// One page of rows: the songs kept, how many rows were left out, and the token for the next page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaylistBatch {
    pub tracks: Vec<Track>,
    pub dropped: usize,
    pub next: Option<String>,
}

/// The rows of a first answer (playlist or album shelf) or of a continuation answer.
pub fn parse_playlist_batch(root: &Json) -> PlaylistBatch {
    let shelf = root
        .get("contents")
        .get("twoColumnBrowseResultsRenderer")
        .get("secondaryContents")
        .get("sectionListRenderer")
        .get("contents")
        .at(0);
    let shelf = [shelf.get("musicPlaylistShelfRenderer"), shelf.get("musicShelfRenderer")]
        .into_iter()
        .find(|s| s.exists())
        .unwrap_or(shelf);
    let appended = root
        .get("onResponseReceivedActions")
        .at(0)
        .get("appendContinuationItemsAction")
        .get("continuationItems");
    let items = if appended.exists() {
        appended
    } else if shelf.exists() {
        shelf.get("contents")
    } else {
        root.get("continuationContents")
            .get("musicPlaylistShelfContinuation")
            .get("contents")
    };
    let mut batch = PlaylistBatch::default();
    for item in items.array() {
        let row = item.get("musicResponsiveListItemRenderer");
        if row.exists() {
            match playlist_track_of(row) {
                Some(t) => batch.tracks.push(t),
                None => batch.dropped += 1,
            }
        } else if let Some(t) = item
            .get("continuationItemRenderer")
            .get("continuationEndpoint")
            .get("continuationCommand")
            .get("token")
            .string()
        {
            batch.next = Some(t);
        }
    }
    batch.next = batch.next.or_else(|| {
        shelf
            .get("continuations")
            .at(0)
            .get("nextContinuationData")
            .get("continuation")
            .string()
    });
    batch
}

/// A playlist row: title, artists, album, then the clock in the fixed column. Same 1..1200 s rule as search.
fn playlist_track_of(row: &Json) -> Option<Track> {
    let id = row
        .get("playlistItemData")
        .get("videoId")
        .str()
        .filter(|s| !s.is_empty())?;
    let cols = columns(row);
    let title = cols.first()?.first().filter(|t| !t.is_empty())?;
    let clock = row
        .get("fixedColumns")
        .at(0)
        .get("musicResponsiveListItemFixedColumnRenderer")
        .get("text")
        .text()?;
    let duration_sec = parse_clock(&clock);
    if !(1..=MAX_SECONDS).contains(&duration_sec) {
        return None;
    }
    let artist = cols.get(1).map(|c| c.concat()).unwrap_or_default();
    let album = cols.get(2).map(|c| c.concat()).filter(|a| !a.is_empty());
    let is_video = row
        .find_key("musicVideoType")
        .str()
        .is_some_and(|t| t != "MUSIC_VIDEO_TYPE_ATV");
    Some(Track {
        song: Song {
            id: SongId(id.to_string()),
            title: title.to_string(),
            artist,
            duration_sec,
            thumbnail_url: Some(
                last_thumb(row).unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")),
            ),
            saved_at: None,
            file_path: None,
            thumb_path: None,
            album: album.clone(),
        },
        album,
        is_video,
    })
}

/// The shelves of an artist page. Shelves it doesn't know stay out; missing ones stay empty.
pub fn parse_artist(root: &Json, link: &PageLink) -> ArtistPage {
    let header = ["musicImmersiveHeaderRenderer", "musicVisualHeaderRenderer"]
        .into_iter()
        .map(|k| root.get("header").get(k))
        .find(|h| h.exists())
        .unwrap_or(root.get("header"));
    let photo_url = ["thumbnail", "foregroundThumbnail"].into_iter().find_map(|k| {
        header
            .get(k)
            .find_key("thumbnails")
            .array()
            .iter()
            .max_by_key(|t| t.get("height").int().unwrap_or(0))
            .and_then(|t| t.get("url").string())
    });
    let mut link = link.clone();
    if link.name.is_empty() {
        link.name = header.get("title").text().unwrap_or_default();
    }
    link.thumbnail_url = link.thumbnail_url.or_else(|| photo_url.clone());
    let mut page = ArtistPage {
        link,
        photo_url,
        songs_total: None,
        top_songs: Vec::new(),
        all_songs: None,
        albums: Vec::new(),
        singles: Vec::new(),
        videos: Vec::new(),
        fans_also_like: Vec::new(),
    };
    let sections = root
        .get("contents")
        .get("singleColumnBrowseResultsRenderer")
        .get("tabs")
        .at(0)
        .get("tabRenderer")
        .get("content")
        .get("sectionListRenderer")
        .get("contents");
    let by = page.link.name.clone();
    for section in sections.array() {
        let shelf = section.get("musicShelfRenderer");
        if shelf.exists() {
            page.top_songs = shelf
                .get("contents")
                .array()
                .iter()
                .filter_map(|r| top_song_of(r.get("musicResponsiveListItemRenderer")))
                .collect();
            page.all_songs = shelf
                .get("bottomEndpoint")
                .get("browseEndpoint")
                .get("browseId")
                .str()
                .map(|id| PageLink {
                    kind: SearchType::Playlists,
                    url: playlist_url(id.strip_prefix("VL").unwrap_or(id)),
                    name: String::new(),
                    by: by.clone(),
                    thumbnail_url: None,
                    songs: None,
                    year: None,
                });
            continue;
        }
        let carousel = section.get("musicCarouselShelfRenderer");
        let title = carousel
            .get("header")
            .get("musicCarouselShelfBasicHeaderRenderer")
            .get("title")
            .text();
        let items = carousel
            .get("contents")
            .array()
            .iter()
            .map(|i| i.get("musicTwoRowItemRenderer"));
        match title.as_deref() {
            Some("Albums") => page.albums = items.filter_map(|i| two_row_link(i, SearchType::Albums, &by)).collect(),
            Some("Singles" | "Singles & EPs") => {
                page.singles = items.filter_map(|i| two_row_link(i, SearchType::Albums, &by)).collect()
            }
            Some("Videos") => page.videos = items.filter_map(video_of).collect(),
            Some("Fans might also like") => {
                page.fans_also_like = items.filter_map(|i| two_row_link(i, SearchType::Artists, "")).collect()
            }
            _ => {}
        }
    }
    page
}

/// "48 songs" in the all-songs list header to 48.
pub fn parse_songs_total(root: &Json) -> Option<u32> {
    let first = root
        .find_key("musicResponsiveHeaderRenderer")
        .get("secondSubtitle")
        .get("runs")
        .at(0)
        .get("text")
        .str()?;
    first
        .chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .ok()
}

/// A top-songs row: title, artist, plays, album. The row has no clock, so the length stays 0.
pub(super) fn top_song_of(row: &Json) -> Option<Track> {
    let id = row
        .get("playlistItemData")
        .get("videoId")
        .str()
        .filter(|s| !s.is_empty())?;
    let cols = columns(row);
    let title = cols.first()?.first().filter(|t| !t.is_empty())?;
    let album = cols.get(3).map(|c| c.concat()).filter(|a| !a.is_empty());
    let is_video = row
        .find_key("musicVideoType")
        .str()
        .is_some_and(|t| t != "MUSIC_VIDEO_TYPE_ATV");
    Some(Track {
        song: Song {
            id: SongId(id.to_string()),
            title: title.to_string(),
            artist: cols.get(1).map(|c| c.concat()).unwrap_or_default(),
            duration_sec: 0,
            thumbnail_url: Some(
                last_thumb(row).unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")),
            ),
            saved_at: None,
            file_path: None,
            thumb_path: None,
            album: album.clone(),
        },
        album,
        is_video,
    })
}

fn two_row_thumb(item: &Json) -> Option<String> {
    item.get("thumbnailRenderer")
        .get("musicThumbnailRenderer")
        .get("thumbnail")
        .get("thumbnails")
        .array()
        .last()?
        .get("url")
        .string()
}

/// An album, single or artist tile. An album without a play button has no playlist to open and is left out.
pub(super) fn two_row_link(item: &Json, kind: SearchType, by: &str) -> Option<PageLink> {
    let name = item.get("title").text().filter(|n| !n.is_empty())?;
    let browse_id = item
        .get("navigationEndpoint")
        .get("browseEndpoint")
        .get("browseId")
        .str()?;
    let url = if kind == SearchType::Artists {
        artist_url(browse_id)
    } else {
        let list = item
            .find_key("watchPlaylistEndpoint")
            .get("playlistId")
            .str()
            .filter(|l| l.starts_with("OLAK5uy_"))?;
        playlist_url(list)
    };
    let year = runs(item.get("subtitle"))
        .into_iter()
        .find(|p| p.len() == 4 && p.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|p| p.parse().ok());
    Some(PageLink {
        kind,
        url,
        name,
        by: by.to_string(),
        thumbnail_url: two_row_thumb(item),
        songs: None,
        year,
    })
}

pub(super) fn video_of(item: &Json) -> Option<VideoCard> {
    let id = item
        .get("navigationEndpoint")
        .get("watchEndpoint")
        .get("videoId")
        .str()?;
    let title = item.get("title").text().filter(|t| !t.is_empty())?;
    let sub = runs(item.get("subtitle"));
    let views = sub.iter().find(|s| s.ends_with(" views")).map(|s| s.to_string());
    let artist: String = sub.iter().take_while(|s| **s != SEP).copied().collect();
    Some(VideoCard {
        song: Song {
            id: SongId(id.to_string()),
            title,
            artist,
            duration_sec: 0,
            thumbnail_url: Some(
                two_row_thumb(item).unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")),
            ),
            saved_at: None,
            file_path: None,
            thumb_path: None,
            album: None,
        },
        views,
    })
}

/// The songs of a `next` answer's queue, the seed first when YouTube lists it. Rows over 20 minutes or without a length drop out.
pub fn parse_next(root: &Json) -> Vec<Song> {
    root.get("contents")
        .get("singleColumnMusicWatchNextResultsRenderer")
        .get("tabbedRenderer")
        .get("watchNextTabbedResultsRenderer")
        .get("tabs")
        .at(0)
        .get("tabRenderer")
        .get("content")
        .get("musicQueueRenderer")
        .get("content")
        .get("playlistPanelRenderer")
        .get("contents")
        .array()
        .iter()
        .filter_map(|c| queue_song(c.get("playlistPanelVideoRenderer")))
        .collect()
}

pub(crate) fn queue_song(row: &Json) -> Option<Song> {
    let id = row.get("videoId").str().filter(|s| !s.is_empty())?;
    let title = row.get("title").text().filter(|t| !t.is_empty())?;
    let duration_sec = parse_clock(runs(row.get("lengthText")).first()?);
    if !(1..=MAX_SECONDS).contains(&duration_sec) {
        return None;
    }
    let artist: String = runs(row.get("longBylineText"))
        .into_iter()
        .take_while(|s| *s != SEP)
        .collect();
    let thumb = row
        .get("thumbnail")
        .get("thumbnails")
        .array()
        .last()?
        .get("url")
        .string();
    Some(Song {
        id: SongId(id.to_string()),
        title,
        artist,
        duration_sec,
        thumbnail_url: Some(thumb.unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"))),
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    })
}
