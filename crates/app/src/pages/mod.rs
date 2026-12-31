//! 07's and 08's pages by route, and the per-page state of 06's own pages.

pub mod accent;
pub mod artists;
pub mod backup;
pub mod bulk_save;
pub mod colour_dialog;
pub mod covers;
pub mod dialogs;
pub mod equalizer;
pub mod first_launch;
pub mod grid_zoom;
pub mod home;
pub mod home_cards;
pub mod home_discover;
pub mod home_edit;
pub mod home_layout;
pub mod home_shelves;
pub mod import_dialog;
pub mod kit;
pub mod library;
pub mod lyrics;
pub mod lyrics_motion;
pub mod mood;
pub mod music_bot;
pub mod new_year;
pub mod no_lyrics;
pub mod now_playing;
pub mod queue;
pub mod radio;
pub mod rotation;
pub mod saved_filter;
pub mod saving;
pub mod search;
pub mod settings;
pub mod share;
pub mod side_panel;
pub mod sleep_timer;
pub mod song_list;
pub mod song_menu;
pub mod speed_pitch;
pub mod toast;
pub mod trim;

pub use accent::{AccentChoice, accent_color};
pub use backup::BackupFlow;
pub use bulk_save::{LosslessDialog, save_many, show_batch_ends};
pub use covers::change_cover_dialog;
pub use dialogs::{
    ConfirmDialog, NameDialog, NoteDialog, delete_playlist_dialog, new_playlist_dialog, rename_playlist_dialog,
};
pub use equalizer::EqualizerPage;
pub use first_launch::FirstLaunch;
pub use home_cards::cards_row;
pub use import_dialog::open_import;
pub use radio::{RadioPage, on_air_line, play_station, song_cover, star_button, station_cover};
pub use rotation::RotationPage;
pub use saving::{SavingPage, save_ring, saving_chip};
pub use settings::SettingsPage;
pub use share::{PicturePage, ShareDialog, ShareTarget};
pub use sleep_timer::{SLEEP_CHOICES, corner_sleep_tag, pick_sleep, running_choice, sleep_say, sleep_tag};
pub use song_menu::{MenuExtra, SongMenu, corner_tags};
pub use speed_pitch::speed_pitch_label;

use crate::{AppCx, Page, Route};

/// Per-page state; each page task adds its own field.
#[derive(Debug, Default)]
pub struct PageStates {
    pub now_playing: now_playing::NowPlayingState,
    pub lyrics: lyrics::LyricsPage,
    pub search: search::SearchState,
    pub mood: mood::MoodState,
    pub library: library::LibraryState,
    pub list: song_list::ListState,
    pub found: song_list::FoundState,
    pub artists: artists::ArtistsState,
}

/// 07's and 08's pages; `None` for the routes 06 draws.
pub fn make_page(route: &Route, cx: &AppCx) -> Option<Box<dyn Page>> {
    Some(match route {
        Route::Home => Box::new(home::HomePage::new()),
        Route::Search => Box::new(search::SearchPage::new()),
        Route::Settings => Box::new(SettingsPage::new(cx)),
        Route::Equalizer => Box::new(EqualizerPage::new(cx)),
        Route::Skins => Box::new(SettingsPage::at_skins(cx)),
        Route::Radio => Box::new(RadioPage::new(cx)),
        Route::Rotation => Box::new(RotationPage::new(cx)),
        Route::Saving => Box::new(SavingPage::new()),
        Route::Artists => Box::new(artists::ArtistPicker::new(false, |_| {})),
        Route::MusicBot => Box::new(music_bot::MusicBotPage::new(cx)),
        Route::Library(view) => Box::new(library::LibraryPage::new(*view)),
        Route::Playlist(id) => Box::new(song_list::PlaylistPage::new(*id, cx)),
        Route::Found(l) if l.kind == sources::SearchType::Artists => Box::new(song_list::ArtistView::new(l.clone())),
        Route::Found(l) if l.kind != sources::SearchType::Artists => Box::new(song_list::FoundPage::new(l.clone())),
        Route::MoodList(name) => Box::new(mood::MoodPage::new(name)),
        Route::Picture(t) => Box::new(PicturePage::new(t.clone())),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    #[test]
    fn every_page_builds() {
        testkit::with_fake_cx(|cx| {
            let _ = (
                SettingsPage::new(cx),
                EqualizerPage::new(cx),
                RadioPage::new(cx),
                RotationPage::new(cx),
                SavingPage::new(),
                PicturePage::new(ShareTarget::playlist("x", vec![])),
                music_bot::MusicBotPage::new(cx),
                FirstLaunch::new(),
            );
        });
    }
}
