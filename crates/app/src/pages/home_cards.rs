//! The cards under the song on Home (mockup `home-e1.html`): Your rotation (or Pick your artists, before anything was
//! played), and Radio.

use crate::pages::kit::count;
use crate::widgets::cover;
use crate::{AppCx, Route};
use engine::{
    Color, Cursor, Curve, El, Fill, Id, Path, PathStyle, Rect, Role, Side, Span, TextStyle, Tween, Ui, col, div, icon,
    id, paint, row, spans, sub, text,
};
use model::Song;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

const CARD_H: f32 = 196.0;
const SIDE_W: f32 = 248.0;
/// The rotation card's width from which Your no. 1 stands beside the week.
const TOP_ONE_FROM: f32 = 640.0;

/// This week's listening, in seconds per hour of the day and per day from Monday.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Week {
    pub hours: [u64; 24],
    pub days: [u64; 7],
    pub minutes: u32,
    /// Songs heard for 30 s or more.
    pub songs: usize,
    pub peak: usize,
    /// The song heard longest this week, and how many times it was heard for 30 s or more.
    pub top: Option<(Song, u32)>,
}

pub fn week_numbers(rows: &[store::ListenRow], now_ms: i64, tz: &jiff::tz::TimeZone) -> Week {
    let mut w = Week::default();
    let Ok(now) = jiff::Timestamp::from_millisecond(now_ms) else {
        return w;
    };
    let monday = store::week_start(now.to_zoned(tz.clone()).date());
    let since = monday
        .to_zoned(tz.clone())
        .map_or(i64::MIN, |z| z.timestamp().as_millisecond());
    let mut heard = HashSet::new();
    let mut per_song: Vec<(u64, u32, Option<&Song>)> = vec![];
    let mut place = HashMap::new();
    for r in rows.iter().filter(|r| r.started_at >= since) {
        let Ok(at) = jiff::Timestamp::from_millisecond(r.started_at) else {
            continue;
        };
        let at = at.to_zoned(tz.clone());
        let s = u64::from(r.seconds_heard);
        w.hours[at.hour() as usize] += s;
        w.days[at.weekday().to_monday_zero_offset() as usize] += s;
        let full = s * 1000 >= store::LISTEN_MS;
        if full {
            heard.insert(&r.song_id);
        }
        let i = *place.entry(&r.song_id).or_insert_with(|| {
            per_song.push((0, 0, None));
            per_song.len() - 1
        });
        let e = &mut per_song[i];
        e.0 += s;
        e.1 += u32::from(full);
        e.2 = r.song.as_ref().or(e.2);
    }
    w.minutes = store::minutes_of(w.days.iter().sum());
    w.songs = heard.len();
    // the first of equal hours wins, like the Kotlin app
    w.peak = (0..24).fold(0, |best, h| if w.hours[h] > w.hours[best] { h } else { best });
    w.top = per_song
        .iter()
        .filter(|(secs, ..)| *secs > 0)
        .fold(None::<&(u64, u32, Option<&Song>)>, |best, e| match best {
            Some(b) if b.0 >= e.0 => Some(b),
            _ => Some(e),
        })
        .and_then(|(_, plays, song)| song.map(|s| (s.clone(), *plays)));
    w
}

/// The line under the card's headline.
pub fn card_line(minutes: u32, songs: usize, peak: usize) -> String {
    if minutes == 0 {
        return "Nothing yet this week. Play something.".into();
    }
    format!(
        "{} {} · most around {}",
        count(songs as u64),
        if songs == 1 { "song" } else { "songs" },
        store::hour_name(peak)
    )
}

/// The wave's height at step `i` of `steps`, measured from the middle line: `swell` 0 is the resting swing, 1 fully
/// lively; `drift` runs 0 to 1 once round.
pub fn wave_y(i: usize, steps: usize, swell: f32, drift: f32) -> f32 {
    let t = i as f32 / steps as f32;
    let amp = 5.0 + 5.0 * swell;
    amp * (std::f32::consts::TAU * (1.6 * t - drift)).sin() * (0.35 + 0.65 * (std::f32::consts::PI * t).sin())
}

