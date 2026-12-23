#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("disk: {0}")]
    Io(#[from] std::io::Error),
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("music.db is version {0}; this app reads up to 9")]
    NewerDatabase(i64),
    /// Shown to the listener as it is (backup messages).
    #[error("{0}")]
    Backup(String),
    /// Never names library content, so it can be logged.
    #[error("sync: {0}")]
    Sync(&'static str),
    #[error("sync: the other device sent something this app can't use")]
    SyncMessage,
    /// The library merged, but settings, trims or the download list may not have been written.
    #[error("restored only in part: {0}")]
    PartlyApplied(Box<StoreError>),
}

pub type Result<T> = std::result::Result<T, StoreError>;
