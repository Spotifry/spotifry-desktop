//! Settings groups Music, Lyrics and Discord.

use super::SettingsPage;
use crate::AppCx;
use crate::Route;
use crate::pages::kit::{ItemOpts, Job, action, item, section, short_path, toggle_row};
use engine::{El, TextStyle, Ui, col, id, row, sub, text};
use sources::lyrics::{
    BETTER_LYRICS, DEEZER, KUGOU, LASTWAVE, LRC_RED, LRCLIB, NETEASE, PORTATO, SIMPMUSIC, UNISON, YOUTUBE_MUSIC,
};
use std::path::PathBuf;

#[derive(Default)]
pub struct SmallState {
    picking: Option<Job<Option<PathBuf>>>,
    // rows borrow their words from the page
    words: Vec<String>,
}

pub fn folder_line(reading: bool, songs: usize) -> String {
    if reading {
        "Looking for songs…".into()
    } else {
        format!(
            "{songs} song{}, shown in Library under Music folder",
            if songs == 1 { "" } else { "s" }
        )
    }
}

pub fn source_line(name: &str) -> &'static str {
    match name {
        YOUTUBE_MUSIC => {
            "Line by line, from LyricFind. Made for that exact upload, so covers and DJ versions get theirs."
        }
        BETTER_LYRICS | LRC_RED => "Word by word.",
        PORTATO => "Word by word, a big catalogue.",
        UNISON => "Written by listeners.",
        LASTWAVE => "Word or line by line, from Lastwave Lyrics (clashgram.org).",
        KUGOU => "Line by line.",
        SIMPMUSIC | NETEASE | DEEZER => "Line by line.",
        LRCLIB => "Line by line. Always asked last, when the others have nothing timed.",
        _ => "",
    }
}

pub fn lyrics_lead(on: usize, all: usize) -> String {
    format!(
        "{on} of {all} sources on. The first one with timed lyrics is used; move a source up to try it sooner. Pick one \
         for the song that is playing from the lyrics button in Now playing."
    )
}

pub fn music_view<'a>(ui: &mut Ui, cx: &mut AppCx, page: &'a mut SettingsPage) -> El<'a> {
    let th = *ui.theme();
    let st = &mut page.small;
    if let Some(Some(dir)) = st.picking.as_mut().and_then(Job::take) {
        cx.settings.set_music_folder(&dir);
        cx.folder.choose(dir);
        let f = cx.folder.clone();
        cx.rt.spawn(async move { f.refresh().await });
        st.picking = None;
    }
    let busy = st.picking.as_ref().is_some_and(Job::running);
    if !busy {
        st.picking = None;
    }
    let folder = cx.folder.folder();
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let reading = *cx.folder.reading().borrow();
    let songs = cx.folder.songs().borrow().len();
    st.words = vec![folder_line(reading, songs), short_path(&folder, &home)];
    let [line, shown] = &st.words[..] else { unreachable!() };

    let (folder_row, clicked) = item(
        ui,
        id("music.folder"),
        "Music folder",
        Some(line),
        ItemOpts {
            clickable: true,
            ..Default::default()
        },
        Some(
            row()
                .gap(16.0)
                .align_center()
                .child(
                    text(
                        shown.as_str(),
                        TextStyle::albert(14.0, 400).color(th.ink(0.52)).lines(1),
                    )
                    .max_w(220.0),
                )
                .child(action("Change", false)),
        ),
    );
    if clicked && !busy {
        st.picking = Some(Job::spawn(cx, async move {
            platform::files::pick_folder("Pick your music folder", &folder).await
        }));
    }
    let (hide_row, flip) = toggle_row(
        ui,
        id("music.hide"),
        "Hide non-music audio",
        Some("Clips under 30 seconds and recordings."),
        cx.settings.hide_non_music(),
    );
    if let Some(v) = flip {
        cx.settings.set_hide_non_music(v);
    }
    col().child(section(None, vec![folder_row, hide_row]))
}