type Cached = (Instant, Option<(Week, jiff::civil::Date)>);

thread_local! {
    // the week, read from the database at most every few seconds instead of every frame
    static WEEK: RefCell<Option<Cached>> = const { RefCell::new(None) };
}

/// `None` while nothing was ever heard. Today's weekday (0 is Monday) comes with it.
fn this_week(cx: &AppCx) -> Option<(Week, usize)> {
    let tz = jiff::tz::TimeZone::system();
    let now = jiff::Timestamp::now();
    let today = now.to_zoned(tz.clone());
    let fresh = WEEK.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(5))
            .map(|(_, w)| w.as_ref().map(|(w, _)| w.clone()))
    });
    let week = match fresh {
        Some(w) => w,
        None => {
            let w = cx.db.any_listens().unwrap_or(false).then(|| {
                let monday = store::week_start(today.date());
                let since = monday
                    .to_zoned(tz.clone())
                    .map_or(0, |z| z.timestamp().as_millisecond());
                let rows = cx.db.listens_since(since).unwrap_or_default();
                (week_numbers(&rows, now.as_millisecond(), &tz), monday)
            });
            WEEK.with(|c| *c.borrow_mut() = Some((Instant::now(), w.clone())));
            w.map(|(w, _)| w)
        }
    };
    week.map(|w| (w, today.weekday().to_monday_zero_offset() as usize))
}

/// One card of the row: 196 tall, lighter under the pointer unless it brings its own colour.
fn shell<'a>(ui: &Ui, cid: Id, label: &'static str, own: Option<Color>) -> El<'a> {
    let th = ui.theme();
    let fill = own.unwrap_or(th.ink(if ui.hovered(cid) { 0.07 } else { 0.045 }));
    div()
        .id(cid)
        .h(CARD_H)
        .radius(14.0)
        .bg(fill)
        .ring(1.0, 0.0, th.ink(0.06))
        .ring_inside()
        .clip()
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(label)
}

/// The card's one link, lit while the card is under the pointer.
fn go<'a>(ui: &Ui, card: Id, words: &'static str, rest: Color, weight: u16) -> El<'a> {
    let th = ui.theme();
    let color = if ui.hovered(card) { th.accent } else { rest };
    text(words, TextStyle::albert(13.0, weight).color(color).lines(1))
}

/// The small grey line on a card's top.
fn kicker<'a>(ui: &Ui, words: &'static str) -> El<'a> {
    text(words, TextStyle::albert(12.0, 600).color(ui.theme().ink(0.5)).lines(1))
}

/// The week as a glowing ring: one ray per hour, midnight on top, minutes in the middle.
fn hour_ring<'a>(size: f32, hours: [u64; 24], minutes: u32, accent: Color) -> El<'a> {
    let face = Color::hex(0x1A1210);
    let most = hours.iter().copied().max().unwrap_or(0).max(1) as f32;
    let (near, far) = (accent.lerp(Color::WHITE, 0.4), accent.lerp(Color::hex(0xFF0000), 0.15));
    let rays = paint(move |p, r| {
        let k = r.w.min(r.h) / 200.0;
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        p.scene.fill(
            Rect::new(cx - 88.0 * k, cy - 88.0 * k, 176.0 * k, 176.0 * k),
            88.0 * k,
            Fill::Radial {
                center: (cx, cy),
                radius: (88.0 * k, 88.0 * k),
                inner: accent.with_alpha(0.55),
                outer: accent.with_alpha(0.0),
                eased: true,
            },
        );
        for (h, v) in hours.iter().enumerate() {
            let a = h as f32 / 24.0 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            let (dx, dy) = (a.cos(), a.sin());
            if *v == 0 {
                let (x, y) = (cx + dx * 60.0 * k, cy + dy * 60.0 * k);
                let d = 1.4 * k;
                p.scene.fill(
                    Rect::new(x - d, y - d, 2.0 * d, 2.0 * d),
                    d,
                    p.theme.ink(0.7).with_alpha(0.28),
                );
                continue;
            }
            let f = *v as f32 / most;
            let mut line = Path::new();
            line.move_to(cx + dx * 60.0 * k, cy + dy * 60.0 * k);
            line.line_to(cx + dx * (66.0 + 34.0 * f) * k, cy + dy * (66.0 + 34.0 * f) * k);
            let color = near.lerp(far, 0.63 + 0.17 * f).with_alpha(0.45 + 0.55 * f);
            let style = PathStyle::Stroke {
                width: (3.0 + 3.0 * f) * k,
                dash: None,
                round: true,
            };
            p.scene.path(p.text, &line, style, color);
        }
        let disc = Rect::new(cx - 52.0 * k, cy - 52.0 * k, 104.0 * k, 104.0 * k);
        p.scene.fill(disc, 52.0 * k, face);
        p.scene.stroke(disc, [52.0 * k; 4], 3.0 * k, accent);
    })
    .absolute()
    .inset(0.0);
    let ink = Color::hex(0xF2F3F5);
    div().size(size, size).no_shrink().child(rays).child(
        col()
            .absolute()
            .inset(0.0)
            .align_center()
            .justify_center()
            .child(text(
                count(u64::from(minutes)),
                TextStyle::manrope(30.0, 700).color(ink).line_height(1.0),
            ))
            .child(text("minutes", TextStyle::albert(11.0, 400).color(ink.with_alpha(0.5))).margin(3.0, 0.0, 0.0, 0.0)),
    )
}

