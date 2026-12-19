//! Fallback for when YouTube refuses every direct client: ask yt-dlp, if the user installed it. Nothing is bundled.

use super::links::is_youtube_id;
use crate::{Result, SourceError, Stream};
use serde_json::Value;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

const TIMEOUT: Duration = Duration::from_secs(30);
const EXE: &str = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };

/// `<data_dir>/bin/yt-dlp` first, then `PATH`.
pub fn find_ytdlp(data_dir: &Path) -> Option<PathBuf> {
    find_ytdlp_in(data_dir, std::env::var_os("PATH"))
}

pub fn find_ytdlp_in(data_dir: &Path, path_var: Option<OsString>) -> Option<PathBuf> {
    let own = data_dir.join("bin").join(EXE);
    if own.is_file() {
        return Some(own);
    }
    std::env::split_paths(&path_var?)
        .map(|d| d.join(EXE))
        .find(|p| p.is_file())
}

pub async fn resolve_ytdlp(bin: &Path, id: &str, low: bool, now: i64) -> Result<Stream> {
    if !is_youtube_id(id) {
        return Err(SourceError::NoAudio(format!("not a youtube id: {id}")));
    }
    let format = if low {
        "worstaudio"
    } else {
        "bestaudio[acodec=opus]/bestaudio[ext=m4a]/bestaudio"
    };
    let mut cmd = Command::new(bin);
    cmd.args(["--no-warnings", "--no-playlist", "-j", "-f", format, "--"])
        .arg(format!("https://music.youtube.com/watch?v={id}"))
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let out = tokio::time::timeout(TIMEOUT, cmd.output())
        .await
        .map_err(|_| SourceError::NoAudio("yt-dlp took too long".into()))?
        .map_err(|e| SourceError::NoAudio(format!("couldn't run yt-dlp: {e}")))?;
    if !out.status.success() {
        return Err(SourceError::NoAudio(format!("yt-dlp failed for {id}")));
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|e| SourceError::Parse(format!("yt-dlp: {e}")))?;
    let url = v["url"]
        .as_str()
        .ok_or_else(|| SourceError::NoAudio(format!("yt-dlp gave no url for {id}")))?;
    let mime = match v["ext"].as_str().unwrap_or("m4a") {
        "m4a" | "mp4" => "audio/mp4".to_string(),
        ext => format!("audio/{ext}"),
    };
    let expires_at = url
        .split(['?', '&'])
        .find_map(|p| p.strip_prefix("expire="))
        .and_then(|s| s.parse::<i64>().ok())
        .map(|s| s * 1000)
        .unwrap_or(now + 5 * 3600 * 1000);
    Ok(Stream {
        url: url.to_string(),
        mime,
        bitrate: v["abr"].as_f64().map(|b| b.round() as u32),
        sample_rate: v["asr"].as_u64().and_then(|n| u32::try_from(n).ok()),
        headers: v["http_headers"]
            .as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default(),
        origin: "youtube".into(),
        expires_at: Some(expires_at),
    })
}
