//! What the bot's messages say, without Discord: a picture beside the text, the lines, the buttons.

use crate::NowPlaying;
use model::{Song, SongId};

/// A button under a card; `id` is what Discord sends back when it is pressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardButton {
    pub id: String,
    pub label: String,
    pub danger: bool,
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub thumbnail: Option<String>,
    pub lines: Vec<String>,
    pub buttons: Vec<CardButton>,
}

const BAR: usize = 12;
const QUEUE_PAGE: usize = 10;

fn button(id: &str, label: &str) -> CardButton {
    CardButton {
        id: id.into(),
        label: label.into(),
        danger: false,
        disabled: false,
    }
}

pub fn ordinal(n: usize) -> String {
    let suffix = match n {
        _ if (11..=13).contains(&(n % 100)) => "th",
        _ if n % 10 == 1 => "st",
        _ if n % 10 == 2 => "nd",
        _ if n % 10 == 3 => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// `1:15 ▬▬▬●──────── 4:11`: 12 segments, the dot where the song is.
pub fn time_bar(pos_ms: u64, dur_ms: u64) -> String {
    let pos = pos_ms.min(dur_ms);
    let at = if dur_ms == 0 {
        0
    } else {
        ((pos as f64 / dur_ms as f64 * BAR as f64) as usize).min(BAR - 1)
    };
    format!(
        "{} {}●{} {}",
        clock(pos),
        "▬".repeat(at),
        "─".repeat(BAR - 1 - at),
        clock(dur_ms)
    )
}

/// The live player: what plays, how far, who added it, where, and the next three.
pub fn player_card(
    n: &NowPlaying,
    channel: &str,
    listeners: usize,
    added_by: &dyn Fn(&SongId) -> Option<String>,
) -> Card {
    // a song still loading isn't playing yet, but it is meant to
    let playing = n.playing || n.wants_play;
    let mut lines = vec![if playing { "NOW PLAYING" } else { "PAUSED" }.to_string()];
    match &n.song {
        Some(s) => {
            lines.push(format!("**{}** · {}", cut(&s.title), cut(&s.artist)));
            lines.push(time_bar(n.position_ms, n.duration_ms));
        }
        None => lines.push("Nothing playing".into()),
    }
    let place = format!("in {channel} · {listeners} listening");
    lines.push(match n.song.as_ref().and_then(|s| added_by(&s.id)) {
        Some(who) => format!("added by {who} · {place}"),
        None => place,
    });
    if !n.up_next.is_empty() {
        lines.push("Up next".into());
        for (i, s) in n.up_next.iter().take(3).enumerate() {
            lines.push(format!("{}. {} · {}", i + 1, cut(&s.title), cut(&s.artist)));
        }
    }
    let buttons = vec![
        if playing {
            button("mb:pause", "Pause")
        } else {
            button("mb:play", "Play")
        },
        button("mb:skip", "Skip"),
        button("mb:queue", "Queue"),
        CardButton {
            danger: true,
            ..button("mb:leave", "Leave")
        },
    ];
    Card {
        thumbnail: cover(n.song.as_ref()),
        lines,
        buttons,
    }
}

/// The songs after the playing one, 10 a page; `page` counts from 1 and is kept within the pages there are now.
pub fn queue_card(n: &NowPlaying, page: i64) -> Card {
    let songs = &n.up_next;
    let pages = songs.len().div_ceil(QUEUE_PAGE).max(1);
    let p = page.clamp(1, pages as i64) as usize;
    let mut lines = vec![match songs.len() {
        0 => "Queue · 0 songs".to_string(),
        1 => format!("Queue · 1 song · {}", length(songs)),
        k => format!("Queue · {k} songs · {}", length(songs)),
    }];
    if songs.is_empty() {
        lines.push("Nothing up next.".into());
    }
    for (i, s) in songs.iter().enumerate().skip((p - 1) * QUEUE_PAGE).take(QUEUE_PAGE) {
        lines.push(format!(
            "{}. {} · {} · {}",
            i + 1,
            cut(&s.title),
            cut(&s.artist),
            clock(s.duration_sec as u64 * 1000)
        ));
    }
    let nav = |id: String, label: &str, disabled| CardButton {
        disabled,
        ..button(&id, label)
    };
    Card {
        thumbnail: None,
        lines,
        buttons: vec![
            nav(format!("mb:page:{}", p - 1), "◀ Previous", p == 1),
            nav("mb:page".into(), &format!("{p} / {pages}"), true),
            nav(format!("mb:page:{}", p + 1), "Next ▶", p == pages),
        ],
    }
}

/// /play's answer: added to the queue (`nth` its place), or playing now when `nth` is None.
pub fn added_card(song: &Song, nth: Option<usize>, by: &str) -> Card {
    let what = format!("**{}** · {}", cut(&song.title), cut(&song.artist));
    let lines = match nth {
        None => vec![format!("Playing {what}")],
        Some(k) => {
            let by = if by.is_empty() {
                String::new()
            } else {
                format!(" · added by {by}")
            };
            vec![format!("Added {what}"), format!("{} in queue{by}", ordinal(k))]
        }
    };
    Card {
        thumbnail: cover(Some(song)),
        lines,
        buttons: vec![],
    }
}

pub fn playlist_card(name: &str, songs: &[Song]) -> Card {
    let noun = if songs.len() == 1 { "song" } else { "songs" };
    Card {
        thumbnail: cover(songs.first()),
        lines: vec![format!("Playing **{}** · {} {noun}", cut(name), songs.len())],
        buttons: vec![],
    }
}

pub fn stopped_card(last_title: Option<&str>) -> Card {
    text_card(match last_title {
        Some(t) => format!("Stopped · {}", cut(t)),
        None => "Stopped".into(),
    })
}

pub fn moved_card() -> Card {
    text_card("The player moved down ↓".into())
}

fn text_card(line: String) -> Card {
    Card {
        thumbnail: None,
        lines: vec![line],
        buttons: vec![],
    }
}

/// Only a picture on the web can be shown in Discord; a local song's cover is a file on this computer.
fn cover(song: Option<&Song>) -> Option<String> {
    let url = song?.thumbnail_url.as_ref()?;
    (url.starts_with("https://") || url.starts_with("http://")).then(|| url.clone())
}

/// Long titles (some are whole video names) cut to 80 characters.
fn cut(text: &str) -> String {
    if text.chars().count() <= 80 {
        text.into()
    } else {
        text.chars().take(79).chain(['…']).collect()
    }
}

fn length(songs: &[Song]) -> String {
    let min = (songs.iter().map(|s| s.duration_sec as u64).sum::<u64>() + 30) / 60;
    if min >= 60 {
        format!("{} h {} min", min / 60, min % 60)
    } else {
        format!("{min} min")
    }
}