fn rotation_card<'a>(ui: &mut Ui, cx: &mut AppCx, week: Week, today: usize) -> El<'a> {
    let th = *ui.theme();
    let card = id("home.rotation_card");
    if ui.clicked(card) {
        cx.nav.go(Route::Rotation);
    }
    let head = if week.minutes == 0 {
        "Still warm".to_string()
    } else {
        format!("{} listener", store::hour_kind(week.peak))
    };
    let heading = spans(
        vec![Span::new(head), Span::new(".").color(th.accent)],
        TextStyle::manrope(30.0, 800).color(th.ink).line_height(1.05).lines(1),
    );
    let most = week.days.iter().copied().max().unwrap_or(0).max(1) as f32;
    let dots = row()
        .gap(8.0)
        .margin(14.0, 0.0, 0.0, 0.0)
        .children("MTWTFSS".chars().enumerate().map(|(i, l)| {
            let v = week.days[i];
            let color = if v == 0 || i > today {
                th.ink(0.1)
            } else {
                th.accent.with_alpha(0.3 + 0.7 * (v as f32 / most).sqrt())
            };
            let dot = div().size(14.0, 14.0).circle().bg(color);
            let dot = if i == today { dot.ring(1.5, 2.0, th.accent) } else { dot };
            let (weight, ink) = if i == today { (700, th.ink) } else { (400, th.ink(0.4)) };
            col()
                .align_center()
                .gap(4.0)
                .child(dot)
                .child(text(l.to_string(), TextStyle::albert(10.0, weight).color(ink)))
        }));
    let words = col()
        .grow(1.0)
        .min_w(0.0)
        .child(kicker(ui, "Your rotation · this week"))
        .child(heading.margin(6.0, 0.0, 0.0, 0.0))
        .child(
            text(
                card_line(week.minutes, week.songs, week.peak),
                TextStyle::albert(13.0, 400).color(th.ink(0.6)).lines(1),
            )
            .margin(6.0, 0.0, 0.0, 0.0),
        )
        .child(dots)
        .child(go(ui, card, "See your rotation ›", th.ink(0.7), 600).margin(14.0, 0.0, 0.0, 0.0));
    let wide = ui.rect(card).is_some_and(|r| r.w >= TOP_ONE_FROM);
    let top = week.top.filter(|_| wide).map(|(song, plays)| {
        col()
            .w(150.0)
            .h(CARD_H)
            .no_shrink()
            .justify_center()
            .pad(0.0, 0.0, 0.0, 22.0)
            .hairline(Side::Left, th.ink(0.07))
            .child(text("Your no. 1", TextStyle::albert(12.0, 600).color(th.accent)).margin(0.0, 0.0, 10.0, 0.0))
            .child(cover(ui, song.thumbnail_url.as_deref(), 84.0, 6.0, false))
            .child(
                text(song.title.clone(), TextStyle::albert(14.0, 600).color(th.ink).lines(1))
                    .margin(10.0, 0.0, 0.0, 0.0),
            )
            .child(text(
                format!(
                    "{} · {} {}",
                    song.artist,
                    plays,
                    if plays == 1 { "play" } else { "plays" }
                ),
                TextStyle::albert(12.0, 400).color(th.ink(0.55)).lines(1),
            ))
    });
    shell(ui, card, "Your rotation", None)
        .flex_row()
        .align_center()
        .gap(22.0)
        .pad(0.0, 26.0, 0.0, 22.0)
        .child(hour_ring(148.0, week.hours, week.minutes, th.accent))
        .child(words)
        .child_opt(top)
}

