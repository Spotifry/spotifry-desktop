use crate::art_at;
use engine::{El, Fit, Ui, image};

/// A square cover picture; a soft grey square while it loads or when there is none.
pub fn cover<'a>(ui: &mut Ui, url: Option<&str>, size: f32, radius: f32, large: bool) -> El<'a> {
    let grey = ui.theme().ink(0.06);
    // shortcut: asks for 2x pixels whatever the screen, so one cached size serves both; read the window scale if blurry
    let img = url.and_then(|u| ui.images.get(&art_at(u, large), size, size, 2.0));
    image(img, Fit::Cover)
        .size(size, size)
        .no_shrink()
        .radius(radius)
        .bg(grey)
        .clip()
}
