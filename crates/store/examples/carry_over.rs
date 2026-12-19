//! `carry_over <dir>`: opens a copy of a data folder and prints what is in it. Never writes to `<dir>`.
use std::path::Path;
use store::{DataPaths, Store};

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let from = std::env::args().nth(1).ok_or("usage: carry_over <data folder>")?;
    let work = tempfile::tempdir()?.keep();
    copy(Path::new(&from), &work)?;
    let s = Store::open(DataPaths::at(work.clone()))?;
    let mb = s.settings.cache_mb();
    s.settings.set_cache_mb(mb + 1);
    s.settings.set_cache_mb(mb);
    let backup = s
        .backups(env!("CARGO_PKG_VERSION"))
        .save_to(&work.join("carry-over-backup.zip"), 0)?;
    println!("songs {}", s.db.all_songs()?.len());
    println!("playlists {}", s.db.playlists()?.len());
    println!("listens {}", s.db.listen_count()?);
    println!("settings {}", s.prefs.all().len());
    println!("backup: {}", backup.summary());
    println!("copy is in {}", work.display());
    Ok(())
}
