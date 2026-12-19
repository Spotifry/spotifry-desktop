//! Cover pictures: the sizes asked for, reading them safely, and their colour.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const MAX_COVER: u64 = 10 * 1024 * 1024;

/// A YouTube thumbnail or a Google image address at the size asked for; anything else is unchanged.
pub fn art_at(url: &str, large: bool) -> String {
    if let Some(rest) = url.strip_prefix("https://i.ytimg.com/vi/")
        && let Some((id, _)) = rest.split_once('/')
        && !id.is_empty()
    {
        let name = if large { "hq720" } else { "mqdefault" };
        return format!("https://i.ytimg.com/vi/{id}/{name}.jpg");
    }
    let size = if large { 544 } else { 160 };
    // `=w<digits>-h<digits>`, the first one
    for (i, _) in url.match_indices("=w") {
        let tail = &url[i + 2..];
        let w = tail.chars().take_while(char::is_ascii_digit).count();
        let Some(h_part) = tail[w..].strip_prefix("-h") else {
            continue;
        };
        let h = h_part.chars().take_while(char::is_ascii_digit).count();
        if w > 0 && h > 0 {
            let end = i + 2 + w + 2 + h;
            return format!("{}=w{size}-h{size}{}", &url[..i], &url[end..]);
        }
    }
    url.to_string()
}

/// Some videos have no 720p frame; the small 16:9 one every video has stands in for it.
fn smaller_video_frame(url: &str) -> Option<String> {
    url.strip_prefix("https://i.ytimg.com/vi/")?
        .strip_suffix("/hq720.jpg")
        .map(|id| format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"))
}

/// Reads cover pictures off the UI thread: web addresses (capped) and files inside the allowed folders.
/// Shared with the app, which refreshes it every frame.
pub type Folders = Arc<Mutex<Vec<PathBuf>>>;

pub struct CoverFetcher {
    pub http: sources::Http,
    pub rt: tokio::runtime::Handle,
    /// The data folder and the music folder; swap the contents when the music folder changes.
    pub folders: Folders,
}

impl engine::Fetcher for CoverFetcher {
    fn fetch(&self, source: &str) -> Result<Vec<u8>, String> {
        let folders = self.folders.lock().map_err(|e| e.to_string())?.clone();
        let result = self.read(source, &folders);
        if let Err(e) = &result {
            let head: String = source.chars().take(80).collect();
            log::warn!("cover failed: {head}: {e}");
        }
        result
    }
}

impl CoverFetcher {
    fn read(&self, source: &str, folders: &[PathBuf]) -> Result<Vec<u8>, String> {
        if !engine::cover_allowed(source, folders) {
            return Err("not an allowed place".into());
        }
        let lower = source.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            let (http, url) = (self.http.clone(), source.to_string());
            return self.rt.block_on(async move {
                let get = |url: String| {
                    let http = http.clone();
                    async move {
                        let resp = http
                            .client()
                            .get(&url)
                            .header("User-Agent", http.app_agent())
                            .send()
                            .await
                            .and_then(|r| r.error_for_status())
                            .map_err(|e| e.without_url().to_string())?;
                        sources::Http::bytes_capped(resp, MAX_COVER)
                            .await
                            .map_err(|e| e.to_string())
                    }
                };
                match (get(url.clone()).await, smaller_video_frame(&url)) {
                    (Err(_), Some(small)) => get(small).await,
                    (result, _) => result,
                }
            });
        }
        if let Some(path) = source.strip_prefix("file://") {
            return audio::music_folder::art(Path::new(path)).ok_or_else(|| "no picture in the file".to_string());
        }
        std::fs::read(source).map_err(|e| e.to_string())
    }
}

/// The cover's main colour once it has loaded, a dark grey for a cover with no colour in it; `None` while it loads.
pub fn tint_of(ui: &engine::Ui, url: &str) -> Option<engine::Color> {
    ui.images.colors(url).map(cover_tint)
}

/// `tint_of`, but while a new cover's colours load it keeps the last one shown under `key`, so the page doesn't swing
/// to the accent (or slate) and back between songs.
pub fn held_tint(ui: &mut engine::Ui, key: engine::Id, url: Option<&str>) -> Option<engine::Color> {
    let now = url.and_then(|u| tint_of(ui, u));
    let held = ui.memory::<Option<engine::Color>>(key);
    if now.is_some() || url.is_none() {
        *held = now;
    }
    *held
}

/// A grey cover's average with its last trace of hue taken out, so it never borrows the accent's orange.
pub fn cover_tint(c: engine::ImageColors) -> engine::Color {
    c.dominant.unwrap_or_else(|| {
        let v = (c.average.r + c.average.g + c.average.b) / 3.0;
        engine::Color::rgba(v, v, v, 1.0)
    })
}

#[cfg(test)]
mod frame_tests {
    #[test]
    fn a_missing_720p_frame_falls_back_to_the_small_one() {
        assert_eq!(
            super::smaller_video_frame("https://i.ytimg.com/vi/abc/hq720.jpg").as_deref(),
            Some("https://i.ytimg.com/vi/abc/mqdefault.jpg")
        );
        assert_eq!(
            super::smaller_video_frame("https://i.ytimg.com/vi/abc/mqdefault.jpg"),
            None
        );
        assert_eq!(
            super::smaller_video_frame("https://lh3.googleusercontent.com/x=w544-h544"),
            None
        );
    }
}

#[cfg(test)]
mod tint_tests {
    use super::cover_tint;
    use engine::{Color, ImageColors};

    #[test]
    fn grey_cover_tints_grey() {
        let average = Color::rgba(0.30, 0.28, 0.26, 1.0);
        let c = cover_tint(ImageColors {
            dominant: None,
            average,
        });
        assert_eq!((c.r, c.g), (c.g, c.b));
        let red = Color::rgba(0.8, 0.1, 0.1, 1.0);
        assert_eq!(
            cover_tint(ImageColors {
                dominant: Some(red),
                average
            }),
            red
        );
    }
}
