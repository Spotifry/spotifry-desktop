/// Things the player can say went wrong; the messages are shown to people as they are.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AudioError {
    #[error("There's no sound output on this computer.")]
    NoOutput,
    #[error("Couldn't open the sound output. Check your speakers or headphones.")]
    OutputFailed,
    #[error("This song's file looks damaged, so it can't play.")]
    Damaged,
    #[error("This song comes in a format Spotifry can't play yet.")]
    Unsupported,
    #[error("This song has no sound in it.")]
    NoSound,
    #[error("Couldn't download this song. Check your connection and try again.")]
    Download,
    #[error("The connection dropped partway through this song.")]
    Dropped,
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Http(String),
}