/// The wave along the card's bottom edge, with a faint fill under it.
fn wave<'a>(swell: f32, drift: f32, accent: Color) -> El<'a> {
    paint(move |p, r| {
        let steps = 64;
        let mid = r.y + r.h * 0.64;
        let mut line = Path::new();
        for i in 0..=steps {
            let (x, y) = (
                r.x + r.w * i as f32 / steps as f32,
                mid + wave_y(i, steps, swell, drift),
            );
            if i == 0 {
                line.move_to(x, y);
            } else {
                line.line_to(x, y);
            }
        }
        let mut area = line.clone();
        area.line_to(r.x + r.w, r.y + r.h);
        area.line_to(r.x, r.y + r.h);
        area.close();
        p.scene
            .path(p.text, &area, PathStyle::Fill, accent.with_alpha(0.07 + 0.05 * swell));
        let style = PathStyle::Stroke {
            width: 2.0,
            dash: None,
            round: true,
        };
        p.scene
            .path(p.text, &line, style, accent.with_alpha(0.5 + 0.35 * swell));
    })
    .absolute()
    .left(0.0)
    .right(0.0)
    .bottom(0.0)
    .h(44.0)
}

fn radio_card<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let th = *ui.theme();
    let card = id("home.radio_card");
    if ui.clicked(card) {
        cx.nav.go(Route::Radio);
    }
    let station = cx.state.player.current().filter(|s| audio::is_radio_id(&s.id.0));
    let live = station.is_some() && cx.state.player.playing && !ui.reduce_motion();
    let swell = ui.flag(sub(card, 1), live, Tween::new(900, Curve::Standard));
    let drift = if live || swell > 0.0 {
        ui.keep_moving();
        (ui.time() / 4.0).rem_euclid(1.0)
    } else {
        0.0
    };
    let style = TextStyle::albert(13.0, 400)
        .color(th.ink(0.55))
        .line_height(1.4)
        .lines(2);
    let line = match station {
        None => text("Live stations and nonstop music", style),
        Some(s) => spans(
            vec![
                Span::new(cx.state.detail.on_air.clone().unwrap_or_else(|| s.title.clone())),
                Span::new("  "),
                Span::new("LIVE").color(th.accent).weight(700),
            ],
            style,
        ),
    };
    let glyph = div()
        .size(40.0, 40.0)
        .no_shrink()
        .circle()
        .bg(th.accent.with_alpha(0.14))
        .align_center()
        .justify_center()
        .child(icon("radio", 20.0, th.accent));
    shell(ui, card, "Radio", None)
        .flex_col()
        .pad(20.0, 20.0, 0.0, 20.0)
        .child(wave(swell, drift, th.accent))
        .child(glyph)
        .child(text("Radio", TextStyle::manrope(20.0, 700).color(th.ink)).margin(14.0, 0.0, 0.0, 0.0))
        .child(line.margin(3.0, 0.0, 0.0, 0.0))
        .child(go(ui, card, "Open ›", th.ink(0.7), 600).margin(10.0, 0.0, 0.0, 0.0))
}

