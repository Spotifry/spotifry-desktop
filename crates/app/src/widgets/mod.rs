//! Pieces shared by the pages: the song row, text actions, times, covers, shelves and tiles.

mod cover;
pub mod select_bar;
mod shelf;
mod song_row;
mod text_action;
mod tile;
mod time_text;

pub use cover::cover;
pub use select_bar::select_line;
pub use shelf::shelf;
pub use song_row::{
    RowResponse, SongRowArgs, artist_line, click_outcome, drop_line, lift_row, row_kind_label, song_row, song_tile,
    tile_text,
};
pub use text_action::text_action;
pub use tile::tile;
pub use time_text::{clock, time_text};
