//! The skins the listener has added, one `.wsz` each in `skins/` of the app's data folder.

use super::skin::{self, Skin, SkinError};
use std::path::{Path, PathBuf};

const MAX_FILE: u64 = 32 * 1024 * 1024;
const OLD_NAME: &str = "My skin";

fn folder(root: &Path) -> PathBuf {
    root.join("skins")
}

fn at(root: &Path, name: &str) -> PathBuf {
    folder(root).join(format!("{name}.wsz"))
}

fn read(path: &Path) -> Result<Vec<u8>, SkinError> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_FILE) {
        return Err(SkinError::TooBig);
    }
    std::fs::read(path).map_err(|_| SkinError::NotASkin)
}

/// Copies a picked file in and gives back the name it is kept under.
pub fn add(root: &Path, from: &Path) -> Result<String, SkinError> {
    let bytes = read(from)?;
    skin::load(&bytes)?;
    let stem = from
        .file_stem()
        .map_or_else(|| "Skin".into(), |s| s.to_string_lossy().into_owned());
    let mut name = stem.clone();
    let mut n = 1;
    while let Ok(kept) = std::fs::read(at(root, &name)) {
        if kept == bytes {
            return Ok(name);
        }
        n += 1;
        name = format!("{stem} {n}");
    }
    std::fs::create_dir_all(folder(root))
        .and_then(|()| std::fs::write(at(root, &name), &bytes))
        .map_err(|_| SkinError::NotKept)?;
    Ok(name)
}

pub fn list(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder(root))
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let path = e.ok()?.path();
            (path.extension()? == "wsz").then(|| path.file_stem()?.to_str().map(str::to_owned))?
        })
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

pub fn load(root: &Path, name: &str) -> Result<Skin, SkinError> {
    skin::load(&read(&at(root, name))?)
}

pub fn remove(root: &Path, name: &str) {
    // gone already is as good as removed
    let _ = std::fs::remove_file(at(root, name));
}

/// Moves the single `skin.wsz` of earlier builds into the list and gives back its name.
pub fn migrate(root: &Path) -> Option<String> {
    let old = root.join("skin.wsz");
    if !old.is_file() {
        return None;
    }
    let to = at(root, OLD_NAME);
    std::fs::create_dir_all(folder(root)).ok()?;
    std::fs::rename(old, to).ok()?;
    Some(OLD_NAME.into())
}
