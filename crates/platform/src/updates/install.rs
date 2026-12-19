use super::Release;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};

use super::System;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallKind {
    /// The running AppImage, replaced in place.
    AppImage(PathBuf),
    /// The .msi is downloaded and run.
    Msi,
    /// Only the release page opens.
    OpenPage,
}

/// How this copy can update itself. `appimage_env` is `$APPIMAGE`, `exe_dir` the folder of the running program.
pub fn install_kind(sys: System, appimage_env: Option<&str>, exe_dir: &Path) -> InstallKind {
    match sys {
        System::Linux => match appimage_env.map(PathBuf::from) {
            Some(p) if p.is_file() => InstallKind::AppImage(p),
            _ => InstallKind::OpenPage,
        },
        // the portable zip has a file called "portable" next to the program
        System::Windows if exe_dir.join("portable").exists() => InstallKind::OpenPage,
        System::Windows => InstallKind::Msi,
        System::Mac => InstallKind::OpenPage,
    }
}

/// Streams the release file into `target`, calling `progress(percent)` as it grows, and checks size and checksum.
pub(super) async fn download(
    http: &reqwest::Client,
    r: &Release,
    target: &Path,
    mut progress: impl FnMut(u64),
) -> Result<(), String> {
    let resp = http.get(&r.file).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("GitHub said {}", resp.status().as_u16()));
    }
    let total = resp.content_length().filter(|n| *n > 0).unwrap_or(r.size);
    let mut out = std::fs::File::create(target).map_err(|e| e.to_string())?;
    let (mut sum, mut done) = (Sha256::new(), 0u64);
    let mut body = resp.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        // shortcut: blocking writes on the runtime thread, fine for 64 KiB chunks to a local disk
        out.write_all(&chunk).map_err(|e| e.to_string())?;
        sum.update(&chunk);
        done += chunk.len() as u64;
        if let Some(pct) = (done * 100).checked_div(total) {
            progress(pct);
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    let hex: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let ok = (r.size == 0 || done == r.size) && r.sha256.as_ref().is_none_or(|s| *s == hex);
    ok.then_some(()).ok_or_else(|| "not the file GitHub lists".into())
}

/// Moves `downloaded` over `target` in one step, so the app is never half-replaced; the running copy keeps working.
pub(super) fn swap_in(downloaded: &Path, target: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(downloaded, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    std::fs::rename(downloaded, target).map_err(|e| e.to_string())
}

/// Opens an address in the browser.
pub type Opener = std::sync::Arc<dyn Fn(&str) + Send + Sync>;
