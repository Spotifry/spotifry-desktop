//! Reads a public Spotify playlist from its embed page, which needs no login. The embed lists only the first 100
//! songs; for the rest it hands out an anonymous token that the web player's own playlist query accepts.
//! Unofficial: if Spotify changes it, only the first 100 are read.
//! shortcut: fixed query hash, no refresh from the web player's script; add when it goes stale.

use crate::http::{net_error, status_error};
use crate::{Catalog, Http, Result, SearchType, Song, SourceError, Track};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

const EMBED_LIMIT: usize = 100;
const PAGE: usize = 100;
/// Imports stop here, however long the playlist is.
const MAX_TRACKS: usize = 2000;
const TOLERANCE_SEC: u32 = 5;
const MAX_PAGE: u64 = 20_000_000;
const QUERY_HASH: &str = "19ff1327c29e99c208c86d7a9d8f1929cfdf3d3202a0ff4253c821f1901aa94d";
const JUNK: [&str; 4] = ["karaoke", "instrumental", "backing track", "sunfly"];
const EMBED_ORIGIN: &str = "https://open.spotify.com";
const API_ORIGIN: &str = "https://api-partner.spotify.com";

#[derive(Clone, Debug, PartialEq)]
pub struct SpotifyTrack {
    pub title: String,
    pub artist: String,
    /// 0 = unknown.
    pub duration_sec: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpotifyPlaylist {
    pub name: String,
    pub tracks: Vec<SpotifyTrack>,
}

pub fn spotify_playlist_id(link: &str) -> Option<String> {
    static ID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"open\.spotify\.com/(?:intl-[a-z]+/)?playlist/([A-Za-z0-9]+)").unwrap());
    ID.captures(link).map(|c| c[1].to_string())
}

fn next_data(html: &str) -> Result<Value> {
    static DATA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<script id="__NEXT_DATA__" type="application/json">(.*?)</script>"#).unwrap()
    });
    let json = DATA
        .captures(html)
        .ok_or_else(|| SourceError::Parse("no playlist data on the page".into()))?;
    serde_json::from_str(&json[1]).map_err(|e| SourceError::Parse(e.to_string()))
}

