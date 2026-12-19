use model::QueueSong;
use platform::MediaCommand as M;

/// What a media key, the tray or the bot asked of the player, as the player's own command.
pub fn player_command(c: M) -> audio::Command {
    use audio::Command as C;
    let queued = |songs: Vec<model::Song>| songs.into_iter().map(QueueSong::from).collect();
    match c {
        M::Toggle => C::Toggle,
        M::Pause => C::Pause,
        M::Resume => C::Resume,
        M::Next => C::Next,
        M::Previous => C::Previous,
        M::Seek(ms) => C::Seek(ms),
        M::SetVolume(v) => C::SetVolume(v),
        M::SetRepeat(r) => C::SetRepeat(r),
        M::SetShuffle(on) => C::SetShuffle(on),
        M::PlayNext(s) => C::PlayNext(queued(s)),
        M::AddToQueue(s) => C::AddToQueue(queued(s)),
    }
}