/// Before anything was played: the picked artists' faces, or where to start picking them.
fn pick_card<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let th = *ui.theme();
    let card = id("home.pick_card");
    if ui.clicked(card) {
        cx.nav.go(Route::Artists);
    }
    let picked = cx.settings.picked_artists();
    let (head, line, link) = if picked.is_empty() {
        (
            "Pick your artists",
            "Their new songs and picks fill this page.",
            "Choose artists ›",
        )
    } else {
        (
            "Your artists",
            "Their new songs and picks fill this page.",
            "Edit artists ›",
        )
    };
    let title = spans(
        vec![Span::new(head), Span::new(".").color(th.accent)],
        TextStyle::manrope(28.0, 800).color(th.ink).lines(1),
    );
    let faces = row()
        .margin(16.0, 0.0, 0.0, 0.0)
        .children(picked.iter().take(6).enumerate().map(|(i, a)| {
            div()
                .no_shrink()
                .ring(3.0, 0.0, th.bg)
                .circle()
                .margin(0.0, 0.0, 0.0, if i == 0 { 0.0 } else { -10.0 })
                .child(cover(ui, a.thumbnail_url.as_deref(), 44.0, 22.0, false))
        }));
    shell(ui, card, head, None)
        .flex_col()
        .justify_center()
        .pad(0.0, 28.0, 0.0, 28.0)
        .child(title)
        .child(text(line, TextStyle::albert(13.0, 400).color(th.ink(0.6)).lines(1)).margin(6.0, 0.0, 0.0, 0.0))
        .child_if(!picked.is_empty(), || faces)
        .child(go(ui, card, link, th.ink(0.7), 600).margin(16.0, 0.0, 0.0, 0.0))
}

/// Your rotation leads (once anything was heard), Radio last.
pub fn cards_row<'a>(ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
    let rotation = this_week(cx).map(|(w, today)| rotation_card(ui, cx, w, today));
    let lead = match rotation {
        Some(r) => Some(r),
        None if cx.state.shown_song().is_none() => Some(pick_card(ui, cx)),
        None => None,
    };
    let alone = lead.is_none();
    let mut out = row().w_full().gap(12.0).margin(40.0, 0.0, 0.0, 0.0);
    if let Some(r) = lead {
        out = out.child(r.grow(1.0).min_w(0.0));
    }
    let radio = radio_card(ui, cx);
    out.child(if alone {
        radio.grow(1.0)
    } else {
        radio.w(SIDE_W).no_shrink()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::ListenRow;

    fn listen(at: &str, secs: u32, song: &str) -> ListenRow {
        ListenRow {
            started_at: at.parse::<jiff::Timestamp>().unwrap().as_millisecond(),
            song_id: model::SongId(song.into()),
            seconds_heard: secs,
            skipped: false,
            song: Some(Song {
                title: song.to_uppercase(),
                ..crate::testkit::song(song)
            }),
        }
    }

    #[test]
    fn week() {
        let rows = [
            listen("2026-12-14T21:10:00Z", 600, "a"),
            listen("2026-12-14T21:40:00Z", 20, "b"),
            listen("2026-12-16T08:00:00Z", 1200, "a"),
        ];
        let now = "2026-12-18T12:00:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond();
        let w = week_numbers(&rows, now, &jiff::tz::TimeZone::UTC);
        assert_eq!((w.hours[21], w.hours[8]), (620, 1200));
        assert_eq!(w.days, [620, 0, 1200, 0, 0, 0, 0]);
        assert_eq!((w.minutes, w.songs, w.peak), (30, 1, 8));
        let (top, plays) = w.top.unwrap();
        assert_eq!((top.title.as_str(), plays), ("A", 2));
    }

    #[test]
    fn card_words() {
        assert_eq!(card_line(0, 0, 0), "Nothing yet this week. Play something.");
        assert_eq!(card_line(412, 96, 22), "96 songs · most around 10 pm");
        assert_eq!(card_line(3, 1, 9), "1 song · most around 9 am");
    }

    #[test]
    fn wave_calm_at_rest() {
        assert!((wave_y(32, 64, 0.0, 0.0)).abs() <= 5.0);
    }
}
