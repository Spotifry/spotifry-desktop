//! "Make a picture": the card on the left, its shape, background and lyric line on the right.

use super::ShareTarget;
use super::card::{CardBackground, CardInk, SCALE, WIDTH, card, card_ink, cover_sources, height};
use crate::pages::kit::{Job, short_path};
use crate::{AppCx, Page, art_at, tint_of};
use engine::widgets::{Tone, button, link, segmented};
use engine::{
    Color, Cursor, El, ImageStatus, Role, Shadow, TextStyle, Ui, col, div, id, id_at, row, spacer, sub, text,
};
use sources::{LyricLine, Lyrics};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const FAILED: &str = "Couldn't make the picture. Try again.";
const COPIED: &str = "Copied. Paste it into a chat.";
/// A cover that has not come after this long is left out of the picture.
const COVER_WAIT: Duration = Duration::from_secs(10);
const FOLDER: &str = "Spotifry";

/// The lines as they are sung: trimmed, empty ones dropped, each once.
pub fn clean_lines(lines: &[LyricLine]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for l in lines {
        let t = l.text.trim();
        if !t.is_empty() && !out.iter().any(|o| o == t) {
            out.push(t.to_owned());
        }
    }
    out
}

/// The line sung right now when this song is playing, else the first line.
pub fn first_line(lines: &[LyricLine], playing_this: bool, position_ms: u64) -> Option<String> {
    let now = playing_this
        .then(|| {
            lines
                .iter()
                .rfind(|l| l.at_ms <= position_ms as i64 && !l.text.trim().is_empty())
        })
        .flatten()
        .map(|l| l.text.trim().to_owned());
    now.or_else(|| clean_lines(lines).into_iter().next())
}

