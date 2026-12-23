//! The Spotifry app: state, messages, effects and the host that 06's, 07's and 08's pages draw through.

mod app;
mod covers;
mod data;
pub mod desktop;
mod effect;
mod host;
mod keys;
mod loaded;
mod nav;
pub mod pages;
mod picks;
mod services;
mod startup;
mod sync;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
mod theme;
mod ui_state;
pub mod widgets;
pub mod window;
pub mod wiring;

pub use app::{AppState, Msg, SpotifryApp, update, view};
pub use covers::{CoverFetcher, art_at, tint_of};
pub use data::{DataMsg, HomeArtists, LibraryData, RestoreView, SettingsView};
pub use effect::{
    Dialog, Effect, Feed, LoadKey, LoadValue, PlaylistOp, Pref, RestoreOp, SongMenuExtra, WindowOp, run_effect,
    run_ui_effect, save_many_plan,
};
pub use host::{AppCx, NavCtl, Overlay, Overlays, Page, open_dialog};
pub use keys::{Action, KeyCtx, KeyPress, SHORTCUTS, Shortcut, Volume, escape, shortcut};
pub use loaded::{Load, Loaded};
pub use nav::{LibraryView, NavMsg, NavStack, Route, Tab, back_title};
pub use pages::make_page;
pub use picks::{Picks, PicksMsg, select_line_text};
pub use services::{Post, Services, SourceParts, UserEvent, export_saved, offline_sources, spawn_watchers};
pub use startup::{cache_dir, data_dir, run, start_failed_text};
#[cfg(any(test, feature = "testkit"))]
pub use sync::FakeSync;
pub use sync::{PairProblem, PhoneSync, SyncCmd, SyncOptions, SyncStatus, SyncView};
pub use theme::theme;
pub use ui_state::{ShellMsg, UiState};
