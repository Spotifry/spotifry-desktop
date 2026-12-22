//! Your rotation: the sun, what kind of listener you are, your numbers, your top songs and artists, a dot for every day.

mod days;
mod sun;
mod text;

use crate::pages::kit::Job;
use crate::pages::{SongMenu, song_cover};
use crate::{AppCx, Page, Route};
use audio::Command;
use engine::widgets::{chip, link};
use engine::{
    Color, Cursor, El, Rect, Role, Side, TextStyle, Track, Ui, col, div, icon, id, id_at, paint, row, text as words,
};
use jiff::tz::TimeZone;
use model::{QueueSong, Song};
use sources::{Catalog, PageLink};
use std::sync::Arc;
use store::{ListeningStats, Period, PeriodId, hour_name, listening_stats, minutes_of, sun_scale};
use sun::{SunMotion, SunOpts, sun};
use text::{
    artist_size, artist_time, listener_line, listener_title, new_songs_rest, number_one_line, period_chip, played_line,
    run_line, still_going, tally,
};
use tokio::sync::watch;

const DOT: f32 = 14.0;
const GAP: f32 = 4.0;
/// The page's width (the window less the rail and the margins) under which the sun and the numbers sit in a row, not a grid.
const NARROW: f32 = 1000.0 - 64.0 - 128.0;

type Artist = Result<Option<PageLink>, ()>;

pub struct RotationPage {
    /// The app's catalog; `with_catalog` swaps it.
    catalog: Option<Arc<dyn Catalog>>,
    changes: watch::Receiver<u64>,
    dirty: bool,
    load: Option<Job<Option<ListeningStats>>>,
    /// `None` while loading; `Some(None)` when nothing was heard.
    stats: Option<Option<ListeningStats>>,
    chips: Vec<String>,
    period: Option<PeriodId>,
    hour: Option<u8>,
    motion: SunMotion,
    artist: Option<Job<Artist>>,
}

/// The picked period when the stats have it, else the first one with listening.
fn current(s: &ListeningStats, picked: Option<PeriodId>) -> &Period {
    let want = picked
        .filter(|p| s.periods.iter().any(|x| x.id == *p))
        .unwrap_or_else(|| s.opens_on());
    s.periods.iter().find(|p| p.id == want).unwrap_or(&s.periods[0])
}

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

impl RotationPage {
    pub fn new(cx: &AppCx) -> Self {
        Self {
            catalog: Some(cx.catalog.clone()),
            changes: cx.db.changes(),
            dirty: true,
            load: None,
            stats: None,
            chips: vec![],
            period: None,
            hour: None,
            motion: SunMotion::default(),
            artist: None,
        }
    }

    pub fn with_catalog(mut self, c: Arc<dyn Catalog>) -> Self {
        self.catalog = Some(c);
        self
    }

    /// Takes what finished; starts a new count when the listening log changed.
    fn poll(&mut self, cx: &mut AppCx) {
        if self.changes.has_changed().unwrap_or(false) {
            self.changes.mark_unchanged();
            self.dirty = true;
        }
        if self.dirty && self.load.is_none() {
            self.dirty = false;
            let db = cx.db.clone();
            self.load = Some(Job::spawn(cx, async move {
                tokio::task::spawn_blocking(move || {
                    let rows = db.all_listens().ok()?;
                    listening_stats(&rows, now_ms(), &TimeZone::system())
                })
                .await
                .ok()
                .flatten()
            }));
        }
        if let Some(got) = self.load.as_mut().and_then(Job::take) {
            self.load = None;
            self.chips = got
                .iter()
                .flat_map(|s| s.periods.iter().map(|p| period_chip(p.label, p.minutes())))
                .collect();
            self.stats = Some(got);
        }
        if let Some(done) = self.artist.as_mut().and_then(Job::take) {
            self.artist = None;
            match done {
                Ok(Some(link)) => cx.nav.go(Route::Found(link)),
                _ => cx
                    .toasts
                    .show("Couldn't open that artist. Check your connection and try again.", None),
            }
        }
    }
}

fn manrope<'a>(s: impl Into<std::borrow::Cow<'a, str>>, size: f32, weight: u16, color: Color) -> El<'a> {
    words(s, TextStyle::manrope(size, weight).color(color))
}

