//! "Share “Love Galore”": copy a link, or go on to the picture maker.

use super::{ShareTarget, link_text};
use crate::pages::kit::Job;
use crate::{AppCx, Overlay, Route};
use engine::widgets::{DialogButton, Tone, dialog};
use engine::{Cursor, El, Role, TextStyle, Theme, col, div, icon, id, row, text};
use sources::SourceError;
use sources::playlist_link::{self, Made};

const WIDTH: f32 = 480.0;
const LEAD: &str = "Nothing is sent from here. It is copied or saved, and you send it yourself.";
const FAILED: &str = "Couldn't make the link. Check your connection, then try again.";

/// What the playlist link job brings back.
type MadeResult = Result<Made, SourceError>;

pub struct ShareDialog {
    target: ShareTarget,
    /// The text that was copied, shown under the option.
    copied: Option<String>,
    error: Option<String>,
    job: Option<Job<MadeResult>>,
}

impl ShareDialog {
    pub fn new(target: ShareTarget) -> Self {
        Self {
            target,
            copied: None,
            error: None,
            job: None,
        }
    }

    fn copy(&mut self, ui: &mut engine::Ui, text: String) {
        if ui.clipboard.set_text(&text) {
            self.copied = Some(text);
        } else {
            self.error = Some("Couldn't copy. Try again.".into());
        }
    }

    fn make_link(&mut self, cx: &mut AppCx) {
        if self.job.as_ref().is_some_and(Job::running) {
            return;
        }
        self.error = None;
        // shortcut: a client of its own per click, until the shared one reaches AppCx (requests.md)
        let http = sources::Http::new(env!("CARGO_PKG_VERSION"));
        let (name, songs) = (self.target.title.clone(), self.target.songs.clone());
        self.job = Some(Job::spawn(cx, async move {
            playlist_link::make(&http, playlist_link::BASE, &name, &songs).await
        }));
    }
}

/// The words under a failed link: the server's own, or a general one.
fn failure(e: &SourceError) -> String {
    match e {
        SourceError::Refused(t) => t.clone(),
        _ => FAILED.into(),
    }
}

// shortcut: "share" stands in for the mockup's link icon until engine has a "link" svg (requests.md)
fn opt(
    ui: &engine::Ui,
    th: &Theme,
    key: &str,
    glyph: &'static str,
    title: String,
    line: &'static str,
    title_color: engine::Color,
) -> El<'static> {
    let hot = ui.hovered(id(key));
    row()
        .id(id(key))
        .role(Role::Button)
        .label(title.clone())
        .cursor(Cursor::Pointer)
        .gap(14.0)
        .align_start()
        .pad(14.0, 12.0, 14.0, 12.0)
        .margin(0.0, -12.0, 0.0, -12.0)
        .radius(10.0)
        .bg(th.ink(if hot { 0.05 } else { 0.0 }))
        .child(
            row()
                .size(38.0, 38.0)
                .no_shrink()
                .justify_center()
                .align_center()
                .radius(10.0)
                .bg(th.ink(0.07))
                .child(icon(glyph, 18.0, th.ink)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(text(title, TextStyle::albert(15.0, 600).color(title_color)))
                .child(text(
                    line,
                    TextStyle::albert(13.0, 400)
                        .color(th.ink(0.55))
                        .line_height(1.45)
                        .lines(3),
                )),
        )
}

impl Overlay for ShareDialog {
    fn view(&mut self, ui: &mut engine::Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let th = *ui.theme();
        if let Some(done) = self.job.as_mut().and_then(Job::take) {
            self.job = None;
            match done {
                Ok(made) => {
                    let n = self.target.songs.len().saturating_sub(made.left);
                    let msg = playlist_link::message(&self.target.title, n, &made);
                    self.copy(ui, msg);
                }
                Err(e) => self.error = Some(failure(&e)),
            }
        }

        let direct = link_text(&self.target);
        if ui.clicked(id("app.share.copy")) {
            match &direct {
                Some(t) => self.copy(ui, t.clone()),
                None => self.make_link(cx),
            }
        }
        if ui.clicked(id("app.share.picture")) {
            cx.nav.go(Route::Picture(self.target.clone()));
            return None;
        }
        if ui.clicked(id("app.share.close")) {
            return None;
        }

        let making = self.job.as_ref().is_some_and(Job::running);
        let mut body = col().gap(10.0).margin(14.0, 0.0, 0.0, 0.0);
        let has_copy = self.target.playlist || direct.is_some();
        if has_copy {
            let (title, color) = if making {
                ("Making the link…", th.ink)
            } else if self.copied.is_some() {
                ("Copied", th.accent)
            } else {
                ("Copy link", th.ink)
            };
            let line = if self.target.playlist {
                "A short link to this playlist. Friends with Spotifry open it in the app; anyone else sees the songs on a web page."
            } else {
                "The song's name and its YouTube link. Anyone can open it, with or without Spotifry."
            };
            body = body.child(opt(ui, &th, "app.share.copy", "share", title.into(), line, color));
            if let Some(t) = &self.copied {
                body = body.child(
                    div()
                        .pad(10.0, 12.0, 10.0, 12.0)
                        .radius(10.0)
                        .border(1.0, th.ink(0.14))
                        .child(text(
                            t.clone(),
                            TextStyle::albert(13.0, 400).color(th.ink(0.7)).lines(3),
                        )),
                );
            }
            if let Some(e) = &self.error {
                body = body.child(text(e.clone(), TextStyle::albert(13.0, 400).color(th.danger).lines(3)));
            }
        }
        let line = if self.target.playlist {
            "The covers and the name, for a story. Shows the playlist, doesn't carry the songs."
        } else {
            "Cover, name and one line of the lyrics, for a story or a chat."
        };
        body = body.child(opt(
            ui,
            &th,
            "app.share.picture",
            "picture",
            "Make a picture".into(),
            line,
            th.ink,
        ));

        let title = format!("Share “{}”", self.target.title);
        let buttons = vec![DialogButton {
            id: id("app.share.close"),
            label: "Close",
            tone: Tone::Plain,
            primary: true,
            cancel: true,
        }];
        Some(dialog(ui, id("app.share"), &title, Some(LEAD), WIDTH, body, buttons))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_shows_its_text_other_errors_the_general_line() {
        assert_eq!(
            failure(&SourceError::Refused("Too many songs".into())),
            "Too many songs"
        );
        assert_eq!(failure(&SourceError::Parse("x".into())), FAILED);
    }
}
