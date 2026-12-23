//! The backup file the phone also reads and writes.

mod file;

pub use file::*;

use crate::sync::STAMP;
use crate::{
    Db, NAME_MAX, PlaylistOrders, PrefValue, PrefsFile, RestoreQueue, Result, StoreError, about_this_device,
    clean_name, decode_artist_names, setting_types,
};
use model::{PlaylistId, SongId};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const NAME: &str = "user_name";
/// Kept when a backup brings no value for them.
const PROFILE: [&str; 3] = [NAME, "user_bio", "user_frame"];

/// Where the pictures live; `None` leaves them out of a backup and out of a restore.
#[derive(Clone, Default)]
pub struct BackupDirs {
    pub covers: Option<PathBuf>,
    pub playlist_logos: Option<PathBuf>,
    pub artist_logos: Option<PathBuf>,
}

/// Makes a [`BackupFile`] from this device, and merges one into it.
pub struct Backups {
    db: Db,
    app: PrefsFile,
    trims: PrefsFile,
    restore: RestoreQueue,
    app_version: String,
    dirs: BackupDirs,
}

/// The bytes of `dir/name` when it is a plain file name and `ok` accepts what is in it.
fn picture_in(dir: &Option<PathBuf>, name: Option<&str>, ok: fn(&[u8]) -> bool) -> Option<Vec<u8>> {
    let f = dir.as_ref()?.join(name.filter(|n| is_plain_file_name(n))?);
    std::fs::read(f).ok().filter(|b| ok(b))
}

/// Writes `bytes` as `dir/name`, and keeps the file only if `claim` says the playlist took it.
fn write_and_claim(dir: &Path, name: &str, bytes: &[u8], claim: impl FnOnce(&str) -> Result<bool>) -> Result<()> {
    let f = dir.join(name);
    if std::fs::create_dir_all(dir)
        .and_then(|_| std::fs::write(&f, bytes))
        .is_err()
    {
        let _ = std::fs::remove_file(&f);
        return Ok(());
    }
    if !claim(name).inspect_err(|_| drop(std::fs::remove_file(&f)))? {
        let _ = std::fs::remove_file(&f);
    }
    Ok(())
}

impl Backups {
    pub fn new(
        db: Db,
        app: PrefsFile,
        trims: PrefsFile,
        restore: RestoreQueue,
        app_version: String,
        dirs: BackupDirs,
    ) -> Backups {
        Backups {
            db,
            app,
            trims,
            restore,
            app_version,
            dirs,
        }
    }

    pub fn build(&self, now: i64) -> Result<BackupFile> {
        let here = |id: &SongId| !id.is_local();
        let mut rows: BTreeMap<i64, Vec<BackupPlaylistSong>> = BTreeMap::new();
        for r in self.db.all_playlist_songs()?.into_iter().filter(|r| here(&r.song_id)) {
            rows.entry(r.playlist_id.0).or_default().push(BackupPlaylistSong {
                song_id: r.song_id.0,
                added_at: r.added_at,
            });
        }
        let songs = self
            .db
            .all_songs()?
            .into_iter()
            .filter(|s| here(&s.id))
            .map(|mut s| {
                s.saved_at = s.file_path.is_some().then(|| s.saved_at.unwrap_or(0));
                s.file_path = None;
                s.thumb_path = None;
                s
            })
            .collect();
        let playlists = self
            .db
            .all_playlists()?
            .into_iter()
            .map(|p| BackupPlaylist {
                order: self.app.get_string(&PlaylistOrders::key(p.id)),
                songs: rows.remove(&p.id.0).unwrap_or_default(),
                cover: picture_in(&self.dirs.covers, p.cover.as_deref(), is_jpeg),
                name_logo: picture_in(&self.dirs.playlist_logos, p.name_logo.as_deref(), is_png),
                name: p.name,
                created_at: p.created_at,
                name_style: p.name_style,
                name_show: p.name_show,
                logo_tint: p.logo_tint,
            })
            .collect();
        let artist_logos = decode_artist_names(self.app.get_string("artist_names").as_deref())
            .into_values()
            .filter_map(|l| l.logo_file)
            .filter_map(|n| picture_in(&self.dirs.artist_logos, Some(&n), is_png).map(|b| (n, b)))
            .collect();
        Ok(BackupFile {
            app_version: self.app_version.clone(),
            created_at: now,
            songs,
            playlists,
            history: self
                .db
                .all_history()?
                .into_iter()
                .filter(|h| here(&h.song_id))
                .collect(),
            plays: self.db.all_plays()?.into_iter().filter(|p| here(&p.song_id)).collect(),
            listens: self.db.plain_listens()?,
            settings: self
                .app
                .all()
                .into_iter()
                .filter(|(k, v)| !about_this_device(k) && !matches!(v, PrefValue::Raw(_)))
                .collect(),
            trims: self
                .trims
                .all()
                .into_iter()
                .filter(|(k, _)| !k.starts_with(crate::LOCAL_PREFIX) && !k.starts_with(STAMP))
                .filter_map(|(k, v)| if let PrefValue::Str(s) = v { Some((k, s)) } else { None })
                .collect(),
            notes: self.db.all_notes()?.into_iter().filter(|n| here(&n.song_id)).collect(),
            artist_logos,
        })
    }

