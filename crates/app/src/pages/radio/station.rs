//! A station's cover, its star, its on-air line, and playing it.

use crate::AppCx;
use engine::{Cursor, El, Fit, ImageStatus, Role, Side, TextStyle, Theme, Ui, div, icon, id, image, row, text};
use model::{QueueSong, RadioStation};
use sources::radio::{parse_stations, station_initials, station_song, stations_json};

/// "Indonesia · pop · MP3 128 kbps": the country, the first tag and how the station sends its sound, whichever exist.
pub fn station_line(s: &RadioStation) -> String {
    let tag = s.tags.split(',').map(str::trim).find(|t| !t.is_empty());
    let kind = stream_kind(s);
    [Some(s.country.trim()).filter(|c| !c.is_empty()), tag, kind.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

/// "HLS" for a station sent in pieces, else its format and rate as the station list gives them.
fn stream_kind(s: &RadioStation) -> Option<String> {
    let path = s.url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
    if path.ends_with(".m3u8") {
        return Some("HLS".into());
    }
    let codec = Some(s.codec.trim().to_uppercase()).filter(|c| !c.is_empty() && c != "UNKNOWN");
    match (codec, s.bitrate) {
        (Some(c), 0) => Some(c),
        (Some(c), b) => Some(format!("{c} {b} kbps")),
        (None, _) => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CoverKind {
    Logo,
    Initials(String),
    Icon,
}

pub fn cover_kind(name: &str, logo: Option<&str>) -> CoverKind {
    if logo.is_some_and(|l| !l.trim().is_empty()) {
        return CoverKind::Logo;
    }
    match station_initials(name) {
        i if i.is_empty() => CoverKind::Icon,
        i => CoverKind::Initials(i),
    }
}

pub fn station_cover<'a>(ui: &mut Ui, name: &str, logo: Option<&str>, size: f32, radius: f32) -> El<'a> {
    let th = *ui.theme();
    // a logo that failed to load drops to the next kind
    let logo = logo.filter(|l| ui.images.status(l) != ImageStatus::Failed);
    let base = row()
        .size(size, size)
        .no_shrink()
        .justify_center()
        .align_center()
        .radius(radius)
        .clip()
        .bg(th.ink(0.08));
    match cover_kind(name, logo) {
        CoverKind::Logo => {
            let img = logo.and_then(|l| ui.images.get(l, size, size, 2.0));
            base.child(image(img, Fit::Cover).size(size, size))
        }
        CoverKind::Initials(i) => {
            let style = TextStyle::manrope((size * 0.34).round(), 800).color(th.ink(0.7));
            let tag = (size >= 96.0).then(|| {
                icon("radio", 16.0, th.ink(0.5))
                    .absolute()
                    .margin(0.0, 0.0, 8.0, 0.0)
                    .align_end()
            });
            base.child(text(i, style)).child_opt(tag)
        }
        CoverKind::Icon => base.child(icon("radio", (size * 0.46).round(), th.ink(0.5))),
    }
}

/// The station logo for "radio:" ids, the song's picture otherwise.
pub fn song_cover<'a>(ui: &mut Ui, song: &model::Song, size: f32, radius: f32) -> El<'a> {
    let url = song.thumbnail_url.as_deref();
    if audio::is_radio_id(&song.id.0) {
        return station_cover(ui, &song.title, url, size, radius);
    }
    // shortcut: 06's `widgets::cover` is not on this branch yet, so draw the picture plainly
    let img = url.and_then(|u| ui.images.get(&crate::art_at(u, size > 100.0), size, size, 2.0));
    let th = *ui.theme();
    div()
        .size(size, size)
        .no_shrink()
        .radius(radius)
        .clip()
        .bg(th.ink(0.08))
        .child(image(img, Fit::Cover).size(size, size))
}

/// "LIVE  Now: …"
pub fn on_air_line<'a>(now: Option<&str>, size: f32) -> El<'a> {
    let th = Theme::default();
    let now = now.map(str::trim).filter(|n| !n.is_empty());
    let words = now.map_or_else(|| "Live radio".to_string(), |n| format!("Now: {n}"));
    row()
        .align_center()
        .gap(8.0)
        .min_w(0.0)
        .child(text(
            "LIVE",
            TextStyle::albert(10.5, 800).color(th.accent).tracking(0.06),
        ))
        .child(text(words, TextStyle::albert(size, 500).color(th.ink(0.6)).lines(1)).min_w(0.0))
}

/// (element, clicked)
pub fn star_button<'a>(ui: &mut Ui, starred: bool, uuid: &str) -> (El<'a>, bool) {
    let th = *ui.theme();
    let bid = id(&format!("radio.star.{uuid}"));
    let label = if starred {
        "Remove from Your stations"
    } else {
        "Add to Your stations"
    };
    let (glyph_name, color) = if starred {
        ("star", th.accent)
    } else {
        ("star-outline", th.ink(0.35))
    };
    let el = row()
        .id(bid)
        .size(32.0, 32.0)
        .no_shrink()
        .justify_center()
        .align_center()
        .circle()
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(label)
        .tooltip(label, None, Side::Top)
        .child(icon(glyph_name, 18.0, color));
    (el, ui.clicked(bid))
}

pub fn starred(cx: &AppCx) -> Vec<RadioStation> {
    parse_stations(&cx.store.radio_favourites.raw().unwrap_or_default()).unwrap_or_default()
}

pub fn toggle_star(cx: &AppCx, s: &RadioStation) {
    let mut list = starred(cx);
    match list.iter().position(|x| x.uuid == s.uuid) {
        Some(i) => {
            list.remove(i);
        }
        None => list.push(s.clone()),
    }
    cx.store.radio_favourites.set_raw(&stations_json(&list));
}

pub fn play_station(cx: &AppCx, s: &RadioStation) {
    // the stream address is already in hand, so starting it needs no second lookup online
    cx.sources.streams.remember_station(s);
    cx.send(audio::Command::PlayList {
        songs: vec![QueueSong::from(station_song(s))],
        start: 0,
        from: Some("Radio".into()),
    });
    let (radio, uuid) = (cx.radio.clone(), s.uuid.clone());
    cx.rt.spawn(async move { radio.click(&uuid).await });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::with_fake_cx;
    use std::time::Duration;

    fn st(country: &str, tags: &str) -> RadioStation {
        RadioStation {
            uuid: "u1".into(),
            name: "Harbor FM".into(),
            url: "https://radio.example/h".into(),
            logo: None,
            country: country.into(),
            tags: tags.into(),
            codec: "MP3".into(),
            bitrate: 128,
        }
    }

    #[test]
    fn lines() {
        assert_eq!(
            station_line(&st("Indonesia", "pop,dance")),
            "Indonesia · pop · MP3 128 kbps"
        );
        assert_eq!(station_line(&st("", ",jazz")), "jazz · MP3 128 kbps");
        let hls = RadioStation {
            url: "http://radio.example/live/chunklist.m3u8?x=1".into(),
            codec: "UNKNOWN".into(),
            ..st("Japan", "")
        };
        assert_eq!(station_line(&hls), "Japan · HLS");
        let bare = RadioStation {
            codec: String::new(),
            ..st("Japan", "")
        };
        assert_eq!(station_line(&bare), "Japan");
    }

    #[test]
    fn symbols_name_shows_the_icon() {
        assert_eq!(cover_kind("!!!", None), CoverKind::Icon);
        assert_eq!(cover_kind("Prambors FM", None), CoverKind::Initials("PF".into()));
        assert_eq!(cover_kind("Prambors FM", Some("https://x/logo.png")), CoverKind::Logo);
    }

    #[test]
    fn star_round_trip() {
        with_fake_cx(|cx| {
            cx.store.radio_favourites.set_raw("[]");
            let s = st("Japan", "jazz");
            toggle_star(cx, &s);
            assert_eq!(starred(cx).len(), 1);
            toggle_star(cx, &s);
            assert!(starred(cx).is_empty());
        });
    }

    #[test]
    fn play_starts_the_station() {
        with_fake_cx(|cx| {
            play_station(cx, &st("Japan", "jazz"));
            let mut state = cx.player.state.clone();
            let got = cx.rt.block_on(async {
                let ready = state.wait_for(|p| p.song.as_ref().is_some_and(|s| s.id.0 == "radio:u1"));
                tokio::time::timeout(Duration::from_secs(5), ready).await.is_ok()
            });
            assert!(got);
        });
    }

    #[test]
    fn play_counts_a_click() {
        use std::sync::{Arc, Mutex};
        struct Count(Mutex<Vec<String>>);
        #[async_trait::async_trait]
        impl sources::RadioLookup for Count {
            async fn search(&self, _: &str, _: &str, _: &str, _: u32) -> sources::Result<Vec<RadioStation>> {
                Ok(vec![])
            }
            async fn click(&self, uuid: &str) {
                self.0.lock().expect("lock").push(uuid.into());
            }
        }
        with_fake_cx(|cx| {
            let c = Arc::new(Count(Mutex::new(vec![])));
            cx.radio = c.clone();
            play_station(cx, &st("Japan", "jazz"));
            std::thread::sleep(Duration::from_millis(200));
            assert_eq!(*c.0.lock().expect("lock"), ["u1"]);
        });
    }
}
