use crate::{Result, SourceError};
use std::time::Duration;

pub const BROWSER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; rv:128.0) Gecko/20100101 Firefox/128.0";

/// One shared client; each call sets its own User-Agent.
#[derive(Clone)]
pub struct Http {
    client: reqwest::Client,
    version: String,
}

impl Http {
    pub fn new(app_version: &str) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(5)
            .build()
            .expect("the http client settings are valid");
        Http {
            client,
            version: app_version.to_string(),
        }
    }

    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    pub fn app_agent(&self) -> String {
        format!(
            "Spotifry/{} (+https://github.com/Spotifry/spotifry-desktop)",
            self.version
        )
    }

    pub async fn text_capped(resp: reqwest::Response, max: u64) -> Result<String> {
        let bytes = Self::bytes_capped(resp, max).await?;
        String::from_utf8(bytes).map_err(|_| SourceError::Parse("not text".into()))
    }

    pub async fn bytes_capped(mut resp: reqwest::Response, max: u64) -> Result<Vec<u8>> {
        let too_big = || SourceError::Parse(format!("an answer over {} MB", max / 1_000_000));
        if resp.content_length().is_some_and(|n| n > max) {
            return Err(too_big());
        }
        let host = resp.url().host_str().unwrap_or("the server").to_string();
        let mut out = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| net_error(&e, &host))? {
            if out.len() as u64 + chunk.len() as u64 > max {
                return Err(too_big());
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }
}

/// Timeouts and connect failures name the host; anything else reads as a network failure too.
pub fn net_error(e: &reqwest::Error, host: &str) -> SourceError {
    match e.status() {
        Some(s) => status_error(s.as_u16(), host),
        None => SourceError::Network(host.to_string()),
    }
}

/// 401/403/429 are refusals, 5xx are network trouble, the rest is an answer we can't use.
pub fn status_error(code: u16, what: &str) -> SourceError {
    match code {
        401 | 403 | 429 => SourceError::Refused(format!("HTTP {code}")),
        500..=599 => SourceError::Network(format!("HTTP {code}")),
        404 => SourceError::NotFound,
        _ => SourceError::Parse(format!("HTTP {code} from {what}")),
    }
}