    /// The backup's settings this app can't read as the right type: they are left out and this device's value stays.
    pub fn unusable_settings(&self, b: &BackupFile) -> BTreeSet<String> {
        let (types, here) = (setting_types(), self.app.all());
        b.settings
            .iter()
            .filter(|(k, v)| {
                let expected = types.get(*k).copied().or_else(|| match here.get(*k) {
                    Some(PrefValue::Raw(_)) | None => None,
                    Some(h) => Some(h.type_name()),
                });
                expected.is_some_and(|t| t != v.type_name())
            })
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// The library merges in one transaction first, so a failure there leaves everything as it was; a failure after it
    /// is `PartlyApplied`. Returns how many settings were left out.
    pub fn restore(&self, b: &BackupFile, now: i64) -> Result<usize> {
        let ids = self.db.merge_backup(b)?;
        self.apply_the_rest(b, &ids, now)
            .map_err(|e| StoreError::PartlyApplied(Box::new(e)))?;
        Ok(self.unusable_settings(b).len())
    }

    fn apply_the_rest(&self, b: &BackupFile, ids: &[(PlaylistId, bool)], now: i64) -> Result<()> {
        let have: BTreeSet<SongId> = self.db.saved_ids()?.into_iter().collect();
        let mut saved: Vec<_> = b.songs.iter().filter(|s| s.saved_at.is_some()).collect();
        // oldest first: each download is stamped with its own time, so the Saved page comes back in its old order
        saved.sort_by_key(|s| s.saved_at);
        let waiting: Vec<SongId> = saved
            .iter()
            .map(|s| s.id.clone())
            .filter(|i| !have.contains(i))
            .collect();
        self.restore.add(&waiting)?;

        // without its stamps, the next sync starts over instead of reporting what the backup lacks as removed
        self.trims.update(|map| {
            map.retain(|k, _| !k.starts_with(STAMP));
            for (k, v) in b.trims.iter().filter(|(k, _)| !k.starts_with(STAMP)) {
                map.entry(k.clone()).or_insert_with(|| PrefValue::Str(v.clone()));
            }
        })?;

        let unusable = self.unusable_settings(b);
        let mut e = self.app.edit();
        for k in self.app.all().keys() {
            let keeps_name = PROFILE.contains(&k.as_str()) && !b.settings.contains_key(k);
            if k.starts_with(STAMP) || !(about_this_device(k) || unusable.contains(k) || keeps_name) {
                e = e.remove(k);
            }
        }
        for (k, v) in b
            .settings
            .iter()
            .filter(|(k, _)| !about_this_device(k) && !unusable.contains(*k))
        {
            e = match v {
                PrefValue::Str(s) if k == NAME => e.put(k, PrefValue::Str(clean_name(s, NAME_MAX))),
                v => e.put(k, v.clone()),
            };
        }
        // a playlist already here keeps the order picked here
        for (p, (id, made)) in b.playlists.iter().zip(ids) {
            if let (true, Some(o)) = (*made, &p.order) {
                e = e.put_string(&PlaylistOrders::key(*id), Some(o));
            }
        }
        // a device with a restored library has no use for the first-launch screens, and badges earned in it aren't news
        e.put_bool("first_launch_seen", true)
            .put_string("badges_seen", Some("*"))
            .commit()?;

        for (p, (id, _)) in b.playlists.iter().zip(ids) {
            if let (Some(dir), Some(jpeg)) = (&self.dirs.covers, &p.cover) {
                write_and_claim(dir, &format!("{}-{now}.jpg", id.0), jpeg, |n| {
                    self.db.set_cover_if_none(*id, n)
                })?;
            }
            if let (Some(dir), Some(png)) = (&self.dirs.playlist_logos, &p.name_logo) {
                write_and_claim(dir, &format!("{}-{now}.png", id.0), png, |n| {
                    self.db.set_name_logo_if_none(*id, n)
                })?;
            }
        }
        if let Some(dir) = &self.dirs.artist_logos {
            for (n, png) in b.artist_logos.iter().filter(|(n, _)| is_plain_file_name(n)) {
                let f = dir.join(n);
                // names carry a time and a random part, so a file already here under that name is the same logo
                if !f.exists()
                    && std::fs::create_dir_all(dir)
                        .and_then(|_| std::fs::write(&f, png))
                        .is_err()
                {
                    let _ = std::fs::remove_file(&f);
                }
            }
        }
        Ok(())
    }

    /// Builds the backup and writes it to `path` through `<path>.part`, so a crash never leaves half a file.
    pub fn save_to(&self, path: &Path, now: i64) -> Result<BackupFile> {
        let b = self.build(now)?;
        let mut part = path.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        let done = std::fs::File::create(&part)
            .map_err(StoreError::from)
            .and_then(|f| write_backup(&b, f))
            .and_then(|_| std::fs::rename(&part, path).map_err(StoreError::from));
        if done.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        done.map(|_| b)
    }

    /// Reads a backup file and counts the settings a restore would leave out. Changes nothing.
    pub fn read_from(&self, path: &Path) -> Result<(BackupFile, usize)> {
        let b = read_backup(std::fs::File::open(path)?)?;
        let n = self.unusable_settings(&b).len();
        Ok((b, n))
    }
}
