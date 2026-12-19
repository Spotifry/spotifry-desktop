// the system clipboard: one connection for the life of the app, made the first time it is used

// on linux what we copied vanishes when the last connection drops, so this one is kept, never remade per copy
#[derive(Default)]
pub struct Clipboard {
    inner: Option<arboard::Clipboard>,
}

impl Clipboard {
    pub fn new() -> Self {
        Self::default()
    }

    fn get(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.inner.is_none() {
            self.inner = arboard::Clipboard::new().ok();
        }
        self.inner.as_mut()
    }

    pub fn text(&mut self) -> Option<String> {
        self.get()?.get_text().ok()
    }

    pub fn set_text(&mut self, s: &str) -> bool {
        self.get().is_some_and(|c| c.set_text(s).is_ok())
    }

    // straight rgba8, put on the clipboard as a picture
    pub fn set_image(&mut self, width: u32, height: u32, rgba: &[u8]) -> bool {
        if width == 0 || height == 0 || rgba.len() as u64 != width as u64 * height as u64 * 4 {
            return false;
        }
        let image = arboard::ImageData {
            width: width as usize,
            height: height as usize,
            bytes: std::borrow::Cow::Borrowed(rgba),
        };
        self.get().is_some_and(|c| c.set_image(image).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_sized_picture_is_refused_without_touching_the_system() {
        let mut c = Clipboard::new();
        assert!(!c.set_image(2, 2, &[0; 15]));
        assert!(!c.set_image(0, 2, &[]));
        assert!(c.inner.is_none());
    }
}