pub fn lyrics_view<'a>(ui: &mut Ui, cx: &mut AppCx, _page: &'a mut SettingsPage) -> El<'a> {
    let th = *ui.theme();
    let off = cx.settings.lyrics_off();
    let all = sources::LYRICS_SOURCES.len();
    let lead = lyrics_lead(
        all - off
            .iter()
            .filter(|n| sources::LYRICS_SOURCES.contains(&n.as_str()))
            .count(),
        all,
    );
    let me = id("lyrics.src");
    let (up, dn) = (100, 200);
    // moves first, so the rows below are drawn in the new order
    let mut order = sources::lyrics_order(&cx.settings.lyrics_order());
    let movable = order.len() - 1; // LRCLIB stays last
    for i in 0..movable {
        let to = if ui.clicked(sub(me, up + i as u64)) && i > 0 {
            i - 1
        } else if ui.clicked(sub(me, dn + i as u64)) && i + 1 < movable {
            i + 1
        } else {
            continue;
        };
        order.swap(i, to);
        cx.settings.set_lyrics_order(&order);
        break;
    }
    let mut rows = vec![];
    for (i, name) in order.into_iter().enumerate() {
        let n = i as u64;
        let on = !off.contains(name);
        let (r, flip) = toggle_row(ui, sub(me, n), name, Some(source_line(name)), on);
        if let Some(v) = flip {
            cx.settings.set_lyrics_source(name, v);
        }
        let arrows = if i < movable {
            row()
                .child(super::lossless::arrow(
                    ui,
                    sub(me, up + n),
                    "↑",
                    "Move up",
                    i == 0,
                    true,
                ))
                .child(super::lossless::arrow(
                    ui,
                    sub(me, dn + n),
                    "↓",
                    "Move down",
                    i + 1 == movable,
                    true,
                ))
        } else {
            row().w(56.0)
        };
        rows.push(
            row()
                .w_full()
                .align_center()
                .gap(12.0)
                .child(arrows.no_shrink())
                .child(r.grow(1.0).min_w(0.0)),
        );
    }
    col()
        .child(text(lead, TextStyle::albert(14.0, 400).color(th.ink(0.52))).margin(0.0, 0.0, 6.0, 0.0))
        .child(section(None, rows))
        .child(
            text(
                "Each source gets the song's title, artist and length; YouTube Music gets the song's YouTube id.",
                TextStyle::albert(12.5, 400).color(th.ink(0.38)),
            )
            .margin(14.0, 0.0, 0.0, 0.0),
        )
}

pub fn discord_view<'a>(ui: &mut Ui, cx: &mut AppCx, page: &'a mut SettingsPage) -> El<'a> {
    let mut out = col();
    if !platform::links::DISCORD_APP_ID.is_empty() {
        let (r, flip) = toggle_row(
            ui,
            id("discord.presence"),
            "Show what you're playing",
            Some("Your Discord profile shows the song, artist and cover. Needs the Discord app open on this computer."),
            cx.settings.discord_presence(),
        );
        if let Some(v) = flip {
            cx.settings.set_discord_presence(v);
        }
        out = out.child(section(Some("Profile"), vec![r]));
    }
    if cx.desktop().is_some() {
        let bot = cx.state.desktop.bot.clone().unwrap_or(platform::bot::BotStatus::Off);
        page.small.words = vec![bot.text()];
        let (r, clicked) = item(
            ui,
            id("discord.bot"),
            "Music bot",
            Some(&page.small.words[0]),
            ItemOpts {
                clickable: true,
                ..Default::default()
            },
            Some(text(
                "Open ›",
                TextStyle::albert(14.0, 400)
                    .color(engine::Theme::default().ink(0.55))
                    .lines(1),
            )),
        );
        if clicked {
            cx.nav.go(Route::MusicBot);
        }
        out = out.child(section(None, vec![r]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_line_words() {
        assert_eq!(
            folder_line(false, 312),
            "312 songs, shown in Library under Music folder"
        );
        assert_eq!(folder_line(false, 1), "1 song, shown in Library under Music folder");
        assert_eq!(folder_line(true, 0), "Looking for songs…");
    }

    #[test]
    fn lyrics_words() {
        assert_eq!(
            source_line("YouTube Music"),
            "Line by line, from LyricFind. Made for that exact upload, so covers and DJ versions get theirs."
        );
        assert_eq!(source_line("BetterLyrics"), "Word by word.");
        assert_eq!(source_line("lrc.red"), "Word by word.");
        assert_eq!(source_line("QQ Music"), "Word by word, a big catalogue.");
        assert_eq!(source_line("Unison"), "Written by listeners.");
        assert_eq!(
            source_line("Lastwave"),
            "Word or line by line, from Lastwave Lyrics (clashgram.org)."
        );
        assert_eq!(source_line("KuGou"), "Line by line.");
    }

    #[test]
    fn lyrics_lead_words() {
        assert_eq!(
            lyrics_lead(9, 11),
            "9 of 11 sources on. The first one with timed lyrics is used; move a source up to try it sooner. Pick one \
             for the song that is playing from the lyrics button in Now playing."
        );
    }
}
