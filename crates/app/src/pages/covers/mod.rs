//! Playlist covers: picking, moving and zooming a picture, and the Undo that follows.

mod crop;
mod dialogs;

pub use crop::{CropBox, cover_jpeg, crop_box, next_zoom};
pub use dialogs::{CropDialog, SongCoverDialog, change_cover, change_cover_dialog};
