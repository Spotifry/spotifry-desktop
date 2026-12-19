//! Search and suggestions: the `Catalog` methods the facade will forward to.

use super::parse::{parse_search_pages, parse_search_tracks, parse_suggestions};
use super::{InnerTube, WEB_REMIX};
use crate::{Http, PageLink, Result, SearchType, Suggestions, Track};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

pub struct YouTube {
    pub(crate) tube: InnerTube,
    pub(crate) data_dir: PathBuf,
    pub(crate) players: super::cipher::Players,
}

impl YouTube {
    /// `data_dir` is where an own copy of yt-dlp may sit (`<data_dir>/bin`).
    pub fn new(http: Http, music_origin: &str, www_origin: &str, data_dir: impl Into<PathBuf>) -> Arc<Self> {
        Arc::new(YouTube {
            tube: InnerTube::new(http, music_origin, www_origin),
            data_dir: data_dir.into(),
            players: Default::default(),
        })
    }

    /// The search filter ("params") for each kind, as the YouTube Music site sends it.
    pub fn search_params(kind: SearchType) -> &'static str {
        match kind {
            SearchType::Songs => "EgWKAQIIAWoKEAkQBRAKEAMQBA==",
            SearchType::Videos => "EgWKAQIQAWoKEAkQChAFEAMQBA==",
            SearchType::Albums => "EgWKAQIYAWoKEAkQChAFEAMQBA==",
            SearchType::Artists => "EgWKAQIgAWoKEAkQChAFEAMQBA==",
            SearchType::Playlists => "EgeKAQQoAEABagwQDhAKEAMQBBAJEAU=",
        }
    }

    async fn find(&self, query: &str, kind: SearchType) -> Result<super::Json> {
        let body = json!({"query": query, "params": Self::search_params(kind)});
        self.tube.post("search", &WEB_REMIX, body).await
    }

    pub async fn search(&self, query: &str, kind: SearchType) -> Result<Vec<Track>> {
        Ok(parse_search_tracks(&self.find(query, kind).await?))
    }

    pub async fn search_pages(&self, query: &str, kind: SearchType) -> Result<Vec<PageLink>> {
        Ok(parse_search_pages(&self.find(query, kind).await?, kind))
    }

    /// Any failure gives an empty value.
    pub async fn suggestions(&self, query: &str) -> Suggestions {
        if query.trim().is_empty() {
            return Suggestions::default();
        }
        match self
            .tube
            .post("music/get_search_suggestions", &WEB_REMIX, json!({"input": query}))
            .await
        {
            Ok(j) => parse_suggestions(&j.0.to_string()),
            Err(e) => {
                log::warn!("search suggestions failed: {e}");
                Suggestions::default()
            }
        }
    }
}