fn albert<'a>(s: impl Into<std::borrow::Cow<'a, str>>, size: f32, color: Color) -> El<'a> {
    words(s, TextStyle::albert(size, 400).color(color))
}

/// A title in Manrope with the accent-coloured full stop after it.
fn dotted<'a>(title: String, size: f32, accent: Color, ink: Color, tracking: f32) -> El<'a> {
    let style = TextStyle::manrope(size, 800).tracking(tracking);
    row()
        .align_baseline()
        .child(words(title, style.clone().color(ink)))
        .child(words(".", style.color(accent)))
}

fn plain_play(cx: &AppCx, songs: &[Song], start: usize, from: &str) {
    cx.send(Command::PlayList {
        songs: songs.iter().cloned().map(QueueSong::from).collect(),
        start,
        from: Some(from.into()),
    });
}

fn empty<'a>(th: &engine::Theme) -> El<'a> {
    col()
        .pad(80.0, 0.0, 0.0, 0.0)
        .max_w(480.0)
        .child(dotted("Still warm".into(), 40.0, th.accent, th.ink, -0.03))
        .child(
            words(
                "Nothing heard yet. What you play is counted here, only on this computer.",
                TextStyle::albert(15.0, 400).color(th.ink(0.6)).line_height(1.5),
            )
            .margin(10.0, 0.0, 0.0, 0.0),
        )
}

fn sub_heading<'a>(title: &'a str, note: Option<String>, th: &engine::Theme) -> El<'a> {
    row()
        .align_baseline()
        .gap(14.0)
        .margin(56.0, 0.0, 16.0, 0.0)
        .child(manrope(title, 20.0, 700, th.ink))
        .child_opt(note.map(|n| albert(n, 13.0, th.ink(0.45))))
}

fn play_circle<'a>(hot: bool, th: &engine::Theme) -> El<'a> {
    row()
        .size(46.0, 46.0)
        .no_shrink()
        .circle()
        .justify_center()
        .align_center()
        .border(1.0, th.ink(0.2))
        .bg(if hot { th.ink } else { Color::rgba(0.0, 0.0, 0.0, 0.0) })
        .child(icon("play", 16.0, if hot { th.bg } else { th.ink }))
}

impl Page for RotationPage {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        self.poll(cx);
        let th = *ui.theme();

        let back_style = TextStyle::albert(14.0, 600).color(th.ink(0.6));
        let back = link(ui, id("rot.back"), "\u{2039} Home", back_style);
        if ui.clicked(id("rot.back")) {
            cx.nav.back();
        }
        let page = col().child(back);

        let Self {
            stats,
            catalog,
            artist,
            chips,
            period,
            hour,
            motion,
            ..
        } = self;
        let Some(stats) = stats.as_ref() else {
            return page;
        };
        let Some(stats) = stats.as_ref() else {
            return page.child(empty(&th));
        };

        for (i, p) in stats.periods.iter().enumerate() {
            if ui.clicked(id_at("rot.per", i)) {
                *period = Some(p.id);
                *hour = None;
            }
        }
        let cur = current(stats, *period);
        let heard = cur.seconds > 0;
        let minutes = cur.minutes();
        let narrow = ui.rect(id("rot.top")).is_some_and(|r| r.w < NARROW);

        // the sun and what its middle says
        let live = cx.state.detail.wants_play;
        let (sun_el, tap) = sun(
            ui,
            &cur.hours,
            sun_scale(minutes),
            live,
            motion,
            SunOpts {
                selected: *hour,
                ..Default::default()
            },
        );
        match tap {
            Some(Some(h)) => *hour = if *hour == Some(h) { None } else { Some(h) },
            Some(None) => *hour = None,
            None => {}
        }
        let small = TextStyle::albert(12.0, 400).color(th.ink(0.55));
        let mid = match *hour {
            None => col()
                .child(manrope(minutes.to_string(), 28.0, 700, th.ink))
                .child(words("minutes", small.clone()))
                .child(words(format!("{} songs", cur.songs), small.clone())),
            Some(h) => {
                let mins = minutes_of(cur.hours[usize::from(h)]);
                col()
                    .child(words(hour_name(usize::from(h)), small.clone()))
                    .child(manrope(mins.to_string(), 28.0, 700, th.ink))
                    .child(words("minutes", small.clone()))
                    .child_opt(cur.hour_songs[usize::from(h)].as_ref().filter(|_| mins > 0).map(|s| {
                        words(s.title.clone(), TextStyle::albert(12.0, 400).color(th.ink).lines(1))
                            .max_w(110.0)
                            .margin(4.0, 0.0, 0.0, 0.0)
                    }))
            }
        };
        let sun_box = div()
            .size(360.0, 360.0)
            .no_shrink()
            .child(
                sun_el
                    .size(360.0, 360.0)
                    .tooltip("Click a ray to see that hour", None, Side::Bottom),
            )
            .child(
                mid.absolute()
                    .inset(0.0)
                    .align_center()
                    .justify_center()
                    .role(Role::Group),
            );

