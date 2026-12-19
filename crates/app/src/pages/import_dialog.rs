//! The playlist import dialog: a Spotify or YouTube link goes to the importer, a Spotifry link is one fetch made here.

use crate::pages::kit::Job;
use crate::{AppCx, Overlay, Route};
use engine::widgets::{DialogButton, FieldOpts, Tone, dialog, text_field};
use engine::{El, TextStyle, col, div, id, text};
use model::PlaylistId;
use sources::share::{Shared, free_name};
use sources::{ImportState, playlist_link};

const WIDTH: f32 = 460.0;
const BAR_W: f32 = WIDTH - 56.0;
const MISSING_SHOWN: usize = 8;
const NOT_FOUND: &str = "Couldn't open that playlist.";

/// Shows the import dialog over any page.
pub fn open_import(cx: &mut AppCx) {
    cx.import.open();
    let mut d = ImportDialog::new();
    // a link a second launch handed over
    if let Some(link) = cx.state.desktop.pending_link.clone() {
        d.link = link;
        cx.msg(crate::Msg::Desktop(crate::desktop::Msg::LinkTaken));
    }
    cx.overlays.open(Box::new(d));
}

#[derive(Clone, Debug, PartialEq)]
pub enum LinkKind {
    /// The code of a Spotifry share link.
    Spotifry(String),
    /// Anything else; the importer shows its own error for text it cannot read.
    Importer,
}

pub fn link_kind(text: &str) -> LinkKind {
    playlist_link::code_in(text).map_or(LinkKind::Importer, LinkKind::Spotifry)
}

/// "12 of 40 songs · about 1 min left".
pub fn running_line(done: usize, total: usize, seconds_left: Option<u64>) -> String {
    let head = format!("{done} of {total} songs");
    match seconds_left {
        Some(s) if s >= 60 => format!("{head} · about {} min left", s / 60),
        Some(s) => format!("{head} · about {s} s left"),
        None => head,
    }
}

pub fn missing_head(n: usize) -> String {
    if n == 1 {
        "1 song wasn't found on YouTube:".into()
    } else {
        format!("{n} songs weren't found on YouTube:")
    }
}

