//! Change cover: the three ways to pick one, the crop, and the Undo after it.

use super::crop::{CropBox, cover_jpeg, crop_box, next_zoom};
use crate::pages::kit::Job;
use crate::{AppCx, Overlay, art_at};
use engine::widgets::{DialogButton, Tone, dialog};
use engine::{Cursor, El, Fit, Id, Key, Role, TextStyle, Ui, col, div, icon, id, id_at, image, row, text};
use image::{DynamicImage, GenericImageView};
use model::{PlaylistId, Song};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

const MENU_WIDTH: f32 = 440.0;
const GRID_WIDTH: f32 = 460.0;
const STAGE: f32 = 380.0;
const MAX_SIDE: u32 = 800;
/// The picture the crop shows is cut down to this, so zoomed in it is a little soft.
const PREVIEW: u32 = 1024;
const MAX_COVER_BYTES: u64 = 10 * 1024 * 1024;

static LAST_NAME_TIME: AtomicI64 = AtomicI64::new(0);
static PREVIEWS: AtomicU64 = AtomicU64::new(0);

/// The time for a new cover file's name; never the same twice, so a file is never overwritten.
fn fresh_now() -> i64 {
    let now = jiff::Timestamp::now().as_millisecond();
    // raise the mark to `now`, then take the next number above it
    LAST_NAME_TIME.fetch_max(now, Ordering::SeqCst);
    LAST_NAME_TIME.fetch_add(1, Ordering::SeqCst) + 1
}

fn encode_save(
    covers: &store::PlaylistCovers,
    id: PlaylistId,
    img: &DynamicImage,
    b: CropBox,
) -> Result<String, String> {
    let jpeg = cover_jpeg(img, b, MAX_SIDE);
    covers.save(id, &jpeg, fresh_now()).map_err(|e| e.to_string())
}

/// `new` is the saved file's name, or `None` for the default cover. Sets it and offers Undo.
fn apply_cover(cx: &mut AppCx, id: PlaylistId, saved: Result<Option<String>, String>) {
    let new = match saved {
        Ok(n) => n,
        Err(e) => {
            log::warn!("saving a cover failed: {e}");
            cx.toasts.show("Couldn't save that cover", None);
            return;
        }
    };
    let old = cx.db.cover_of(id).ok().flatten();
    if let Err(e) = cx.db.set_cover(id, new.as_deref()) {
        log::warn!("setting a cover failed: {e}");
        cx.store.covers.delete(new.as_deref());
        cx.toasts.show("Couldn't save that cover", None);
        return;
    }
    let text = if new.is_some() {
        "Cover changed"
    } else {
        "Back to the default cover"
    };
    let (undo_old, kept_old, undo_new) = (old.clone(), old, new);
    cx.toasts.show_undo(
        text,
        move |cx| {
            let _ = cx.db.set_cover(id, undo_old.as_deref());
            cx.store.covers.delete(undo_new.as_deref());
        },
        move |cx, undone| {
            if !undone {
                cx.store.covers.delete(kept_old.as_deref());
            }
        },
    );
}

/// `picture` is the picture and the square to cut from it; `None` goes back to the default cover.
pub fn change_cover(cx: &mut AppCx, id: PlaylistId, picture: Option<(DynamicImage, CropBox)>) {
    let saved = match picture {
        None => Ok(None),
        Some((img, b)) => encode_save(&cx.store.covers, id, &img, b).map(Some),
    };
    apply_cover(cx, id, saved);
}

/// What one frame of a dialog step came to.
enum Step<T> {
    Open(engine::Overlay),
    Cancel,
    Done(engine::Overlay, T),
}

enum Done {
    /// `None`: the person closed the file picker.
    Picked(Option<Result<DynamicImage, ()>>),
    Loaded(Result<DynamicImage, String>),
    Saved(Result<String, String>),
}

async fn pick() -> Done {
    let Some(path) = platform::files::pick_picture("Pick a cover picture").await else {
        return Done::Picked(None);
    };
    let read = tokio::task::spawn_blocking(move || image::open(path).map_err(|_| ())).await;
    Done::Picked(Some(read.unwrap_or(Err(()))))
}

async fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let src = art_at(url, true);
    let lower = src.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let http = sources::Http::new(env!("CARGO_PKG_VERSION"));
        let resp = http
            .client()
            .get(&src)
            .header("User-Agent", http.app_agent())
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.without_url().to_string())?;
        return sources::Http::bytes_capped(resp, MAX_COVER_BYTES)
            .await
            .map_err(|e| e.to_string());
    }
    let path = src.strip_prefix("file://").map(str::to_string);
    tokio::task::spawn_blocking(move || match path {
        Some(p) => {
            audio::music_folder::art(std::path::Path::new(&p)).ok_or_else(|| "no picture in the file".to_string())
        }
        None => std::fs::read(&src).map_err(|e| e.to_string()),
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn load_cover(url: String) -> Done {
    let got = async {
        let bytes = fetch(&url).await?;
        tokio::task::spawn_blocking(move || image::load_from_memory(&bytes).map_err(|e| e.to_string()))
            .await
            .map_err(|e| e.to_string())?
    };
    Done::Loaded(got.await)
}

fn button(label: &'static str, key: &str, tone: Tone, primary: bool, cancel: bool) -> DialogButton<'static> {
    DialogButton {
        id: id(key),
        label,
        tone,
        primary,
        cancel,
    }
}

/// One choice: a 24 px glyph, a 15 px title and a 13 px line. Without `key` it is greyed and inert.
fn choice(ui: &Ui, key: Option<&str>, glyph: &'static str, title: &str, line: &str) -> El<'static> {
    let th = *ui.theme();
    let live = key.is_some();
    let fade = if live { 1.0 } else { 0.4 };
    let mut el = row()
        .gap(14.0)
        .align_center()
        .pad(12.0, 12.0, 12.0, 12.0)
        .radius(12.0)
        .bg(th.ink(0.05))
        .child(icon(glyph, 24.0, th.ink(fade)))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(text(
                    title.to_string(),
                    TextStyle::albert(15.0, 600).color(th.ink(fade)),
                ))
                .child(text(
                    line.to_string(),
                    TextStyle::albert(13.0, 400).color(th.ink(0.52 * fade)).lines(2),
                )),
        );
    if let Some(k) = key {
        el = el
            .id(id(k))
            .role(Role::Button)
            .label(title.to_string())
            .cursor(Cursor::Pointer);
    }
    el
}

/// The covers of the playlist's songs, once each, in order.
fn cover_urls(songs: &[Song]) -> Vec<String> {
    let mut urls: Vec<String> = vec![];
    for u in songs.iter().filter_map(|s| s.thumbnail_url.clone()) {
        if !urls.contains(&u) {
            urls.push(u);
        }
    }
    urls
}

/// "Pick a cover": a grid of the songs' covers; the chosen one has an accent edge and a check.
pub struct SongCoverDialog {
    urls: Vec<String>,
    chosen: Option<usize>,
}

impl SongCoverDialog {
    pub fn new(songs: &[Song]) -> Self {
        Self {
            urls: cover_urls(songs),
            chosen: None,
        }
    }

    fn show(&mut self, ui: &mut Ui) -> Step<String> {
        let th = *ui.theme();
        for i in 0..self.urls.len() {
            if ui.clicked(id_at("app.cover.pick", i)) {
                self.chosen = Some(i);
            }
        }
        // the dialog's 28 px sides leave 404; four covers and three 8 px gaps
        let cell = (GRID_WIDTH - 56.0 - 24.0) / 4.0;
        let mut grid = row().wrap().gap(8.0);
        for (i, url) in self.urls.iter().enumerate() {
            let img = ui.images.get(&art_at(url, false), cell, cell, 2.0);
            let mut el = div()
                .id(id_at("app.cover.pick", i))
                .role(Role::Button)
                .label(format!("Cover {}", i + 1))
                .toggled(self.chosen == Some(i))
                .cursor(Cursor::Pointer)
                .size(cell, cell)
                .no_shrink()
                .radius(10.0)
                .clip()
                .bg(th.ink(0.08))
                .child(image(img, Fit::Cover).size(cell, cell));
            if self.chosen == Some(i) {
                el = el
                    .child(div().absolute().inset(0.0).radius(10.0).border(3.0, th.accent))
                    .child(
                        div()
                            .absolute()
                            .top(6.0)
                            .right(6.0)
                            .size(22.0, 22.0)
                            .circle()
                            .bg(th.accent)
                            .justify_center()
                            .align_center()
                            .child(icon("check", 14.0, th.on_accent)),
                    );
            }
            grid = grid.child(el);
        }
        let body = col()
            .margin(14.0, 0.0, 0.0, 0.0)
            .max_h(420.0)
            .scroll_y(id("app.cover.scroll"))
            .child(grid);
        let ready = self.chosen.is_some();
        let tone = if ready { Tone::Accent } else { Tone::Plain };
        let buttons = vec![
            button("Cancel", "app.cover.cancel", Tone::Plain, false, true),
            button("Use as cover", "app.cover.use", tone, ready, false),
        ];
        let shown = dialog(
            ui,
            id("app.cover.songs"),
            "Pick a cover",
            None,
            GRID_WIDTH,
            body,
            buttons,
        );
        if ui.clicked(id("app.cover.cancel")) {
            return Step::Cancel;
        }
        match self.chosen.filter(|_| ui.clicked(id("app.cover.use"))) {
            Some(i) => Step::Done(shown, self.urls[i].clone()),
            None => Step::Open(shown),
        }
    }
}

/// Scroll notches over `over` this frame, up negative. Stand-in: the engine does not give the wheel to apps yet
/// (see requests.md), so zoom also answers to + and -.
fn wheel_dy(ui: &mut Ui, _over: Id) -> f32 {
    let mut dy = 0.0;
    if ui.key_pressed(Key::Char('+')) || ui.key_pressed(Key::Char('=')) {
        dy -= 1.0;
    }
    if ui.key_pressed(Key::Char('-')) {
        dy += 1.0;
    }
    dy
}

/// "Move and zoom": the picture fills a square; drag to move, scroll to zoom.
pub struct CropDialog {
    img: Option<DynamicImage>,
    size: (u32, u32),
    preview: (u32, u32, Vec<u8>),
    key: String,
    zoom: f32,
    /// How far the picture is from the middle, in logical pixels.
    at: (f32, f32),
    last: Option<(f32, f32)>,
}

impl CropDialog {
    pub fn new(img: DynamicImage) -> Self {
        let size = img.dimensions();
        let small = img.thumbnail(PREVIEW, PREVIEW).to_rgba8();
        Self {
            size,
            preview: (small.width(), small.height(), small.into_raw()),
            key: format!("cover-crop-{}", PREVIEWS.fetch_add(1, Ordering::Relaxed)),
            img: Some(img),
            zoom: 1.0,
            at: (0.0, 0.0),
            last: None,
        }
    }

    /// The picture's size on screen and how far it may be moved from the middle.
    fn shape(&self, zoom: f32) -> ((f32, f32), (f32, f32)) {
        let (w, h) = (self.size.0.max(1) as f32, self.size.1.max(1) as f32);
        let s = STAGE * zoom / w.min(h);
        let (dw, dh) = (w * s, h * s);
        ((dw, dh), ((dw - STAGE) / 2.0, (dh - STAGE) / 2.0))
    }

    fn pan(&self) -> (f32, f32) {
        let (_, lim) = self.shape(self.zoom);
        let f = |at: f32, lim: f32| if lim > 0.0 { -at / lim } else { 0.0 };
        (f(self.at.0, lim.0), f(self.at.1, lim.1))
    }

    fn show(&mut self, ui: &mut Ui) -> Step<CropBox> {
        let th = *ui.theme();
        let stage = id("app.cover.stage");
        if ui.pressed(stage) {
            if let (Some(now), Some(last)) = (ui.pointer(), self.last) {
                self.at = (self.at.0 + now.0 - last.0, self.at.1 + now.1 - last.1);
            }
            self.last = ui.pointer();
        } else {
            self.last = None;
        }
        let dy = wheel_dy(ui, stage);
        if dy != 0.0 {
            let (px, py) = self.pan();
            self.zoom = next_zoom(self.zoom, dy);
            let (_, lim) = self.shape(self.zoom);
            self.at = (-px * lim.0, -py * lim.1);
        }
        let ((dw, dh), lim) = self.shape(self.zoom);
        self.at = (self.at.0.clamp(-lim.0, lim.0), self.at.1.clamp(-lim.1, lim.1));

        let (pw, ph, raw) = &self.preview;
        let img = ui.images.put_rgba(&self.key, *pw, *ph, raw.clone());
        let held = ui.pressed(stage);
        let picture = image(img, Fit::Fill)
            .absolute()
            .left((STAGE - dw) / 2.0 + self.at.0)
            .top((STAGE - dh) / 2.0 + self.at.1)
            .size(dw, dh);
        let body = col()
            .margin(16.0, 0.0, 0.0, 0.0)
            .gap(10.0)
            .child(
                div()
                    .id(stage)
                    .role(Role::Button)
                    .label("Cover picture")
                    .cursor(if held { Cursor::Grabbing } else { Cursor::Grab })
                    .size(STAGE, STAGE)
                    .no_shrink()
                    .radius(14.0)
                    .clip()
                    .bg(th.ink(0.08))
                    .child(picture),
            )
            .child(text(
                "Drag to move, scroll to zoom.",
                TextStyle::albert(13.0, 400).color(th.ink(0.52)),
            ));
        let buttons = vec![
            button("Cancel", "app.cover.cancel", Tone::Plain, false, true),
            button("Use cover", "app.cover.use", Tone::Accent, true, false),
        ];
        let width = STAGE + 56.0;
        let shown = dialog(ui, id("app.cover.crop"), "Move and zoom", None, width, body, buttons);
        if ui.clicked(id("app.cover.cancel")) {
            return Step::Cancel;
        }
        if ui.clicked(id("app.cover.use")) {
            let (px, py) = self.pan();
            return Step::Done(shown, crop_box(self.size.0, self.size.1, self.zoom, px, py));
        }
        Step::Open(shown)
    }
}

enum Stage {
    Menu,
    Songs(SongCoverDialog),
    Crop(CropDialog),
}

enum Act {
    None,
    Close,
    Menu,
    Pick,
    Songs,
    Default,
    Load(String),
    Save(CropBox),
}

struct ChangeCover {
    id: PlaylistId,
    has_custom: bool,
    songs: Vec<Song>,
    stage: Stage,
    /// Work in progress: the dialog stays up and ignores clicks until it answers.
    busy: Option<Job<Done>>,
}

impl ChangeCover {
    fn save(&mut self, cx: &AppCx, img: DynamicImage, b: CropBox) {
        let (covers, pid) = (cx.store.covers.clone(), self.id);
        self.busy = Some(Job::spawn(cx, async move {
            let saved = tokio::task::spawn_blocking(move || encode_save(&covers, pid, &img, b)).await;
            Done::Saved(saved.map_err(|e| e.to_string()).and_then(|r| r))
        }));
    }

    fn menu(&self, ui: &mut Ui) -> (engine::Overlay, Act) {
        let th = *ui.theme();
        let has_covers = !cover_urls(&self.songs).is_empty();
        let mut body = col().gap(8.0).margin(14.0, 0.0, 0.0, 0.0).child(choice(
            ui,
            Some("app.cover.choose"),
            "picture",
            "Choose a picture",
            "A picture from this computer",
        ));
        body = body.child(if has_covers {
            choice(
                ui,
                Some("app.cover.songs"),
                "playlists",
                "Pick from this playlist's songs",
                "Use the cover of one of its songs",
            )
        } else {
            choice(
                ui,
                None,
                "playlists",
                "Pick from this playlist's songs",
                "Add a song first",
            )
        });
        if self.has_custom {
            body = body.child(choice(
                ui,
                Some("app.cover.default"),
                "arrow-back",
                "Use default cover",
                "The covers of the first songs",
            ));
        }
        let buttons = vec![button("Cancel", "app.cover.cancel", Tone::Plain, true, true)];
        let shown = dialog(
            ui,
            id("app.cover.menu"),
            "Change cover",
            None,
            MENU_WIDTH,
            body,
            buttons,
        );
        let _ = th;
        let act = if ui.clicked(id("app.cover.cancel")) {
            Act::Close
        } else if ui.clicked(id("app.cover.choose")) {
            Act::Pick
        } else if ui.clicked(id("app.cover.songs")) {
            Act::Songs
        } else if ui.clicked(id("app.cover.default")) {
            Act::Default
        } else {
            Act::None
        };
        (shown, act)
    }
}

impl Overlay for ChangeCover {
    fn view(&mut self, ui: &mut Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        if let Some(done) = self.busy.as_mut().and_then(Job::take) {
            self.busy = None;
            match done {
                Done::Picked(None) => {}
                Done::Picked(Some(Err(()))) => cx.toasts.show("Couldn't open that picture", None),
                Done::Picked(Some(Ok(img))) => self.stage = Stage::Crop(CropDialog::new(img)),
                Done::Loaded(Err(e)) => {
                    log::warn!("loading a song cover failed: {e}");
                    cx.toasts.show("Couldn't load that cover", None);
                }
                Done::Loaded(Ok(img)) => {
                    let (w, h) = img.dimensions();
                    self.save(cx, img, crop_box(w, h, 1.0, 0.0, 0.0));
                }
                Done::Saved(r) => {
                    apply_cover(cx, self.id, r.map(Some));
                    return None;
                }
            }
        }
        let (shown, act) = match &mut self.stage {
            Stage::Menu => self.menu(ui),
            Stage::Songs(d) => match d.show(ui) {
                Step::Open(o) => (o, Act::None),
                Step::Cancel => (self.menu(ui).0, Act::Menu),
                Step::Done(o, url) => (o, Act::Load(url)),
            },
            Stage::Crop(d) => match d.show(ui) {
                Step::Open(o) => (o, Act::None),
                Step::Cancel => (self.menu(ui).0, Act::Menu),
                Step::Done(o, b) => (o, Act::Save(b)),
            },
        };
        if self.busy.is_some() {
            return Some(shown);
        }
        match act {
            Act::None => {}
            Act::Close => return None,
            Act::Menu => self.stage = Stage::Menu,
            Act::Pick => self.busy = Some(Job::spawn(cx, pick())),
            Act::Songs => self.stage = Stage::Songs(SongCoverDialog::new(&self.songs)),
            Act::Default => {
                change_cover(cx, self.id, None);
                return None;
            }
            Act::Load(url) => self.busy = Some(Job::spawn(cx, load_cover(url))),
            Act::Save(b) => {
                if let Stage::Crop(d) = &mut self.stage
                    && let Some(img) = d.img.take()
                {
                    self.save(cx, img, b);
                }
            }
        }
        Some(shown)
    }
}

/// "Change cover" for playlist `id`; `has_custom` adds "Use default cover".
pub fn change_cover_dialog(id: PlaylistId, has_custom: bool, songs: Vec<Song>) -> Box<dyn Overlay> {
    Box::new(ChangeCover {
        id,
        has_custom,
        songs,
        stage: Stage::Menu,
        busy: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;
    use std::time::Instant;

    fn press_undo(cx: &mut AppCx) {
        let mut t = std::mem::take(cx.toasts);
        t.press(cx);
        *cx.toasts = t;
    }

    fn tick(cx: &mut AppCx) {
        let mut t = std::mem::take(cx.toasts);
        t.tick(Instant::now(), cx);
        *cx.toasts = t;
    }

    fn square() -> Option<(DynamicImage, CropBox)> {
        Some((DynamicImage::new_rgb8(40, 20), crop_box(40, 20, 1.0, 0.0, 0.0)))
    }

    fn with_cover(cx: &mut AppCx) -> (PlaylistId, String) {
        let id = cx.db.create_playlist("Mix", 1).unwrap();
        let old = cx.store.covers.save(id, b"old", 1).unwrap();
        cx.db.set_cover(id, Some(&old)).unwrap();
        (id, old)
    }

    #[test]
    fn undo_restores_old_cover() {
        testkit::with_fake_cx(|cx| {
            let (id, old) = with_cover(cx);
            change_cover(cx, id, square());
            let new = cx.db.cover_of(id).unwrap().unwrap();
            assert_ne!(new, old);
            assert_eq!(cx.toasts.current(), Some("Cover changed"));
            press_undo(cx);
            assert_eq!(cx.db.cover_of(id).unwrap(), Some(old.clone()));
            assert!(cx.store.covers.file(Some(&new)).is_none());
            assert!(cx.store.covers.file(Some(&old)).is_some());
        });
    }

    #[test]
    fn second_change_settles_first() {
        testkit::with_fake_cx(|cx| {
            let (id, old) = with_cover(cx);
            change_cover(cx, id, square());
            let a = cx.db.cover_of(id).unwrap().unwrap();
            change_cover(cx, id, square());
            tick(cx);
            let b = cx.db.cover_of(id).unwrap().unwrap();
            assert_ne!(a, b);
            assert_eq!(cx.toasts.current(), Some("Cover changed"));
            assert!(cx.store.covers.file(Some(&old)).is_none());
            assert!(cx.store.covers.file(Some(&a)).is_some());
            assert!(cx.store.covers.file(Some(&b)).is_some());
        });
    }

    #[test]
    fn default_cover_undoes_back() {
        testkit::with_fake_cx(|cx| {
            let (id, old) = with_cover(cx);
            change_cover(cx, id, None);
            assert_eq!(cx.db.cover_of(id).unwrap(), None);
            assert_eq!(cx.toasts.current(), Some("Back to the default cover"));
            press_undo(cx);
            assert_eq!(cx.db.cover_of(id).unwrap(), Some(old.clone()));
            assert!(cx.store.covers.file(Some(&old)).is_some());
        });
    }

    #[test]
    fn crop_pan_follows_the_drag() {
        let mut d = CropDialog::new(DynamicImage::new_rgb8(2000, 1000));
        d.zoom = 2.0;
        let (_, lim) = d.shape(2.0);
        d.at = (-lim.0, 0.0);
        assert_eq!(d.pan(), (1.0, 0.0));
    }
}
