//! The list of GitHub releases, as the server sent it. Picking an update and reading the change log are other crates' work.
use crate::Result;
use crate::http::{Http, net_error, status_error};

/// The real address; the repo handoff changes this one line.
pub const RELEASES_URL: &str = "https://api.github.com/repos/Spotifry/spotifry-desktop/releases?per_page=30";
const MAX_BYTES: u64 = 2 * 1024 * 1024;

pub struct Releases {
    http: Http,
    url: String,
}

impl Releases {
    pub fn new(http: Http, url: String) -> Self {
        // debug builds only: lets a manual update check point at a local server
        let url = if cfg!(debug_assertions) {
            std::env::var("SPOTIFRY_RELEASES_API").unwrap_or(url)
        } else {
            url
        };
        Releases { http, url }
    }

    /// The releases JSON, unchanged.
    pub async fn fetch(&self) -> Result<String> {
        let resp = self
            .http
            .client()
            .get(&self.url)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", self.http.app_agent())
            .timeout(std::time::Duration::from_secs(15))
            .send()
            .await
            .map_err(|e| net_error(&e, "github.com"))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(status_error(status.as_u16(), "github.com"));
        }
        Http::text_capped(resp, MAX_BYTES).await
    }
}