pub fn more_missing(n: usize) -> Option<String> {
    (n > MISSING_SHOWN).then(|| format!("and {} more", n - MISSING_SHOWN))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// A Spotifry link's answer becomes a playlist (a free name, all songs), the importer closes and it opens.
fn finish_link(cx: &mut AppCx, shared: Option<Shared>) -> Result<PlaylistId, String> {
    let shared = shared.ok_or(NOT_FOUND)?;
    let taken: Vec<String> = cx
        .db
        .playlists()
        .map_err(|_| NOT_FOUND)?
        .into_iter()
        .map(|p| p.playlist.name)
        .collect();
    let now = now_ms();
    let new = cx
        .db
        .create_playlist(&free_name(&shared.title(), &taken), now)
        .map_err(|_| NOT_FOUND)?;
    for s in &shared.songs {
        // one song that will not save should not lose the rest
        let _ = cx
            .db
            .upsert_song(s)
            .and_then(|()| cx.db.add_to_playlist(new, &s.id.0, now));
    }
    cx.import.close();
    cx.nav.go(Route::Playlist(new));
    Ok(new)
}

pub struct ImportDialog {
    link: String,
    clip: Option<String>,
    clip_read: bool,
    error: Option<String>,
    job: Option<Job<Option<Shared>>>,
}

impl ImportDialog {
    pub fn new() -> Self {
        Self {
            link: String::new(),
            clip: None,
            clip_read: false,
            error: None,
            job: None,
        }
    }

    fn start(&mut self, cx: &mut AppCx) {
        let text = self.link.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.error = None;
        match link_kind(&text) {
            LinkKind::Importer => cx.import.start(&text),
            LinkKind::Spotifry(code) => {
                // shortcut: a client of its own per link, until the shared one reaches AppCx (requests.md)
                let http = sources::Http::new(env!("CARGO_PKG_VERSION"));
                self.job = Some(Job::spawn(cx, async move {
                    playlist_link::open(&http, playlist_link::BASE, &code).await
                }));
            }
        }
    }
}

impl Default for ImportDialog {
    fn default() -> Self {
        Self::new()
    }
}

fn btn(label: &'static str, key: &str, tone: Tone, primary: bool, cancel: bool) -> DialogButton<'static> {
    DialogButton {
        id: id(key),
        label,
        tone,
        primary,
        cancel,
    }
}

fn line(s: impl Into<String>, th: &engine::Theme, size: f32, alpha: f32) -> El<'static> {
    text(s.into(), TextStyle::albert(size, 400).color(th.ink(alpha)).lines(1))
}

fn track_line(title: &str, artist: &str) -> String {
    format!("{title} · {artist}")
}

impl Overlay for ImportDialog {
    fn view(&mut self, ui: &mut engine::Ui, cx: &mut AppCx) -> Option<engine::Overlay> {
        let th = *ui.theme();
        let state = cx.import.state().borrow().clone();
        if let Some(got) = self.job.as_mut().and_then(Job::take) {
            self.job = None;
            match finish_link(cx, got) {
                Ok(_) => return None,
                Err(e) => self.error = Some(e),
            }
        }
        let opening_link = self.job.is_some();
        if state == ImportState::Closed {
            return None;
        }
        // a playlist link already copied is filled in
        if !self.clip_read && matches!(state, ImportState::Input { .. }) {
            self.clip_read = true;
            let clip = ui.clipboard.text().map(|t| t.trim().to_string()).filter(|t| {
                sources::spotify_playlist_id(t).is_some()
                    || sources::youtube::youtube_playlist_url(t).is_some()
                    || playlist_link::code_in(t).is_some()
            });
            if let Some(c) = &clip {
                self.link = c.clone();
            }
            self.clip = clip;
        }

        let body_gap = col().gap(10.0).margin(14.0, 0.0, 0.0, 0.0);
        let (title, lead, body, buttons): (String, Option<&str>, El<'static>, Vec<DialogButton<'static>>) =
            if opening_link || state == ImportState::Opening {
                (
                    "Bring a playlist".into(),
                    None,
                    body_gap.child(line("Opening the playlist…", &th, 14.0, 0.6)),
                    vec![btn("Cancel", "app.imp.cancel", Tone::Plain, false, true)],
                )
            } else {
                match &state {
                    ImportState::Input { error } => {
                        let opts = FieldOpts {
                            placeholder: "https://",
                            style: TextStyle::albert(14.0, 400).color(th.ink),
                            autofocus: true,
                            ..Default::default()
                        };
                        let (field, _) = text_field(ui, id("app.imp.field"), &mut self.link, opts);
                        let mut body = body_gap
                            .child(line(
                                "Spotify songs are found on YouTube Music. Public playlists only, up to 100 songs.",
                                &th,
                                14.0,
                                0.6,
                            ))
                            .child(line("Spotify, YouTube or Spotifry link", &th, 12.0, 0.6))
                            .child(
                                div()
                                    .pad(10.0, 12.0, 10.0, 12.0)
                                    .radius(10.0)
                                    .border(1.0, th.ink(0.14))
                                    .child(field),
                            );
                        let shown = self.error.clone().or_else(|| error.clone());
                        if let Some(e) = shown {
                            body = body.child(text(e, TextStyle::albert(13.0, 400).color(th.danger)));
                        } else if self.clip.as_deref().is_some_and(|c| c == self.link) {
                            body = body.child(text(
                                "Link found on the clipboard, filled in for you.",
                                TextStyle::albert(13.0, 400).color(th.accent),
                            ));
                        }
                        (
                            "Bring a playlist".into(),
                            Some("Paste a link from Spotify, YouTube or Spotifry."),
                            body,
                            vec![
                                btn("Cancel", "app.imp.cancel", Tone::Plain, false, true),
                                btn("Open the playlist", "app.imp.go", Tone::Accent, true, false),
                            ],
                        )
                    }
                    ImportState::Running {
                        name,
                        done,
                        total,
                        seconds_left,
                        recent,
                    } => {
                        let part = if *total == 0 { 0.0 } else { *done as f32 / *total as f32 };
                        let mut body = body_gap
                            .child(line(running_line(*done, *total, *seconds_left), &th, 14.0, 0.6))
                            .child(
                                div()
                                    .w(BAR_W)
                                    .h(6.0)
                                    .radius(3.0)
                                    .bg(th.ink(0.1))
                                    .child(div().w(BAR_W * part.clamp(0.0, 1.0)).h(6.0).radius(3.0).bg(th.accent)),
                            );
                        for (t, found) in recent {
                            let mark = match found {
                                Some(true) => "✓",
                                Some(false) => "✗",
                                None => "…",
                            };
                            let alpha = if *found == Some(false) { 0.6 } else { 1.0 };
                            body = body.child(line(
                                format!("{mark}  {}", track_line(&t.title, &t.artist)),
                                &th,
                                13.0,
                                alpha,
                            ));
                        }
                        (
                            name.clone(),
                            None,
                            body,
                            vec![btn("Cancel import", "app.imp.cancel", Tone::Plain, false, true)],
                        )
                    }
                    ImportState::Done {
                        name,
                        added,
                        total,
                        missing,
                        note,
                        ..
                    } => {
                        let mut body = body_gap.child(text(
                            format!("Added {added} of {total} songs."),
                            TextStyle::albert(14.0, 600).color(th.ink),
                        ));
                        if !missing.is_empty() {
                            body = body.child(line(missing_head(missing.len()), &th, 14.0, 0.6));
                            for t in missing.iter().take(MISSING_SHOWN) {
                                body = body.child(line(track_line(&t.title, &t.artist), &th, 13.0, 0.6));
                            }
                            if let Some(more) = more_missing(missing.len()) {
                                body = body.child(line(more, &th, 13.0, 0.6));
                            }
                        }
                        if let Some(n) = note {
                            body = body.child(text(
                                n.clone(),
                                TextStyle::albert(14.0, 400).color(th.ink(0.6)).lines(4),
                            ));
                        }
                        (
                            name.clone(),
                            None,
                            body,
                            vec![
                                btn("Close", "app.imp.cancel", Tone::Plain, false, true),
                                btn("Open the playlist", "app.imp.open", Tone::Accent, true, false),
                            ],
                        )
                    }
                    ImportState::Failed { message } => (
                        "Couldn't bring the playlist".into(),
                        None,
                        body_gap.child(text(
                            message.clone(),
                            TextStyle::albert(14.0, 400).color(th.ink(0.6)).lines(4),
                        )),
                        vec![
                            btn("Close", "app.imp.cancel", Tone::Plain, false, true),
                            btn("Try again", "app.imp.retry", Tone::Accent, true, false),
                        ],
                    ),
                    _ => return None,
                }
            };
        let shown = dialog(ui, id("app.imp"), &title, lead, WIDTH, body, buttons);

        if ui.clicked(id("app.imp.cancel")) {
            if opening_link {
                self.job = None;
            } else if matches!(state, ImportState::Opening | ImportState::Running { .. }) {
                cx.import.cancel();
                return None;
            } else {
                cx.import.close();
                return None;
            }
        }
        if ui.clicked(id("app.imp.go")) {
            self.start(cx);
        }
        if ui.clicked(id("app.imp.retry")) {
            cx.import.retry();
        }
        if ui.clicked(id("app.imp.open")) {
            if let ImportState::Done { playlist_id, .. } = &state {
                cx.nav.go(Route::Playlist(PlaylistId(*playlist_id)));
            }
            cx.import.close();
            return None;
        }
        Some(shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{self, song};

    #[test]
    fn opens_with_the_launch_link() {
        let mut st = testkit::fake_state();
        st.desktop.pending_link = Some("https://example.com/list".into());
        testkit::with_state_cx(&st, |cx| {
            open_import(cx);
            assert!(cx.overlays.is_open());
            assert_eq!(
                cx.take_queued_for_test(),
                [crate::Msg::Desktop(crate::desktop::Msg::LinkTaken)]
            );
        });
        crate::update(&mut st, crate::Msg::Desktop(crate::desktop::Msg::LinkTaken));
        assert_eq!(st.desktop.pending_link, None);
    }

    #[test]
    fn kinds() {
        let code = format!("{}/aB3dE5g", playlist_link::BASE);
        assert_eq!(link_kind(&code), LinkKind::Spotifry("aB3dE5g".into()));
        assert_eq!(
            link_kind("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M"),
            LinkKind::Importer
        );
        assert_eq!(
            link_kind("https://www.youtube.com/playlist?list=PLabcdefghijkl"),
            LinkKind::Importer
        );
        assert_eq!(link_kind("hello"), LinkKind::Importer);
    }

    #[test]
    fn running() {
        assert_eq!(running_line(12, 40, Some(95)), "12 of 40 songs · about 1 min left");
        assert_eq!(running_line(12, 40, Some(30)), "12 of 40 songs · about 30 s left");
        assert_eq!(running_line(0, 40, None), "0 of 40 songs");
    }

    #[test]
    fn missing() {
        assert_eq!(missing_head(1), "1 song wasn't found on YouTube:");
        assert_eq!(missing_head(3), "3 songs weren't found on YouTube:");
        assert_eq!(more_missing(11), Some("and 3 more".into()));
        assert_eq!(more_missing(8), None);
    }

    #[test]
    fn spotifry_link_makes_a_playlist() {
        testkit::with_fake_cx(|cx| {
            cx.db.create_playlist("Chill", 1).unwrap();
            let shared = Shared {
                name: Some("Chill".into()),
                songs: vec![song("a"), song("b")],
                phone_files: 0,
            };
            let new = finish_link(cx, Some(shared)).unwrap();
            let all = cx.db.playlists().unwrap();
            assert!(
                all.iter()
                    .any(|p| p.playlist.id == new && p.playlist.name == "Chill (2)")
            );
            assert_eq!(cx.db.playlist_songs(new).unwrap().len(), 2);
            assert_eq!(cx.nav.queued(), [crate::NavMsg::Go(Route::Playlist(new))]);
        });
    }

    #[test]
    fn spotifry_link_not_found() {
        testkit::with_fake_cx(|cx| {
            assert_eq!(finish_link(cx, None), Err("Couldn't open that playlist.".to_string()));
            assert!(cx.db.playlists().unwrap().is_empty());
        });
    }
}
