//! The Room version 9 schema as plain SQL, and the upgrades from versions 1 to 8 (same SQL as the Kotlin app's `STEPS`).

pub const CREATE_V9: [&str; 9] = [
    "CREATE TABLE IF NOT EXISTS `songs` (`id` TEXT NOT NULL, `title` TEXT NOT NULL, `artist` TEXT NOT NULL, `durationSec` INTEGER NOT NULL, `thumbnailUrl` TEXT, `savedAt` INTEGER, `filePath` TEXT, `thumbPath` TEXT, PRIMARY KEY(`id`))",
    "CREATE TABLE IF NOT EXISTS `playlists` (`id` INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, `name` TEXT NOT NULL, `createdAt` INTEGER NOT NULL, `cover` TEXT, `nameStyle` TEXT, `nameLogo` TEXT, `logoTint` INTEGER NOT NULL DEFAULT 1, `nameShow` TEXT)",
    "CREATE TABLE IF NOT EXISTS `playlist_songs` (`playlistId` INTEGER NOT NULL, `songId` TEXT NOT NULL, `position` INTEGER NOT NULL, `addedAt` INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(`playlistId`, `songId`), FOREIGN KEY(`playlistId`) REFERENCES `playlists`(`id`) ON UPDATE NO ACTION ON DELETE CASCADE )",
    "CREATE TABLE IF NOT EXISTS `history` (`songId` TEXT NOT NULL, `playedAt` INTEGER NOT NULL, PRIMARY KEY(`songId`))",
    "CREATE TABLE IF NOT EXISTS `plays` (`songId` TEXT NOT NULL, `count` INTEGER NOT NULL, `lastPlayedAt` INTEGER NOT NULL, PRIMARY KEY(`songId`))",
    "CREATE TABLE IF NOT EXISTS `listens` (`startedAt` INTEGER NOT NULL, `songId` TEXT NOT NULL, `secondsHeard` INTEGER NOT NULL, `skipped` INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(`startedAt`))",
    "CREATE TABLE IF NOT EXISTS `song_years` (`songId` TEXT NOT NULL, `year` INTEGER, `checkedAt` INTEGER NOT NULL, PRIMARY KEY(`songId`))",
    "CREATE TABLE IF NOT EXISTS `song_notes` (`songId` TEXT NOT NULL, `text` TEXT NOT NULL, `editedAt` INTEGER NOT NULL, PRIMARY KEY(`songId`))",
    "CREATE TABLE IF NOT EXISTS `related` (`seedId` TEXT NOT NULL, `songId` TEXT NOT NULL, `position` INTEGER NOT NULL, `fetchedAt` INTEGER NOT NULL, PRIMARY KEY(`seedId`, `songId`))",
];

/// Room writes its identity hash after creating or migrating the file; the Kotlin app checks it on open.
pub const ROOM_SETUP: [&str; 2] = [
    "CREATE TABLE IF NOT EXISTS room_master_table (id INTEGER PRIMARY KEY,identity_hash TEXT)",
    "INSERT OR REPLACE INTO room_master_table (id,identity_hash) VALUES(42, 'e39eca44a3c6a9fb9257b67c7a0af7ed')",
];

/// Each upgrade as (version it starts from, SQL), oldest first.
pub const STEPS: [(i64, &[&str]); 8] = [
    (
        1,
        &[
            "CREATE TABLE IF NOT EXISTS `plays` (`songId` TEXT NOT NULL, `count` INTEGER NOT NULL, `lastPlayedAt` INTEGER NOT NULL, PRIMARY KEY(`songId`))",
        ],
    ),
    (
        2,
        &[
            "ALTER TABLE `playlist_songs` ADD COLUMN `addedAt` INTEGER NOT NULL DEFAULT 0",
            "UPDATE `playlist_songs` SET `addedAt` = `position`",
        ],
    ),
    (
        3,
        &[
            "CREATE TABLE IF NOT EXISTS `listens` (`startedAt` INTEGER NOT NULL, `songId` TEXT NOT NULL, `secondsHeard` INTEGER NOT NULL, `skipped` INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(`startedAt`))",
        ],
    ),
    (
        4,
        &[
            "CREATE TABLE IF NOT EXISTS `song_years` (`songId` TEXT NOT NULL, `year` INTEGER, `checkedAt` INTEGER NOT NULL, PRIMARY KEY(`songId`))",
        ],
    ),
    (
        5,
        &[
            "CREATE TABLE IF NOT EXISTS `song_notes` (`songId` TEXT NOT NULL, `text` TEXT NOT NULL, `editedAt` INTEGER NOT NULL, PRIMARY KEY(`songId`))",
        ],
    ),
    (6, &["ALTER TABLE `playlists` ADD COLUMN `cover` TEXT"]),
    (
        7,
        &[
            "CREATE TABLE IF NOT EXISTS `related` (`seedId` TEXT NOT NULL, `songId` TEXT NOT NULL, `position` INTEGER NOT NULL, `fetchedAt` INTEGER NOT NULL, PRIMARY KEY(`seedId`, `songId`))",
        ],
    ),
    (
        8,
        &[
            "ALTER TABLE `playlists` ADD COLUMN nameStyle TEXT",
            "ALTER TABLE `playlists` ADD COLUMN nameLogo TEXT",
            "ALTER TABLE `playlists` ADD COLUMN logoTint INTEGER NOT NULL DEFAULT 1",
            "ALTER TABLE `playlists` ADD COLUMN nameShow TEXT",
        ],
    ),
];