        // the middle: the kind of listener, the periods, the numbers
        let peak = cur.peak_hour();
        let mut middle = col()
            .min_w(0.0)
            .child(words("Your rotation", TextStyle::albert(13.0, 600).color(th.ink(0.55))))
            .child(
                dotted(
                    listener_title(cur.seconds, stats.first_day, peak),
                    56.0,
                    th.accent,
                    th.ink,
                    -0.04,
                )
                .margin(6.0, 0.0, 0.0, 0.0),
            )
            .child(
                albert(
                    listener_line(cur.seconds, minutes, cur.label, stats.first_day, peak),
                    15.0,
                    th.ink(0.6),
                )
                .margin(8.0, 0.0, 0.0, 0.0),
            );
        if stats.periods.len() > 1 {
            middle = middle.child(
                row().wrap().gap(2.0).margin(18.0, 0.0, 0.0, -11.0).children(
                    stats
                        .periods
                        .iter()
                        .enumerate()
                        .map(|(i, p)| chip(ui, id_at("rot.per", i), &chips[i], p.id == cur.id)),
                ),
            );
        }
        if heard {
            let numbers = tally(cur.plays, cur.songs, cur.artist_count, cur.active_days);
            middle = middle.child(
                row()
                    .gap(34.0)
                    .margin(28.0, 0.0, 0.0, 0.0)
                    .children(numbers.into_iter().map(|(n, w)| {
                        col()
                            .child(manrope(n, 40.0, 700, th.ink))
                            .child(albert(w, 13.0, th.ink(0.55)))
                    })),
            );
            if cur.new_songs > 0 {
                middle = middle.child(
                    row()
                        .margin(14.0, 0.0, 0.0, 0.0)
                        .child(words(
                            cur.new_songs.to_string(),
                            TextStyle::albert(14.0, 700).color(th.accent),
                        ))
                        .child(albert(new_songs_rest(cur.new_songs), 14.0, th.ink(0.6))),
                );
            }
        }

        let top = if narrow {
            row()
                .passive(id("rot.top"))
                .gap(44.0)
                .align_center()
                .margin(14.0, 0.0, 0.0, 0.0)
                .child(sun_box)
                .child(middle.grow(1.0))
        } else {
            div()
                .passive(id("rot.top"))
                .grid(&[Track::Px(360.0), Track::MinZeroFr(1.0)])
                .gap(44.0)
                .align_center()
                .margin(14.0, 0.0, 0.0, 0.0)
                .child(sun_box)
                .child(middle)
        };
        let mut page = page.child(top);
        if heard {
            let (el, artist_click) = coming_back(ui, cx, cur, &th);
            page = page.child(el);
            if let Some(name) = artist_click {
                open_artist(artist, catalog, cx, name);
            }
        }
        if !stats.first_day {
            page = page.child(days_section(ui, stats, &th));
        }
        if let Some(song) = &stats.first {
            page = page.child(started(ui, cx, song, &stats.first_at, &th));
        }
        if stats.days.len() > 7 {
            let all = stats.periods.last().map_or(0, |p| p.songs);
            page = page.child(
                manrope(still_going(stats.days.len() as u32, all), 30.0, 800, th.ink).margin(56.0, 0.0, 0.0, 0.0),
            );
        }
        page.child(div().h(24.0))
    }
}

