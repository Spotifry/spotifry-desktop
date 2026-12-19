use crate::text::{artist_names, clean_title};
use crate::{Http, Result, SourceError};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YearResult {
    Found(u16),
    NotFound,
    /// Rate limited, offline or a server problem: ask again later.
    TryLater,
}

fn lucene(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Asks for 100 results because the original release is often far down the list, below later compilations.
pub struct MusicBrainz {
    http: Http,
    base: String,
    user_agent: String,
}

impl MusicBrainz {
    pub fn new(http: Http, base: &str, user_agent: &str) -> Self {
        Self {
            http,
            base: base.trim_end_matches('/').to_string(),
            user_agent: user_agent.to_string(),
        }
    }

    pub async fn year_of(&self, title: &str, artist: &str) -> YearResult {
        if clean_title(title).is_empty() {
            return YearResult::NotFound;
        }
        let query = format!("recording:\"{}\" AND artist:\"{}\"", lucene(title), lucene(artist));
        let sent = self
            .http
            .client()
            .get(format!("{}/ws/2/recording", self.base))
            .query(&[("query", query.as_str()), ("fmt", "json"), ("limit", "100")])
            .header("User-Agent", &self.user_agent)
            .send()
            .await;
        let Ok(resp) = sent else {
            return YearResult::TryLater;
        };
        let code = resp.status().as_u16();
        if !resp.status().is_success() {
            // another refusal would repeat for ever, so it counts as not found
            return if code == 429 || code >= 500 {
                YearResult::TryLater
            } else {
                YearResult::NotFound
            };
        }
        let Ok(body) = Http::text_capped(resp, 5_000_000).await else {
            return YearResult::TryLater;
        };
        match earliest_year(&body, title, artist) {
            Ok(Some(y)) => YearResult::Found(y),
            Ok(None) => YearResult::NotFound,
            Err(_) => YearResult::TryLater,
        }
    }
}

/// Fails on a body that is not JSON.
pub fn earliest_year(json: &str, title: &str, artist: &str) -> Result<Option<u16>> {
    let want_title = clean_title(title);
    let want_artists = artist_names(artist);
    let v: Value = serde_json::from_str(json).map_err(|e| SourceError::Parse(e.to_string()))?;
    let Some(recordings) = v["recordings"].as_array() else {
        return Ok(None);
    };
    let same_artist = |names: HashSet<String>| !names.is_disjoint(&want_artists);
    Ok(recordings
        .iter()
        .filter(|r| {
            let score = &r["score"];
            let score = score
                .as_i64()
                .or_else(|| score.as_str().and_then(|s| s.parse().ok()))
                .unwrap_or(0);
            score >= 90 && clean_title(r["title"].as_str().unwrap_or("")) == want_title
        })
        .filter(|r| {
            r["artist-credit"].as_array().is_some_and(|credits| {
                credits.iter().any(|c| {
                    [&c["name"], &c["artist"]["name"]]
                        .iter()
                        .filter_map(|n| n.as_str())
                        .any(|n| same_artist(artist_names(n)))
                })
            })
        })
        .filter_map(|r| r["first-release-date"].as_str()?.get(..4)?.parse::<u16>().ok())
        .filter(|&y| y >= 1900)
        .min())
}
