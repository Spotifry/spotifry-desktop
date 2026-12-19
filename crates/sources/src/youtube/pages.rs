//! Album and playlist pages: the `Catalog` methods `page` and `playable_songs`, and the playlist reader other parts reuse.

use super::links::{album_kind, url_to_browse};
use super::parse::{PlaylistHeader, parse_artist, parse_playlist_batch, parse_playlist_header, parse_songs_total};
use super::{WEB_REMIX, YouTube};
use crate::{ArtistPage, PageContent, PageLink, Result, SearchType, SourceError, Track};
use serde_json::json;

/// Pages loaded at once for an album or playlist page (about 1000 songs).
const PAGE_LIMIT: usize = 10;

struct Loaded {
    header: PlaylistHeader,
    tracks: Vec<Track>,
    dropped: usize,
    more: bool,
}

/// "ctoken" travels in the query; keep the token's own escapes and add the three characters it may still hold raw.
fn escape(token: &str) -> String {
    token.replace('=', "%3D").replace('+', "%2B").replace('/', "%2F")
}

impl YouTube {
    /// An album or playlist, up to 10 pages. Link details come first, then the page's own.
    pub async fn page(&self, link: &PageLink) -> Result<PageContent> {
        let list = list_id(link)?;
        let Loaded { header, mut tracks, .. } = self.load(&list, PAGE_LIMIT, usize::MAX).await?;
        let is_album = link.kind == SearchType::Albums;
        let (kind, title) = match header.title.as_deref() {
            Some(t) if is_album => album_kind(t),
            Some(t) => ("Playlist".into(), t.to_string()),
            None => (if is_album { "Album" } else { "Playlist" }.into(), String::new()),
        };
        let kind = header.kind.unwrap_or(kind);
        let name = if link.name.is_empty() { title } else { link.name.clone() };
        if kind != "Playlist" {
            for t in &mut tracks {
                t.album = Some(name.clone());
                t.song.album = t.album.clone();
            }
        }
        Ok(PageContent {
            by: if link.by.is_empty() {
                header.by.unwrap_or_default()
            } else {
                link.by.clone()
            },
            year: header.year.or(link.year),
            thumbnail_url: link.thumbnail_url.clone().or(header.thumbnail_url),
            name,
            kind,
            songs: tracks,
        })
    }

    /// First page only, one request.
    pub async fn playable_songs(&self, link: &PageLink) -> Result<usize> {
        Ok(self.load(&list_id(link)?, 1, usize::MAX).await?.tracks.len())
    }

    /// A playlist by id: its title, songs kept (at most `limit`), rows left out, and whether pages or songs remain.
    pub async fn playlist_all(
        &self,
        list_id: &str,
        max_pages: usize,
        limit: usize,
    ) -> Result<(String, Vec<Track>, usize, bool)> {
        let l = self.load(list_id, max_pages, limit).await?;
        Ok((l.header.title.unwrap_or_default(), l.tracks, l.dropped, l.more))
    }

    async fn load(&self, list_id: &str, max_pages: usize, limit: usize) -> Result<Loaded> {
        let root = self
            .tube
            .post("browse", &WEB_REMIX, json!({"browseId": format!("VL{list_id}")}))
            .await?;
        let header = parse_playlist_header(&root);
        let mut batch = parse_playlist_batch(&root);
        let (mut tracks, mut dropped) = (Vec::new(), 0);
        for page in 1.. {
            tracks.append(&mut batch.tracks);
            dropped += batch.dropped;
            let room = tracks.len() < limit && page < max_pages;
            let Some(token) = batch.next.clone().filter(|_| room) else {
                let more = tracks.len() > limit || batch.next.is_some();
                tracks.truncate(limit);
                return Ok(Loaded {
                    header,
                    tracks,
                    dropped,
                    more,
                });
            };
            let t = escape(&token);
            let next = self
                .tube
                .post(
                    &format!("browse?ctoken={t}&continuation={t}&type=next"),
                    &WEB_REMIX,
                    json!({}),
                )
                .await?;
            batch = parse_playlist_batch(&next);
            // a page with nothing on it ends the list, so a broken token can't loop
            if batch.tracks.is_empty() && batch.dropped == 0 {
                batch.next = None;
            }
        }
        unreachable!("the loop returns when the pages run out")
    }
}

fn list_id(link: &PageLink) -> Result<String> {
    url_to_browse(&link.url)
        .and_then(|b| b.strip_prefix("VL").map(str::to_string))
        .ok_or(SourceError::NotFound)
}

impl YouTube {
    /// An artist page: photo, top songs and the shelves. The song count costs one more request; if it fails it stays `None`.
    pub async fn artist(&self, link: &PageLink) -> Result<ArtistPage> {
        let id = url_to_browse(&link.url)
            .filter(|b| b.starts_with("UC"))
            .ok_or(SourceError::NotFound)?;
        let root = self.tube.post("browse", &WEB_REMIX, json!({"browseId": id})).await?;
        let mut page = parse_artist(&root, link);
        if let Some(all) = &page.all_songs
            && let Some(list) = url_to_browse(&all.url)
            && let Ok(songs) = self.tube.post("browse", &WEB_REMIX, json!({"browseId": list})).await
        {
            page.songs_total = parse_songs_total(&songs);
        }
        Ok(page)
    }
}