/// "You keep coming back": the top songs beside the top artists; the artist asked for, when one was clicked.
fn coming_back<'a>(ui: &mut Ui, cx: &mut AppCx, cur: &Period, th: &engine::Theme) -> (El<'a>, Option<String>) {
    let note = cur.label.to_lowercase();
    let current = cx.state.player.current().map(|s| s.id.0.clone());
    let songs: Vec<Song> = cur.top_songs.iter().map(|t| t.song.clone()).collect();

    let mut left = col().min_w(0.0);
    if cur.top_songs.len() < 3 {
        left = left.child(albert(
            "Your top songs show up once you've heard three.",
            14.0,
            th.ink(0.6),
        ));
    } else {
        let one = &cur.top_songs[0];
        let oid = id("rot.one");
        let hot = ui.hovered(oid);
        if ui.clicked(oid) {
            plain_play(cx, &songs, 0, "Your top songs");
        }
        left = left.child(
            row()
                .id(oid)
                .align_center()
                .gap(22.0)
                .margin(0.0, 0.0, 12.0, 0.0)
                .cursor(Cursor::Pointer)
                .role(Role::Button)
                .label(format!("Play {}", one.song.title))
                .child(song_cover(ui, &one.song, 132.0, 10.0))
                .child(
                    col()
                        .min_w(0.0)
                        .grow(1.0)
                        .child(words("Your no. 1", TextStyle::albert(13.0, 600).color(th.accent)))
                        .child(
                            words(
                                one.song.title.clone(),
                                TextStyle::manrope(28.0, 800).color(th.ink).tracking(-0.03).lines(2),
                            )
                            .margin(6.0, 0.0, 0.0, 0.0),
                        )
                        .child(
                            albert(
                                number_one_line(
                                    &store::clean_artist(&one.song.artist),
                                    one.plays,
                                    minutes_of(one.seconds),
                                ),
                                14.0,
                                th.ink(0.6),
                            )
                            .margin(4.0, 0.0, 0.0, 0.0),
                        ),
                )
                .child(play_circle(hot, th)),
        );
        for (i, t) in cur.top_songs.iter().enumerate().skip(1) {
            let rid = id_at("rot.song", i);
            let hot = ui.hovered(rid);
            let playing = current.as_deref() == Some(t.song.id.0.as_str());
            if ui.context_clicked(rid) {
                let at = ui.pointer().unwrap_or((0.0, 0.0));
                cx.overlays.open(Box::new(SongMenu::new(t.song.clone(), vec![], at)));
            } else if ui.clicked(rid) {
                plain_play(cx, &songs, i, "Your top songs");
            }
            left = left.child(
                div()
                    .id(rid)
                    .w_full()
                    .grid(&[Track::Px(44.0), Track::MinZeroFr(1.0), Track::Px(90.0)])
                    .align_center()
                    .gap(14.0)
                    .pad(8.0, 10.0, 8.0, 10.0)
                    .margin(0.0, 0.0, 0.0, -10.0)
                    .radius(8.0)
                    .bg(th.ink(if hot { 0.05 } else { 0.0 }))
                    .cursor(Cursor::Pointer)
                    .role(Role::Button)
                    .label(t.song.title.clone())
                    .child(song_cover(ui, &t.song, 44.0, 5.0))
                    .child(
                        col()
                            .min_w(0.0)
                            .child(words(
                                t.song.title.clone(),
                                TextStyle::albert(15.0, 600)
                                    .color(if playing { th.accent } else { th.ink })
                                    .lines(1),
                            ))
                            .child(albert(store::clean_artist(&t.song.artist), 13.0, th.ink(0.5))),
                    )
                    .child(albert(format!("{} plays", t.plays), 12.0, th.ink(0.45)).self_end()),
            );
        }
    }

    let mut clicked = None;
    let mut right = col()
        .min_w(0.0)
        .child(manrope("The ones you play most", 16.0, 700, th.ink(0.6)).margin(0.0, 0.0, 8.0, 0.0));
    if cur.artists.len() < 3 {
        right = right.child(albert(
            "Your top artists show up once you've heard three.",
            14.0,
            th.ink(0.6),
        ));
    } else {
        let top = cur.artists[0].seconds;
        for (i, a) in cur.artists.iter().enumerate() {
            let aid = id_at("rot.artist", i);
            if ui.clicked(aid) {
                clicked = Some(a.name.clone());
            }
            let name = TextStyle::manrope(artist_size(a.seconds, top), 800)
                .color(if i == 0 { th.accent } else { th.ink })
                .tracking(-0.03)
                .lines(1);
            let name = if ui.hovered(aid) {
                name.underline(2.0, 4.0)
            } else {
                name
            };
            right = right.child(
                col()
                    .id(aid)
                    .pad(7.0, 0.0, 7.0, 0.0)
                    .cursor(Cursor::Pointer)
                    .role(Role::Button)
                    .label(a.name.clone())
                    .child(words(a.name.clone(), name))
                    .child(albert(artist_time(minutes_of(a.seconds)), 12.5, th.ink(0.5))),
            );
        }
    }

    let el = col().child(sub_heading_owned("You keep coming back", note, th)).child(
        div()
            .grid(&[Track::MinZeroFr(1.5), Track::MinZeroFr(1.0)])
            .gap(56.0)
            .child(left)
            .child(right),
    );
    (el, clicked)
}