pub fn parse_spotify_embed(html: &str) -> Result<SpotifyPlaylist> {
    let data = next_data(html)?;
    let entity = data
        .pointer("/props/pageProps/state/data/entity")
        .ok_or_else(|| SourceError::Parse("no playlist data on the page".into()))?;
    let list = entity["trackList"]
        .as_array()
        .ok_or_else(|| SourceError::Parse("no track list".into()))?;
    let tracks = list
        .iter()
        .map(|t| {
            Ok(SpotifyTrack {
                title: t["title"]
                    .as_str()
                    .ok_or_else(|| SourceError::Parse("a track without a title".into()))?
                    .to_string(),
                artist: t["subtitle"].as_str().unwrap_or_default().to_string(),
                duration_sec: (t["duration"].as_u64().unwrap_or(0) / 1000) as u32,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(SpotifyPlaylist {
        name: entity["name"].as_str().unwrap_or("Spotify playlist").to_string(),
        tracks,
    })
}

/// One page of the web player's playlist query: its songs and how many the playlist has in all.
pub fn parse_spotify_page(body: &str) -> Result<(Vec<SpotifyTrack>, usize)> {
    let root: Value = serde_json::from_str(body).map_err(|e| SourceError::Parse(e.to_string()))?;
    let content = root
        .pointer("/data/playlistV2/content")
        .ok_or_else(|| SourceError::Parse("no playlist content".into()))?;
    let items = content["items"]
        .as_array()
        .ok_or_else(|| SourceError::Parse("no items".into()))?;
    let tracks = items
        .iter()
        .filter_map(|i| {
            let d = i.pointer("/itemV2/data")?;
            let title = d["name"].as_str()?.trim();
            if title.is_empty() {
                return None;
            }
            let artists: Vec<&str> = d
                .pointer("/artists/items")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.pointer("/profile/name")?.as_str()).collect())
                .unwrap_or_default();
            let ms = d.pointer("/trackDuration/totalMilliseconds").and_then(Value::as_u64);
            Some(SpotifyTrack {
                title: title.to_string(),
                artist: artists.join(", "),
                duration_sec: (ms.unwrap_or(0) / 1000) as u32,
            })
        })
        .collect();
    Ok((tracks, content["totalCount"].as_u64().unwrap_or(0) as usize))
}

pub async fn fetch_spotify(http: &Http, id: &str) -> Result<SpotifyPlaylist> {
    fetch_spotify_at(http, EMBED_ORIGIN, API_ORIGIN, id).await
}

/// `fetch_spotify` against other origins, so tests can point it at a local server.
pub async fn fetch_spotify_at(http: &Http, embed: &str, api: &str, id: &str) -> Result<SpotifyPlaylist> {
    let host = "open.spotify.com";
    let resp = http
        .client()
        .get(format!("{embed}/embed/playlist/{id}"))
        .header("User-Agent", "Mozilla/5.0")
        .send()
        .await
        .map_err(|e| net_error(&e, host))?;
    if !resp.status().is_success() {
        return Err(status_error(resp.status().as_u16(), host));
    }
    let html = Http::text_capped(resp, MAX_PAGE).await?;
    let mut first = parse_spotify_embed(&html)?;
    if first.tracks.len() >= EMBED_LIMIT {
        // A failure here keeps the first 100.
        if let Ok(more) = fetch_rest(http, api, id, &token(&html)?, first.tracks.len()).await {
            first.tracks.extend(more);
        }
        first.tracks.truncate(MAX_TRACKS);
    }
    Ok(first)
}

fn token(html: &str) -> Result<String> {
    next_data(html)?
        .pointer("/props/pageProps/state/settings/session/accessToken")
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| SourceError::Parse("no access token".into()))
}

async fn fetch_rest(http: &Http, api: &str, id: &str, token: &str, start: usize) -> Result<Vec<SpotifyTrack>> {
    let host = "api-partner.spotify.com";
    let extensions = format!(r#"{{"persistedQuery":{{"version":1,"sha256Hash":"{QUERY_HASH}"}}}}"#);
    let (mut out, mut offset) = (Vec::new(), start);
    while offset < MAX_TRACKS {
        let variables = format!(
            r#"{{"uri":"spotify:playlist:{id}","offset":{offset},"limit":{PAGE},"enableWatchFeedEntrypoint":false}}"#
        );
        let resp = http
            .client()
            .get(format!("{api}/pathfinder/v1/query"))
            .query(&[
                ("operationName", "fetchPlaylist"),
                ("variables", &variables),
                ("extensions", &extensions),
            ])
            .header("User-Agent", "Mozilla/5.0")
            .header("Authorization", format!("Bearer {token}"))
            .header("App-platform", "WebPlayer")
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| net_error(&e, host))?;
        if !resp.status().is_success() {
            return Err(status_error(resp.status().as_u16(), host));
        }
        let (page, total) = parse_spotify_page(&Http::text_capped(resp, MAX_PAGE).await?)?;
        offset += page.len();
        let empty = page.is_empty();
        out.extend(page);
        if empty || offset >= total {
            break;
        }
    }
    Ok(out)
}

/// Results within a few seconds of the Spotify song's length, so long versions lose. Karaoke and instrumental copies
/// are dropped unless Spotify's title asks for one. Then artist and title both matching wins, then the artist alone,
/// then the title alone (keeps "Into The Night" from matching its Japanese original), then search order.
pub fn pick_match(track: &SpotifyTrack, results: &[Track]) -> Option<Song> {
    let title = track.title.to_lowercase();
    let junk: Vec<&str> = JUNK.into_iter().filter(|j| !title.contains(j)).collect();
    let ok: Vec<&Song> = results
        .iter()
        .map(|t| &t.song)
        .filter(|s| {
            let text = format!("{} {}", s.title, s.artist).to_lowercase();
            (track.duration_sec == 0 || s.duration_sec.abs_diff(track.duration_sec) <= TOLERANCE_SEC)
                && !junk.iter().any(|j| text.contains(j))
        })
        .collect();
    let artist = track.artist.split(',').next().unwrap_or("").trim().to_lowercase();
    let by_artist = |s: &&Song| !artist.is_empty() && s.artist.to_lowercase().contains(&artist);
    let by_title = |s: &&Song| s.title.to_lowercase().contains(&title);
    let mut it = ok.iter().copied();
    it.clone()
        .find(|s| by_artist(s) && by_title(s))
        .or_else(|| it.clone().find(by_artist))
        .or_else(|| it.clone().find(by_title))
        .or_else(|| it.next())
        .cloned()
}

pub async fn match_track(catalog: &dyn Catalog, track: &SpotifyTrack) -> Result<Option<Song>> {
    let found = catalog
        .search(&format!("{} {}", track.title, track.artist), SearchType::Songs)
        .await?;
    Ok(pick_match(track, &found))
}