/// "<title>.png" in `dir`, with " (2)" and up when the name is taken.
pub fn picture_file(dir: &Path, title: &str) -> PathBuf {
    let cleaned: String = title
        .chars()
        .map(|c| if "/\\:*?\"<>|".contains(c) { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    let base: String = if trimmed.is_empty() {
        FOLDER.into()
    } else {
        trimmed.chars().take(80).collect()
    };
    (1..)
        .map(|n| {
            dir.join(if n == 1 {
                format!("{base}.png")
            } else {
                format!("{base} ({n}).png")
            })
        })
        .find(|p| !p.exists())
        .expect("endless")
}

/// What the page is doing about a save or a copy.
enum Work {
    Idle,
    /// Waiting for the covers to arrive before drawing.
    Covers {
        save: bool,
        since: Instant,
    },
    Writing(Job<Result<PathBuf, String>>),
}

pub struct PicturePage {
    t: ShareTarget,
    story: bool,
    bg: CardBackground,
    line: Option<String>,
    /// `None` while the lyrics are looked up.
    lines: Option<Vec<String>>,
    lyrics: Option<Job<Option<Lyrics>>>,
    message: Option<String>,
    work: Work,
}

impl PicturePage {
    /// `Route::Picture(t)`
    pub fn new(t: ShareTarget) -> Self {
        Self {
            story: !t.playlist,
            bg: CardBackground::Cover,
            line: None,
            lines: t.playlist.then(Vec::new),
            lyrics: None,
            message: None,
            work: Work::Idle,
            t,
        }
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

/// Writes the PNG under Pictures/Spotifry, off the UI thread.
async fn save_png(img: image::RgbaImage, title: String) -> Result<PathBuf, String> {
    tokio::task::spawn_blocking(move || {
        let dir = platform::files::user_folder(platform::files::UserFolder::Pictures).join(FOLDER);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = picture_file(&dir, &title);
        img.save_with_format(&path, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        Ok(path)
    })
    .await
    .map_err(|e| e.to_string())?
}

impl PicturePage {
    fn story(&self) -> bool {
        self.story && !self.t.playlist
    }

    fn tint(&self, ui: &Ui) -> Option<Color> {
        self.t
            .songs
            .first()
            .and_then(|s| s.thumbnail_url.as_deref())
            .and_then(|u| tint_of(ui, &art_at(u, true)))
    }

    fn ink(&self, bg: CardBackground, ui: &Ui) -> CardInk {
        card_ink(bg, self.tint(ui), ui.theme().accent)
    }

    fn start_lyrics(&mut self, cx: &AppCx) {
        let Some(song) = self
            .t
            .songs
            .first()
            .filter(|_| self.lines.is_none() && self.lyrics.is_none())
        else {
            return;
        };
        let (lookup, song) = (cx.lyrics.clone(), song.clone());
        self.lyrics = Some(Job::spawn(
            cx,
            async move { lookup.get(&song, None).await.ok().flatten() },
        ));
    }

    fn poll(&mut self, ui: &mut Ui, cx: &mut AppCx) {
        if let Some(found) = self.lyrics.as_mut().and_then(Job::take) {
            self.lyrics = None;
            let lines = match found {
                Some(Lyrics::Timed { lines, .. }) => lines,
                Some(Lyrics::Plain(p)) => p.into_iter().map(|t| LyricLine::line(0, t)).collect(),
                None => vec![],
            };
            let timed = lines.iter().any(|l| l.at_ms > 0);
            let p = &cx.state.player;
            let playing =
                timed && p.playing && p.current().zip(self.t.songs.first()).is_some_and(|(a, b)| a.id == b.id);
            self.line = first_line(&lines, playing, cx.state.song_ms());
            self.lines = Some(clean_lines(&lines));
        }
        match &mut self.work {
            Work::Writing(job) => {
                if let Some(done) = job.take() {
                    self.message = Some(match done {
                        Ok(path) => format!("Saved as {}", short_path(&path, &home())),
                        Err(e) => {
                            log::warn!("saving the picture failed: {e}");
                            FAILED.into()
                        }
                    });
                    self.work = Work::Idle;
                }
            }
            Work::Covers { save, since } => {
                let (save, late) = (*save, since.elapsed() > COVER_WAIT);
                let waiting = cover_sources(&self.t)
                    .iter()
                    .any(|s| !matches!(ui.images.status(s), ImageStatus::Ready | ImageStatus::Failed));
                if !waiting || late {
                    self.work = Work::Idle;
                    self.make(ui, cx, save);
                } else {
                    cx.redraw();
                }
            }
            Work::Idle => {}
        }
    }

    /// Draws the card at 1080 px wide and saves or copies it.
    fn make(&mut self, ui: &mut Ui, cx: &mut AppCx, save: bool) {
        let (story, ink) = (self.story(), self.ink(self.bg, ui));
        let h = height(story);
        let (w, px) = ((WIDTH * SCALE) as u32, (h * SCALE) as u32);
        let drawn = cx.win.as_deref_mut().and_then(|win| {
            win.render_to_image(ui, w, px, SCALE, |ui| {
                card(ui, &self.t, self.line.as_deref(), story, ink)
            })
        });
        let Some(img) = drawn else {
            self.message = Some(FAILED.into());
            return;
        };
        if save {
            self.work = Work::Writing(Job::spawn(cx, save_png(img, self.t.title.clone())));
        } else {
            let ok = ui.clipboard.set_image(img.width(), img.height(), img.as_raw());
            self.message = Some(if ok { COPIED } else { FAILED }.into());
        }
    }

    fn side<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        let th = *ui.theme();
        let label =
            |t: &'static str| text(t, TextStyle::albert(12.0, 400).color(th.ink(0.45))).margin(20.0, 0.0, 8.0, 0.0);
        let working = !matches!(self.work, Work::Idle);
        let mut side = col().grow(1.0).min_w(0.0).child(text(
            "Make a picture",
            TextStyle::manrope(22.0, 700).tracking(-0.02).color(th.ink),
        ));

        if !self.t.playlist {
            let (strip, picked) = segmented(
                ui,
                id("pic.shape"),
                &["Story", "Square"],
                if self.story { 0 } else { 1 },
            );
            if let Some(i) = picked {
                self.story = i == 0;
            }
            side = side.child(label("Shape")).child(strip.self_start());
        }

        side = side.child(label("Background"));
        let mut swatches = row().gap(10.0);
        for (i, b) in CardBackground::ALL.into_iter().enumerate() {
            let sw = self.ink(b, ui);
            let on = b == self.bg;
            let sid = id_at("pic.bg", i);
            if ui.clicked(sid) {
                self.bg = b;
            }
            swatches = swatches.child(
                col()
                    .id(sid)
                    .role(Role::Button)
                    .label(b.label())
                    .toggled(on)
                    .cursor(Cursor::Pointer)
                    .grow(1.0)
                    .align_center()
                    .child(
                        div()
                            .w_full()
                            .h(42.0)
                            .radius(13.0)
                            .pad(3.0, 3.0, 3.0, 3.0)
                            .border(2.0, if on { th.accent } else { Color::rgba(0.0, 0.0, 0.0, 0.0) })
                            .child(
                                div()
                                    .w_full()
                                    .h_full()
                                    .radius(10.0)
                                    .gradient(180.0, &[(0.0, sw.top), (1.0, sw.bottom)]),
                            ),
                    )
                    .child(
                        text(
                            b.label(),
                            TextStyle::albert(12.0, 400).color(if on { th.ink } else { th.ink(0.55) }),
                        )
                        .margin(6.0, 0.0, 0.0, 0.0),
                    ),
            );
        }
        side = side.child(swatches);

        if !self.t.playlist {
            match &self.lines {
                None => {
                    side = side.child(
                        text(
                            "Looking for the lyrics…",
                            TextStyle::albert(13.0, 400).color(th.ink(0.55)),
                        )
                        .margin(18.0, 0.0, 0.0, 0.0),
                    );
                }
                Some(all) if !all.is_empty() => {
                    side = side.child(label("Lyric line"));
                    let mut list = col()
                        .max_h(170.0)
                        .scroll_y(id("pic.lines"))
                        .margin(0.0, -10.0, 0.0, -10.0);
                    for (i, l) in std::iter::once(None).chain(all.iter().map(Some)).enumerate() {
                        let on = l.map(String::as_str) == self.line.as_deref();
                        let rid = id_at("pic.line", i);
                        if ui.clicked(rid) {
                            self.line = l.cloned();
                        }
                        let color = if on {
                            th.accent
                        } else if l.is_none() {
                            th.ink(0.55)
                        } else {
                            th.ink
                        };
                        list = list.child(
                            row()
                                .id(rid)
                                .role(Role::Button)
                                .label(l.map_or("No line, just the cover", String::as_str))
                                .toggled(on)
                                .cursor(Cursor::Pointer)
                                .w_full()
                                .pad(7.0, 10.0, 7.0, 10.0)
                                .radius(8.0)
                                .bg(if ui.hovered(rid) {
                                    th.ink(0.05)
                                } else {
                                    Color::rgba(0.0, 0.0, 0.0, 0.0)
                                })
                                .child(text(
                                    l.map_or("No line, just the cover", String::as_str),
                                    TextStyle::albert(14.0, 400).color(color).lines(2),
                                )),
                        );
                    }
                    side = side.child(list);
                }
                Some(_) => {}
            }
        }

        let save_label = if working { "Making…" } else { "Save picture" };
        let (save_id, copy_id, close_id) = (id("pic.save"), id("pic.copy"), id("pic.close"));
        let (save_btn, copy_btn) = (
            button(ui, save_id, save_label, Some("download"), Tone::Accent),
            button(ui, copy_id, "Copy picture", None, Tone::Plain),
        );
        let close_btn = button(ui, close_id, "Close", None, Tone::Plain);
        // inert while a picture is being made
        if !working {
            for (btn, save) in [(save_id, true), (copy_id, false)] {
                if ui.clicked(btn) {
                    self.message = None;
                    self.work = Work::Covers {
                        save,
                        since: Instant::now(),
                    };
                }
            }
        }
        if ui.clicked(close_id) {
            cx.nav.back();
        }
        side = side.child(
            row()
                .gap(10.0)
                .margin(22.0, 0.0, 0.0, 0.0)
                .child(save_btn.opacity(if working { 0.6 } else { 1.0 }))
                .child(copy_btn.opacity(if working { 0.6 } else { 1.0 }))
                .child(spacer())
                .child(close_btn),
        );
        side.child_opt(
            self.message.clone().map(|m| {
                text(m, TextStyle::albert(13.0, 400).color(th.ink(0.55)).lines(2)).margin(10.0, 0.0, 0.0, 0.0)
            }),
        )
    }
}

impl Page for PicturePage {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        let s = self;
        s.start_lyrics(cx);
        s.poll(ui, cx);
        let th = *ui.theme();
        let back = link(
            ui,
            id("pic.back"),
            "\u{2039} Back",
            TextStyle::albert(14.0, 600).color(th.ink(0.6)),
        );
        if ui.clicked(id("pic.back")) {
            cx.nav.back();
        }

        let (story, k) = (s.story(), 300.0 / WIDTH);
        let ink = s.ink(s.bg, ui);
        let line = if s.t.playlist { None } else { s.line.clone() };
        let picture = card(ui, &s.t, line.as_deref(), story, ink);
        // the card at its own size, scaled into the 300 px column
        let shown = div()
            .size(300.0, height(story) * k)
            .no_shrink()
            .radius(14.0 * k)
            .clip()
            .child(picture.absolute().left(0.0).top(0.0).pivot(0.0, 0.0).scale(k));
        let side = s.side(ui, cx);
        let dialog = row()
            .w(820.0)
            .gap(32.0)
            .pad(26.0, 26.0, 26.0, 26.0)
            .radius(18.0)
            .bg(Color::rgba(24.0 / 255.0, 25.0 / 255.0, 29.0 / 255.0, 0.97))
            .border(1.0, th.ink(0.1))
            .shadow(Shadow {
                dx: 0.0,
                dy: 24.0,
                blur: 60.0,
                spread: 0.0,
                color: Color::BLACK.with_alpha(0.5),
            })
            .child(shown.self_start())
            .child(side);
        col()
            .id(sub(id("pic.page"), 1))
            .w_full()
            .pad(0.0, 0.0, 110.0, 0.0)
            .scroll_y(id("pic.scroll"))
            .child(back)
            .child(div().h(26.0))
            .child(dialog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timed(l: &[(i64, &str)]) -> Vec<LyricLine> {
        l.iter().map(|(at, t)| LyricLine::line(*at, *t)).collect()
    }

    #[test]
    fn files() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(picture_file(d.path(), "a/b:c"), d.path().join("a b c.png"));
        std::fs::write(d.path().join("Gym.png"), b"").unwrap();
        assert_eq!(picture_file(d.path(), "Gym"), d.path().join("Gym (2).png"));
        assert_eq!(picture_file(d.path(), " ?? "), d.path().join("Spotifry.png"));
    }

    #[test]
    fn lines() {
        let l = timed(&[(0, "  intro "), (10_000, "One"), (20_000, ""), (30_000, "Two")]);
        assert_eq!(first_line(&l, true, 25_000).as_deref(), Some("One"));
        assert_eq!(first_line(&l, false, 25_000).as_deref(), Some("intro"));
        assert_eq!(clean_lines(&l), vec!["intro", "One", "Two"]);
    }

    #[test]
    fn long_names_are_cut_to_80() {
        let d = tempfile::tempdir().unwrap();
        let p = picture_file(d.path(), &"x".repeat(200));
        assert_eq!(p.file_name().unwrap().to_string_lossy().len(), 84);
    }
}