fn sub_heading_owned<'a>(title: &'static str, note: String, th: &engine::Theme) -> El<'a> {
    sub_heading(title, Some(note), th)
}

/// "Every day you've played": the month names over a dot for every day, then the longest run.
fn days_section<'a>(ui: &mut Ui, stats: &ListeningStats, th: &engine::Theme) -> El<'a> {
    let gid = id("rot.days");
    let step = DOT + GAP;
    let fit = ui.rect(gid).map_or(56, |r| (((r.w + GAP) / step) as usize).max(1));
    let l = days::layout(stats.first_date, stats.days.len(), fit);
    let marks = days::month_marks(l.start, stats.first_date, stats.days.len(), fit);
    let lead = i64::from(stats.first_date.weekday().to_monday_zero_offset());
    // the index into `days` of the grid's first cell; negative before the first day
    let off = 7 * l.skip as i64 - lead - 7 * l.pad as i64;
    let most = stats.days.iter().copied().max().unwrap_or(0);
    let (all, today) = (stats.days.clone(), stats.days.len() as i64 - 1);
    let (ink, accent) = (th.ink, th.accent);
    let grid = paint(move |p, r| {
        for c in 0..fit {
            for rw in 0..7 {
                let di = off + (c * 7 + rw) as i64;
                if di > today {
                    continue;
                }
                let color = match usize::try_from(di).ok().map(|i| all[i]) {
                    None => ink.mul_alpha(0.08 * 0.45),
                    Some(v) => match days::dot(v, most) {
                        t if t > 0.0 => ink.mul_alpha(0.08).lerp(accent, t),
                        _ => ink.mul_alpha(0.08),
                    },
                };
                let (x, y) = (r.x + c as f32 * step, r.y + rw as f32 * step);
                p.scene.fill(Rect::new(x, y, DOT, DOT), DOT / 2.0, color);
                if di == today {
                    p.scene.ring(Rect::new(x, y, DOT, DOT), [DOT / 2.0; 4], 1.5, 2.0, ink);
                }
            }
        }
    })
    .passive(gid)
    .w_full()
    .h(7.0 * step - GAP);
    let months = div().h(14.0).w_full().margin(0.0, 0.0, 12.0, 0.0).children(
        marks
            .into_iter()
            .map(|(c, m)| albert(m, 11.0, th.ink(0.45)).absolute().left(c as f32 * step)),
    );
    col()
        .child(sub_heading("Every day you've played", None, th))
        .child(months)
        .child(grid)
        .child(manrope(run_line(stats.longest_run), 22.0, 700, th.ink).margin(18.0, 0.0, 0.0, 0.0))
        .child(
            albert(
                played_line(stats.days_played(), stats.days.len() as u32),
                14.0,
                th.ink(0.55),
            )
            .margin(4.0, 0.0, 0.0, 0.0),
        )
}

