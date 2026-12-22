//! File pickers, clipboard, links and the user's Music and Pictures folders.
//! The pickers use the desktop's own dialog (xdg portal on Linux); with no portal running, kdialog or zenity.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserFolder {
    Music,
    Pictures,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    SaveBackup,
    OpenBackup,
    Folder,
    Picture,
    Skin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Kdialog,
    Zenity,
}

const BACKUP_EXT: &[&str] = &["zip"];
const PICTURE_EXT: &[&str] = &["jpg", "jpeg", "png", "webp"];

/// The user's Music or Pictures folder: the desktop's own (`user-dirs.dirs` on Linux) else `~/Music`, `~/Pictures`.
pub fn user_folder(kind: UserFolder) -> PathBuf {
    let (found, name) = match kind {
        UserFolder::Music => (dirs::audio_dir(), "Music"),
        UserFolder::Pictures => (dirs::picture_dir(), "Pictures"),
    };
    found.unwrap_or_else(|| home().join(name))
}

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// The command line of one dialog tool, with the arguments the old app used. `start` is the folder or file the
/// dialog starts at; for `SaveBackup` it is the whole suggested file path.
pub fn command(tool: Tool, kind: Pick, title: &str, start: &str) -> Vec<String> {
    let args: Vec<String> = match (tool, kind) {
        (Tool::Kdialog, Pick::SaveBackup) => vec![
            "--title",
            title,
            "--getsavefilename",
            start,
            "*.zip|Spotifry backup (*.zip)",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        (Tool::Kdialog, Pick::OpenBackup) => vec![
            "--title",
            title,
            "--getopenfilename",
            start,
            "*.zip|Spotifry backup (*.zip)",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        (Tool::Kdialog, Pick::Folder) => vec!["--title", title, "--getexistingdirectory", start]
            .into_iter()
            .map(String::from)
            .collect(),
        (Tool::Kdialog, Pick::Picture) => vec![
            "--title",
            title,
            "--getopenfilename",
            start,
            "*.jpg *.jpeg *.png *.webp|Pictures",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        (Tool::Kdialog, Pick::Skin) => vec![
            "--title",
            title,
            "--multiple",
            "--separate-output",
            "--getopenfilename",
            start,
            "*.wsz *.zip|Winamp skins",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        (Tool::Zenity, Pick::SaveBackup) => vec![
            "--file-selection".into(),
            "--save".into(),
            "--confirm-overwrite".into(),
            format!("--title={title}"),
            format!("--filename={start}"),
        ],
        (Tool::Zenity, Pick::OpenBackup) => vec![
            "--file-selection".into(),
            format!("--title={title}"),
            format!("--filename={start}"),
            "--file-filter=*.zip".into(),
        ],
        (Tool::Zenity, Pick::Folder) => vec![
            "--file-selection".into(),
            "--directory".into(),
            format!("--title={title}"),
            if start.ends_with('/') {
                format!("--filename={start}")
            } else {
                format!("--filename={start}/")
            },
        ],
        (Tool::Zenity, Pick::Skin) => vec![
            "--file-selection".into(),
            "--multiple".into(),
            "--separator=\n".into(),
            format!("--title={title}"),
            format!("--filename={start}"),
            "--file-filter=Winamp skins | *.wsz *.zip".into(),
        ],
        (Tool::Zenity, Pick::Picture) => vec![
            "--file-selection".into(),
            format!("--title={title}"),
            format!("--filename={start}"),
            "--file-filter=Pictures | *.jpg *.jpeg *.png *.webp".into(),
        ],
    };
    let name = match tool {
        Tool::Kdialog => "kdialog",
        Tool::Zenity => "zenity",
    };
    std::iter::once(name.to_string()).chain(args).collect()
}

/// The kdialog or zenity command for a picker, whichever is installed (kdialog first); None when neither is.
pub fn fallback_command(kind: Pick, title: &str, start: &str) -> Option<Vec<String>> {
    [Tool::Kdialog, Tool::Zenity]
        .into_iter()
        .map(|t| command(t, kind, title, start))
        .find(|c| on_path(&c[0]))
}

fn on_path(tool: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|d| d.join(tool).is_file())
}

/// True on Linux when no desktop portal can answer, so the pickers must go through kdialog or zenity.
#[cfg(target_os = "linux")]
async fn portal_missing() -> bool {
    async fn has_portal() -> zbus::Result<bool> {
        let conn = zbus::Connection::session().await?;
        let bus = zbus::fdo::DBusProxy::new(&conn).await?;
        let name = "org.freedesktop.portal.Desktop";
        if bus.name_has_owner(name.try_into()?).await? {
            return Ok(true);
        }
        Ok(bus.list_activatable_names().await?.iter().any(|n| n.as_str() == name))
    }
    !has_portal().await.unwrap_or(false)
}

/// Runs a dialog command; a non-zero exit or empty output is a cancel.
#[cfg(target_os = "linux")]
async fn run_fallback(cmd: Vec<String>) -> Option<PathBuf> {
    let out = tokio::process::Command::new(&cmd[0])
        .args(&cmd[1..])
        .stderr(std::process::Stdio::null())
        .output()
        .await
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let text = text.trim();
    (out.status.success() && !text.is_empty()).then(|| PathBuf::from(text))
}

/// `Some(result)` when the Linux fallback handled the pick, `None` when the normal dialog should.
#[cfg(target_os = "linux")]
async fn fallback(kind: Pick, title: &str, start: &str) -> Option<Option<PathBuf>> {
    if !portal_missing().await {
        return None;
    }
    let cmd = fallback_command(kind, title, start)?;
    Some(run_fallback(cmd).await)
}

#[cfg(not(target_os = "linux"))]
async fn fallback(_: Pick, _: &str, _: &str) -> Option<Option<PathBuf>> {
    None
}

fn with_slash(p: &Path) -> String {
    format!("{}/", p.display())
}

/// Asks where to save a backup; starts in the home folder with `default_name` filled in.
pub async fn save_backup(title: &str, default_name: &str) -> Option<PathBuf> {
    let start = home().join(default_name);
    if let Some(r) = fallback(Pick::SaveBackup, title, &start.to_string_lossy()).await {
        return r;
    }
    rfd::AsyncFileDialog::new()
        .set_title(title)
        .set_directory(home())
        .set_file_name(default_name)
        .add_filter("Spotifry backup", BACKUP_EXT)
        .save_file()
        .await
        .map(|f| f.path().to_path_buf())
}

/// Asks for a backup file to restore.
pub async fn open_backup(title: &str) -> Option<PathBuf> {
    if let Some(r) = fallback(Pick::OpenBackup, title, &with_slash(&home())).await {
        return r;
    }
    rfd::AsyncFileDialog::new()
        .set_title(title)
        .set_directory(home())
        .add_filter("Spotifry backup", BACKUP_EXT)
        .pick_file()
        .await
        .map(|f| f.path().to_path_buf())
}

/// Asks for a folder, starting in `start`.
pub async fn pick_folder(title: &str, start: &Path) -> Option<PathBuf> {
    let picked = match fallback(Pick::Folder, title, &start.to_string_lossy()).await {
        Some(r) => r,
        None => rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_directory(start)
            .pick_folder()
            .await
            .map(|f| f.path().to_path_buf()),
    };
    picked.filter(|p| p.is_dir())
}

/// Asks for a picture file, starting in the Pictures folder.
pub async fn pick_picture(title: &str) -> Option<PathBuf> {
    let start = user_folder(UserFolder::Pictures);
    let picked = match fallback(Pick::Picture, title, &with_slash(&start)).await {
        Some(r) => r,
        None => rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_directory(&start)
            .add_filter("Pictures", PICTURE_EXT)
            .pick_file()
            .await
            .map(|f| f.path().to_path_buf()),
    };
    picked.filter(|p| p.is_file())
}

/// Asks for Winamp skins, any number, starting in the home folder.
pub async fn pick_skins(title: &str) -> Vec<PathBuf> {
    let picked = match fallback(Pick::Skin, title, &with_slash(&home())).await {
        // the tools print one path per line
        Some(lines) => lines
            .and_then(|l| l.into_os_string().into_string().ok())
            .map_or_else(Vec::new, |l| l.lines().map(PathBuf::from).collect()),
        None => rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_directory(home())
            .add_filter("Winamp skins", &["wsz", "zip"])
            .pick_files()
            .await
            .map_or_else(Vec::new, |f| f.iter().map(|f| f.path().to_path_buf()).collect()),
    };
    picked.into_iter().filter(|p| p.is_file()).collect()
}

/// Puts text on the clipboard; false when it can't.
pub fn copy_text(text: &str) -> bool {
    arboard::Clipboard::new().and_then(|mut c| c.set_text(text)).is_ok()
}

pub fn paste_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

/// Opens an address in the default browser; a failure is only logged.
pub fn open_url(url: &str) {
    if let Err(e) = open::that_detached(url) {
        tracing::warn!("couldn't open {url}: {e}");
    }
}
