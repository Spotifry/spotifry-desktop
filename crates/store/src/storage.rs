use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StorageUse {
    pub songs: u64,
    pub covers: u64,
    pub replay: u64,
    pub database: u64,
}

impl StorageUse {
    pub fn total(&self) -> u64 {
        self.songs + self.covers + self.replay + self.database
    }
}

fn files_under(dir: &Path, each: &mut dyn FnMut(&Path, u64)) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        match e.metadata() {
            Ok(m) if m.is_dir() => files_under(&p, each),
            Ok(m) => each(&p, m.len()),
            Err(_) => {}
        }
    }
}

/// Sizes of the folders the settings page lists; anything missing counts as zero.
pub fn measure_storage(root: &Path, replay: &Path) -> StorageUse {
    let mut u = StorageUse::default();
    files_under(&root.join("songs"), &mut |p, n| {
        if p.extension().is_some_and(|e| e == "jpg") {
            u.covers += n;
        } else {
            u.songs += n;
        }
    });
    files_under(replay, &mut |_, n| u.replay += n);
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Ok(m) = e.metadata()
                && m.is_file()
                && (name.starts_with("music.db") || name.ends_with(".json"))
            {
                u.database += m.len();
            }
        }
    }
    u
}

pub fn size_text(bytes: u64) -> String {
    const MB: u64 = 1 << 20;
    const GB: u64 = 1 << 30;
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{} MB", bytes / MB)
    } else {
        format!("{} KB", bytes >> 10)
    }
}
