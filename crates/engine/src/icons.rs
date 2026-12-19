// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// the app's svg icons from assets/icons, drawn into the glyph atlas so they tint and batch like text

use crate::gfx::{Color, Rect, Scene};
use crate::text::TextSystem;
use resvg::{tiny_skia, usvg};
use std::cell::RefCell;
use std::collections::HashMap;

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

pub struct Icons {
    // parsed on first use so startup doesn't parse dozens of svgs before the first frame
    trees: RefCell<HashMap<&'static str, Option<usvg::Tree>>>,
}

impl Default for Icons {
    fn default() -> Self {
        Self::new()
    }
}

impl Icons {
    pub fn new() -> Self {
        Self {
            trees: RefCell::new(HashMap::with_capacity(ICONS.len())),
        }
    }

    pub fn has(&self, name: &str) -> bool {
        ICONS.iter().any(|(n, _)| *n == name)
    }

    // drops parsed svg trees while hidden so they only sit in memory when drawn again
    #[allow(dead_code)] // the image cache and shell (05.7, 06) call it while hidden
    pub(crate) fn trim_background(&self) {
        let mut trees = self.trees.borrow_mut();
        trees.clear();
        trees.shrink_to_fit();
    }

    // draws the icon fitted inside rect (scene units), keeping its shape, in color
    pub fn draw(&self, scene: &mut Scene, text: &mut TextSystem, name: &str, rect: Rect, color: Color) {
        let s = scene.scale();
        let (w, h) = (
            (rect.w * s).round().max(1.0) as u32,
            (rect.h * s).round().max(1.0) as u32,
        );
        let slot = text.custom_mask(icon_key(name, w, h), w, h, || {
            let mut trees = self.trees.borrow_mut();
            let Some(&(stem, svg)) = ICONS.iter().find(|(n, _)| *n == name) else {
                return vec![0; (w * h) as usize];
            };
            let tree = trees
                .entry(stem)
                .or_insert_with(|| usvg::Tree::from_str(svg, &usvg::Options::default()).ok());
            match tree {
                Some(t) => rasterize(t, w, h),
                None => vec![0; (w * h) as usize],
            }
        });
        if let Some(slot) = slot {
            scene.mask(text, slot, (rect.x * s).round(), (rect.y * s).round(), color);
        }
    }
}

fn icon_key(name: &str, w: u32, h: u32) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for b in name.as_bytes() {
        hash = (hash ^ *b as u64).wrapping_mul(0x100_0000_01b3);
    }
    hash = (hash ^ w as u64).wrapping_mul(0x100_0000_01b3);
    (hash ^ h as u64).wrapping_mul(0x100_0000_01b3)
}

// the icon's coverage, centred in a w by h box, as one byte a pixel
fn rasterize(tree: &usvg::Tree, w: u32, h: u32) -> Vec<u8> {
    let Some(mut pixmap) = tiny_skia::Pixmap::new(w, h) else {
        return vec![0; (w * h) as usize];
    };
    let size = tree.size();
    let fit = (w as f32 / size.width()).min(h as f32 / size.height());
    let (dx, dy) = (
        (w as f32 - size.width() * fit) * 0.5,
        (h as f32 - size.height() * fit) * 0.5,
    );
    resvg::render(
        tree,
        tiny_skia::Transform::from_row(fit, 0.0, 0.0, fit, dx, dy),
        &mut pixmap.as_mut(),
    );
    pixmap.data().chunks(4).map(|p| p[3]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_parses_and_draws_something() {
        let options = usvg::Options::default();
        for (name, svg) in ICONS {
            let tree = usvg::Tree::from_str(svg, &options).unwrap_or_else(|e| panic!("{name} failed to parse: {e}"));
            let mask = rasterize(&tree, 24, 24);
            assert!(mask.iter().any(|a| *a > 0), "{name} came out blank");
        }
    }

    #[test]
    fn named_set_is_complete() {
        let icons = Icons::new();
        let names = "play pause next prev shuffle smart-shuffle repeat repeat-one volume volume-off home search library saved playlists radio settings more download lyrics queue list picture edit folder not-in panel panel-on note equalizer close sparkle wave lossless headphones cut tune contrast computer database history info doc chevron back arrow-back share plus check drag star star-outline grip rows grid chevron-up eye eye-off win-min win-max win-restore win-close logo";
        for n in names.split(' ') {
            assert!(icons.has(n), "{n} is missing");
        }
    }
}