/// "It started here": the first song, and a way to hear it again.
fn started<'a>(ui: &mut Ui, cx: &mut AppCx, song: &Song, at: &str, th: &engine::Theme) -> El<'a> {
    let fid = id("rot.first");
    let hot = ui.hovered(fid);
    if ui.clicked(fid) {
        plain_play(cx, std::slice::from_ref(song), 0, "Where it started");
    }
    let tone = if hot { th.ink } else { th.ink(0.75) };
    col().child(sub_heading("It started here", None, th)).child(
        row()
            .id(fid)
            .align_center()
            .gap(16.0)
            .max_w(560.0)
            .margin(4.0, 0.0, 0.0, 0.0)
            .cursor(Cursor::Pointer)
            .role(Role::Button)
            .label(format!("Play {} again", song.title))
            .child(song_cover(ui, song, 60.0, 8.0))
            .child(
                col()
                    .min_w(0.0)
                    .grow(1.0)
                    .child(words(
                        song.title.clone(),
                        TextStyle::albert(16.0, 600).color(th.ink).lines(1),
                    ))
                    .child(albert(store::clean_artist(&song.artist), 13.0, th.ink(0.55)))
                    .child(albert(at.to_string(), 13.0, th.ink(0.55))),
            )
            .child(
                row()
                    .align_center()
                    .gap(8.0)
                    .child(icon("play", 14.0, tone))
                    .child(words("Play it again", TextStyle::albert(14.0, 600).color(tone))),
            ),
    )
}

/// Looks the artist up in the catalog; the page opens it when the answer comes. Without a catalog it fails at once.
fn open_artist(job: &mut Option<Job<Artist>>, catalog: &Option<Arc<dyn Catalog>>, cx: &AppCx, name: String) {
    if job.is_some() {
        return;
    }
    *job = Some(match catalog.clone() {
        Some(c) => Job::spawn(
            cx,
            async move { sources::lookup_artist(&*c, &name).await.map_err(|_| ()) },
        ),
        None => Job::spawn(cx, async { Err(()) }),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{self, with_fake_cx};
    use store::ListenRow;

    fn listen(at: &str, seconds: u32, n: u32) -> ListenRow {
        let song = testkit::song(&format!("s{n}"));
        ListenRow {
            started_at: at.parse::<jiff::Timestamp>().expect("time").as_millisecond(),
            song_id: song.id.clone(),
            seconds_heard: seconds,
            skipped: false,
            song: Some(song),
        }
    }

    fn stats(rows: &[ListenRow]) -> ListeningStats {
        let now = "2026-12-17T12:00:00Z"
            .parse::<jiff::Timestamp>()
            .expect("time")
            .as_millisecond();
        listening_stats(rows, now, &TimeZone::UTC).expect("stats")
    }

    #[test]
    fn opens_on_first_period_with_listening() {
        // the week is empty, the month has 30 minutes
        let s = stats(&[
            listen("2026-11-20T10:00:00Z", 60, 1),
            listen("2026-12-02T10:00:00Z", 1800, 2),
        ]);
        assert_eq!(s.periods[0].seconds, 0);
        assert_eq!(s.opens_on(), PeriodId::Month);
        assert_eq!(current(&s, None).id, PeriodId::Month);
        assert_eq!(current(&s, Some(PeriodId::All)).id, PeriodId::All);
        assert_eq!(current(&s, Some(PeriodId::Week)).id, PeriodId::Week);
    }

    #[test]
    fn page_draws_every_state() {
        with_fake_cx(|cx| {
            let mut ui = engine::testing::ui_only();
            let mut page = RotationPage::new(cx);
            let _ = page.view(&mut ui, cx); // loading
            std::thread::sleep(std::time::Duration::from_millis(100));
            let _ = page.view(&mut ui, cx); // nothing heard yet
            assert!(matches!(page.stats, Some(None)));

            let rows: Vec<ListenRow> = (1..=4)
                .map(|n| listen("2026-12-02T10:00:00Z", 200 * n, n))
                .chain([listen("2026-11-20T21:00:00Z", 60, 9)])
                .collect();
            let s = stats(&rows);
            page.chips = s.periods.iter().map(|p| period_chip(p.label, p.minutes())).collect();
            page.stats = Some(Some(s));
            let _ = page.view(&mut ui, cx);
            page.hour = Some(10);
            page.period = Some(PeriodId::All);
            let _ = page.view(&mut ui, cx);
            assert!(page.catalog.is_some());
        });
    }
}
