//! What the window and the tray need from the app's state: close to the tray, what media controls show.

use crate::AppState;
use platform::NowPlaying;

/// The window's close button hides it into the tray instead of quitting.
pub fn close_to_tray(state: &AppState) -> bool {
    state.data.settings.keep_in_tray && state.desktop.tray_on
}

/// Whether the tray should exist: the setting is on and the system can show one.
pub fn tray_wanted(state: &AppState, supported: bool) -> bool {
    state.data.settings.keep_in_tray && supported
}

/// What media controls and the tray are told, from the player's two mirrors and its position.
pub fn now_playing(state: &model::PlayerState, detail: &audio::PlayerDetail, position_ms: u64) -> NowPlaying {
    let up_next = match &detail.order {
        Some(order) => {
            let at = order
                .iter()
                .position(|&i| i == state.index)
                .map_or(order.len(), |p| p + 1);
            order[at..]
                .iter()
                .filter_map(|&i| state.queue.get(i).cloned())
                .collect()
        }
        None => state.queue.iter().skip(state.index + 1).cloned().collect(),
    };
    NowPlaying {
        song: state.current().cloned(),
        wants_play: detail.wants_play,
        playing: state.playing,
        failed: detail.failed,
        position_ms,
        duration_ms: state.duration_ms,
        repeat: state.repeat,
        shuffle: state.shuffle,
        volume: state.volume,
        queue_len: state.queue.len(),
        up_next,
    }
}
