//! The square a cover is cut from a picture, and its JPEG.

use image::{DynamicImage, GenericImageView, imageops::FilterType};

/// A square cut: the top-left corner and the side, in the picture's own pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CropBox {
    pub x: u32,
    pub y: u32,
    pub size: u32,
}

/// The square for a picture of `w` by `h` zoomed `zoom` times (1 and under: the biggest square).
/// `pan_x` and `pan_y` run from -1 (left, top) to 1 (right, bottom), 0 is the middle.
pub fn crop_box(w: u32, h: u32, zoom: f32, pan_x: f32, pan_y: f32) -> CropBox {
    let z = if zoom.is_finite() { zoom.max(1.0) } else { 1.0 };
    let size = ((w.min(h) as f32 / z).round() as u32).clamp(1, w.min(h).max(1));
    let at = |len: u32, pan: f32| {
        let room = len.saturating_sub(size) as f32;
        (room / 2.0 * (1.0 + pan.clamp(-1.0, 1.0))).round().clamp(0.0, room) as u32
    };
    CropBox {
        x: at(w, pan_x),
        y: at(h, pan_y),
        size,
    }
}

/// The cut, as a square JPEG (quality 90) at most `max_side` wide.
pub fn cover_jpeg(img: &DynamicImage, b: CropBox, max_side: u32) -> Vec<u8> {
    let (w, h) = img.dimensions();
    let size = b.size.clamp(1, w.min(h).max(1));
    let (x, y) = (b.x.min(w.saturating_sub(size)), b.y.min(h.saturating_sub(size)));
    let side = size.min(max_side).max(1);
    let square = img
        .crop_imm(x, y, size, size)
        .resize_exact(side, side, FilterType::Lanczos3);
    let mut out = vec![];
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
    // an encoding failure of an in-memory square is not reachable; an empty file is refused when it is read back
    let _ = square.to_rgb8().write_with_encoder(enc);
    out
}

/// The zoom after a scroll of `scroll_dy` notches (up is negative), held between 1 and 5.
pub fn next_zoom(zoom: f32, scroll_dy: f32) -> f32 {
    (zoom * (1.0 - scroll_dy * 0.1)).clamp(1.0, 5.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes() {
        assert_eq!(
            crop_box(1000, 500, 1.0, 0.0, 0.0),
            CropBox {
                x: 250,
                y: 0,
                size: 500
            }
        );
        assert_eq!(
            crop_box(1000, 500, 2.0, 1.0, 1.0),
            CropBox {
                x: 750,
                y: 250,
                size: 250
            }
        );
        assert_eq!(crop_box(1000, 500, 2.0, -1.0, -1.0), CropBox { x: 0, y: 0, size: 250 });
        assert_eq!(crop_box(10, 10, 0.5, 5.0, 0.0), CropBox { x: 0, y: 0, size: 10 });
    }

    #[test]
    fn encodes_square_jpeg() {
        let img = DynamicImage::new_rgb8(2000, 1000);
        let j = cover_jpeg(&img, crop_box(2000, 1000, 1.0, 0.0, 0.0), 800);
        assert_eq!(image::load_from_memory(&j).unwrap().dimensions(), (800, 800));
        let small = cover_jpeg(&img, crop_box(2000, 1000, 4.0, 0.0, 0.0), 800);
        assert_eq!(image::load_from_memory(&small).unwrap().dimensions(), (250, 250));
    }

    #[test]
    fn zoom() {
        assert_eq!(next_zoom(1.0, -1.0), 1.1);
        assert_eq!(next_zoom(4.9, -10.0), 5.0);
        assert_eq!(next_zoom(1.0, 3.0), 1.0);
    }
}
