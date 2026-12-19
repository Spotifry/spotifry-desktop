//! Tray icon: the shared words and pixels; the platform parts are in `tray_linux` and `tray_other`.

use std::sync::OnceLock;

#[cfg(target_os = "linux")]
pub use crate::tray_linux::{Tray, tray_supported};
#[cfg(any(windows, target_os = "macos"))]
pub use crate::tray_other::{Tray, tray_supported};

/// Menu words in order: open, play or pause, next, quit.
pub fn menu_labels(wants_play: bool) -> [&'static str; 4] {
    [
        "Open Spotifry",
        if wants_play { "Pause" } else { "Play" },
        "Next",
        "Quit",
    ]
}

static ICON: OnceLock<image::RgbaImage> = OnceLock::new();

fn icon() -> &'static image::RgbaImage {
    ICON.get_or_init(|| {
        image::load_from_memory(include_bytes!("../../../assets/app-icons/spotifry.png"))
            .expect("the app icon is a valid png")
            .into_rgba8()
    })
}

/// The app icon scaled to `size` x `size`, RGBA, row by row.
pub fn tray_icon_rgba(size: u32) -> Vec<u8> {
    image::imageops::resize(icon(), size, size, image::imageops::FilterType::Lanczos3).into_raw()
}
