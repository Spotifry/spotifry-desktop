//! Home's discovery shelves: the charts page, new releases and the signed-out home page.

use super::Json;
use super::links::playlist_url;
use super::parse::{SEP, columns, link_of, runs, top_song_of, two_row_link, video_of};
use super::{WEB_REMIX, YouTube};
use crate::{PageLink, Result, SearchType, Song, SourceError, VideoCard};
use serde_json::json;

/// The charts page of one country.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Charts {
    pub trending: Option<PageLink>,
    pub daily: Option<PageLink>,
    pub top100: Option<PageLink>,
    /// `by` holds the subscriber count.
    pub artists: Vec<PageLink>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fresh {
    /// `by` reads "Single · Artist".
    pub albums: Vec<PageLink>,
    pub videos: Vec<VideoCard>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeMixes {
    pub songs: Vec<Song>,
    /// The themed shelf YouTube Music shows today, with its own title.
    pub themed: Option<(String, Vec<PageLink>)>,
}

fn carousels(root: &Json) -> Vec<(String, &[Json])> {
    root.get("contents")
        .get("singleColumnBrowseResultsRenderer")
        .get("tabs")
        .at(0)
        .get("tabRenderer")
        .get("content")
        .get("sectionListRenderer")
        .get("contents")
        .array()
        .iter()
        .map(|s| s.get("musicCarouselShelfRenderer"))
        .filter(|c| c.exists())
        .map(|c| {
            let title = c
                .get("header")
                .get("musicCarouselShelfBasicHeaderRenderer")
                .get("title")
                .text()
                .unwrap_or_default();
            (title, c.get("contents").array())
        })
        .collect()
}

fn playlist_of(item: &Json) -> Option<PageLink> {
    let item = item.get("musicTwoRowItemRenderer");
    let name = item.get("title").text().filter(|n| !n.is_empty())?;
    let browse = item
        .get("navigationEndpoint")
        .get("browseEndpoint")
        .get("browseId")
        .str()?;
    Some(PageLink {
        kind: SearchType::Playlists,
        url: playlist_url(browse.strip_prefix("VL")?),
        name,
        by: runs(item.get("subtitle")).concat(),
        thumbnail_url: item
            .get("thumbnailRenderer")
            .get("musicThumbnailRenderer")
            .get("thumbnail")
            .get("thumbnails")
            .array()
            .last()?
            .get("url")
            .string(),
        songs: None,
        year: None,
    })
}

pub fn parse_charts(root: &Json) -> Charts {
    let mut out = Charts::default();
    for (title, items) in carousels(root) {
        match title.as_str() {
            "Video charts" => {
                for l in items.iter().filter_map(playlist_of) {
                    let slot = match &l.name {
                        n if n.starts_with("Trending 20") => &mut out.trending,
                        n if n.starts_with("Daily Top Music Videos") => &mut out.daily,
                        n if n.starts_with("Top 100 Music Videos") => &mut out.top100,
                        _ => continue,
                    };
                    *slot = Some(l);
                }
            }
            "Top artists" => {
                out.artists = items
                    .iter()
                    .filter_map(|i| {
                        let row = i.get("musicResponsiveListItemRenderer");
                        let mut l = link_of(row, SearchType::Artists)?;
                        l.by = columns(row).get(1).map(|c| c.concat()).unwrap_or_default();
                        Some(l)
                    })
                    .collect()
            }
            _ => {}
        }
    }
    out
}

/// "Single • BJ RMX" to the line "Single · BJ RMX".
fn release_of(item: &Json) -> Option<PageLink> {
    let item = item.get("musicTwoRowItemRenderer");
    let sub = runs(item.get("subtitle"));
    let by = sub
        .iter()
        .filter(|s| **s != SEP)
        .copied()
        .collect::<Vec<_>>()
        .join(" · ");
    two_row_link(item, SearchType::Albums, &by)
}

pub fn parse_fresh(root: &Json) -> Fresh {
    let mut out = Fresh::default();
    for (title, items) in carousels(root) {
        match title.as_str() {
            "Albums & singles" => out.albums = items.iter().filter_map(release_of).collect(),
            "Music videos" => {
                out.videos = items
                    .iter()
                    .filter_map(|i| video_of(i.get("musicTwoRowItemRenderer")))
                    .collect()
            }
            _ => {}
        }
    }
    out
}

pub fn parse_home_mixes(root: &Json) -> HomeMixes {
    let mut out = HomeMixes::default();
    for (title, items) in carousels(root) {
        if title == "Song mixes" {
            out.songs = items
                .iter()
                .filter_map(|i| top_song_of(i.get("musicResponsiveListItemRenderer")))
                .map(|mut t| {
                    // the second column reads "Artist • 176M plays"
                    t.song.artist = t.song.artist.split(SEP).next().unwrap_or_default().to_string();
                    t.song
                })
                .collect();
        } else if out.themed.is_none() {
            let lists: Vec<PageLink> = items.iter().filter_map(playlist_of).collect();
            if !lists.is_empty() {
                out.themed = Some((title, lists));
            }
        }
    }
    out
}

impl YouTube {
    /// `country` is a two-letter code or "ZZ" for the world. The server picks the country from the address unless asked.
    pub async fn charts(&self, country: &str) -> Result<Charts> {
        let body = json!({"browseId": "FEmusic_charts", "formData": {"selectedValues": [country]}});
        let c = parse_charts(&self.tube.post("browse", &WEB_REMIX, body).await?);
        if c.top100.is_none() && c.artists.is_empty() {
            return Err(SourceError::Parse("no charts".into()));
        }
        Ok(c)
    }

    pub async fn fresh(&self) -> Result<Fresh> {
        let root = self
            .tube
            .post("browse", &WEB_REMIX, json!({"browseId": "FEmusic_new_releases"}))
            .await?;
        let f = parse_fresh(&root);
        if f.albums.is_empty() && f.videos.is_empty() {
            return Err(SourceError::Parse("no new releases".into()));
        }
        Ok(f)
    }

    pub async fn home_mixes(&self) -> Result<HomeMixes> {
        let root = self
            .tube
            .post("browse", &WEB_REMIX, json!({"browseId": "FEmusic_home"}))
            .await?;
        let h = parse_home_mixes(&root);
        if h.songs.is_empty() && h.themed.is_none() {
            return Err(SourceError::Parse("no home shelves".into()));
        }
        Ok(h)
    }
}
