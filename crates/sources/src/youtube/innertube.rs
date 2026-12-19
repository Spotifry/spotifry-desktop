use super::{Json, YtClient};
use crate::http::{net_error, status_error};
use crate::{Http, Result, SourceError};
use std::sync::RwLock;

const MAX_ANSWER: u64 = 20_000_000;

pub struct InnerTube {
    http: Http,
    music_origin: String,
    www_origin: String,
    visitor: RwLock<Option<String>>,
}

impl InnerTube {
    pub fn new(http: Http, music_origin: &str, www_origin: &str) -> Self {
        InnerTube {
            http,
            music_origin: music_origin.trim_end_matches('/').to_string(),
            www_origin: www_origin.trim_end_matches('/').to_string(),
            visitor: RwLock::new(None),
        }
    }

    pub fn visitor(&self) -> Option<String> {
        self.visitor.read().expect("visitor lock").clone()
    }

    pub fn reset_visitor(&self) {
        *self.visitor.write().expect("visitor lock") = None;
    }

    pub async fn post(&self, endpoint: &str, client: &YtClient, mut body: serde_json::Value) -> Result<Json> {
        let base = if client.browser_headers {
            &self.music_origin
        } else {
            &self.www_origin
        };
        // An endpoint may carry its own query (continuations do).
        let sep = if endpoint.contains('?') { '&' } else { '?' };
        let url = format!("{base}/youtubei/v1/{endpoint}{sep}prettyPrint=false");
        let visitor = self.visitor();
        body["context"] = client.context(visitor.as_deref());
        let mut req = self
            .http
            .client()
            .post(&url)
            .header("User-Agent", client.user_agent)
            .header("Accept-Language", "en-US,en;q=0.9")
            .header("X-YouTube-Client-Name", client.id.to_string())
            .header("X-YouTube-Client-Version", client.version)
            .json(&body);
        if client.browser_headers {
            req = req
                .header("Origin", client.origin)
                .header("X-Origin", client.origin)
                .header("Referer", format!("{}/", client.origin));
        }
        if let Some(v) = &visitor {
            req = req.header("X-Goog-Visitor-Id", v);
        }
        let host = base.split("//").last().unwrap_or(base).to_string();
        let resp = req.send().await.map_err(|e| net_error(&e, &host))?;
        if !resp.status().is_success() {
            return Err(status_error(resp.status().as_u16(), &host));
        }
        let bytes = Http::bytes_capped(resp, MAX_ANSWER).await?;
        let json = Json::from_slice(&bytes).map_err(SourceError::Parse)?;
        if let Some(v) = json.get("responseContext").get("visitorData").str() {
            let mut slot = self.visitor.write().expect("visitor lock");
            if slot.is_none() {
                *slot = Some(v.to_string());
            }
        }
        Ok(json)
    }
}

impl InnerTube {
    pub(crate) fn http(&self) -> &Http {
        &self.http
    }

    pub(crate) fn www_origin(&self) -> &str {
        &self.www_origin
    }
}
