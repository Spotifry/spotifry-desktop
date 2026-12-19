use std::collections::{HashMap, HashSet};

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};
use model::{Song, SongId};

use crate::ListenRow;

/// A listen of at least this many seconds counts as a play.
const LISTEN_SEC: u32 = 30;
const TOP_SONGS: usize = 10;
const TOP_ARTISTS: usize = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodId {
    Week,
    Month,
    All,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TopSong {
    pub song: Song,
    pub seconds: u64,
    pub plays: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TopArtist {
    pub name: String,
    pub seconds: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Period {
    pub id: PeriodId,
    pub label: &'static str,
    pub seconds: u64,
    pub songs: u32,
    pub plays: u32,
    pub artist_count: u32,
    pub new_songs: u32,
    pub active_days: u32,
    pub hours: [u64; 24],
    pub hour_songs: [Option<Song>; 24],
    pub artists: Vec<TopArtist>,
    pub top_songs: Vec<TopSong>,
}

impl Period {
    pub fn minutes(&self) -> u32 {
        minutes_of(self.seconds)
    }

    /// The hour with the most seconds; the first one on a tie.
    pub fn peak_hour(&self) -> usize {
        let mut best = 0;
        for (h, s) in self.hours.iter().enumerate() {
            if *s > self.hours[best] {
                best = h;
            }
        }
        best
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListeningStats {
    pub periods: Vec<Period>,
    pub first_day: bool,
    pub first_date: Date,
    pub days: Vec<u64>,
    pub longest_run: u32,
    pub first: Option<Song>,
    pub first_at: String,
}

impl ListeningStats {
    pub fn days_played(&self) -> u32 {
        self.days.iter().filter(|s| **s > 0).count() as u32
    }

    pub fn opens_on(&self) -> PeriodId {
        self.periods
            .iter()
            .find(|p| p.seconds > 0)
            .map_or(PeriodId::All, |p| p.id)
    }
}

/// A little listening still reads as a minute, never as 0.
pub fn minutes_of(seconds: u64) -> u32 {
    if seconds == 0 {
        0
    } else {
        ((seconds as f64 / 60.0).round() as u32).max(1)
    }
}

pub fn week_start(today: Date) -> Date {
    let back = i64::from(today.weekday().to_monday_zero_offset());
    today.checked_sub(Span::new().days(back)).unwrap_or(today)
}

pub fn clean_artist(name: &str) -> String {
    name.strip_suffix(" - Topic").unwrap_or(name).trim().to_string()
}

pub fn hour_name(h: usize) -> String {
    format!(
        "{} {}",
        if h.is_multiple_of(12) { 12 } else { h % 12 },
        if h < 12 { "am" } else { "pm" }
    )
}

pub fn hour_kind(h: usize) -> &'static str {
    match h {
        5..=11 => "Morning",
        12..=17 => "Afternoon",
        18..=21 => "Evening",
        _ => "Night",
    }
}

/// "4 min", "6 h 12 min", "12 days, 16 hours".
pub fn long_duration(minutes: u32) -> String {
    let plural = |n: u32, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    if minutes < 60 {
        format!("{minutes} min")
    } else if minutes < 1440 {
        format!("{} h {} min", minutes / 60, minutes % 60)
    } else {
        format!(
            "{}, {}",
            plural(minutes / 1440, "day", "days"),
            plural(minutes % 1440 / 60, "hour", "hours")
        )
    }
}

/// Full at about two hours of listening, so a few minutes can't look like years.
pub fn sun_scale(minutes: u32) -> f32 {
    if minutes == 0 {
        0.0
    } else {
        (f64::from(minutes as f32 / 120.0).sqrt() * 0.82 + 0.18).min(1.0) as f32
    }
}

struct Line<'a> {
    row: &'a ListenRow,
    date: Date,
    hour: usize,
}

/// Groups by key keeping the order keys first appear in.
fn group<'a, K: std::hash::Hash + Eq + Clone>(
    lines: impl Iterator<Item = &'a Line<'a>>,
    key: impl Fn(&Line<'a>) -> K,
) -> Vec<(K, Vec<&'a Line<'a>>)> {
    let mut at: HashMap<K, usize> = HashMap::new();
    let mut out: Vec<(K, Vec<&Line>)> = Vec::new();
    for l in lines {
        let k = key(l);
        let i = *at.entry(k.clone()).or_insert_with(|| {
            out.push((k, Vec::new()));
            out.len() - 1
        });
        out[i].1.push(l);
    }
    out
}

fn secs<'a>(l: impl IntoIterator<Item = &'a &'a Line<'a>>) -> u64 {
    l.into_iter().map(|l| u64::from(l.row.seconds_heard)).sum()
}

/// None when the log is empty.
pub fn listening_stats(rows: &[ListenRow], now: i64, tz: &TimeZone) -> Option<ListeningStats> {
    let first_row = rows.iter().min_by_key(|r| r.started_at)?;
    let zoned = |ms: i64| {
        Timestamp::from_millisecond(ms)
            .unwrap_or(Timestamp::UNIX_EPOCH)
            .to_zoned(tz.clone())
    };
    let today = zoned(now).date();
    let week = week_start(today);
    let month = today.first_of_month();
    // listens can be dated ahead of today (clock set back, time zone moved west)
    let first_date = zoned(first_row.started_at).date().min(today);
    let lines: Vec<Line> = rows
        .iter()
        .map(|row| {
            let z = zoned(row.started_at);
            Line {
                row,
                date: z.date(),
                hour: z.hour() as usize,
            }
        })
        .collect();

    let mut first_heard: HashMap<&SongId, Date> = HashMap::new();
    for l in lines.iter().filter(|l| l.row.seconds_heard >= LISTEN_SEC) {
        let d = first_heard.entry(&l.row.song_id).or_insert(l.date);
        *d = (*d).min(l.date);
    }

    let period = |id: PeriodId, label: &'static str, from: Option<Date>| -> Period {
        let within: Vec<&Line> = lines.iter().filter(|l| from.is_none_or(|f| l.date >= f)).collect();
        let heard: Vec<&&Line> = within.iter().filter(|l| l.row.seconds_heard >= LISTEN_SEC).collect();
        let named = || within.iter().copied().filter(|l| l.row.song.is_some());
        let mut hours = [0u64; 24];
        for l in &within {
            hours[l.hour.min(23)] += u64::from(l.row.seconds_heard);
        }
        let hour_songs = std::array::from_fn(|h| {
            let in_hour = named().filter(|l| l.hour == h);
            let best =
                group(in_hour, |l| l.row.song_id.clone())
                    .into_iter()
                    .fold(None::<(u64, &Line)>, |best, (_, l)| {
                        let s = secs(&l);
                        if best.is_none_or(|(b, _)| s > b) {
                            Some((s, l[0]))
                        } else {
                            best
                        }
                    });
            best.and_then(|(_, l)| l.row.song.clone())
        });
        let artist_names: HashSet<String> = heard
            .iter()
            .filter_map(|l| l.row.song.as_ref().map(|s| clean_artist(&s.artist)))
            .filter(|a| !a.trim().is_empty())
            .collect();
        let mut artists: Vec<TopArtist> = group(
            named().filter(|l| !l.row.song.as_ref().is_some_and(|s| s.artist.trim().is_empty())),
            |l| clean_artist(l.row.song.as_ref().map(|s| s.artist.as_str()).unwrap_or_default()),
        )
        .into_iter()
        .map(|(name, l)| TopArtist {
            name,
            seconds: secs(&l),
        })
        .collect();
        artists.sort_by_key(|a| std::cmp::Reverse(a.seconds));
        artists.truncate(TOP_ARTISTS);
        let mut top_songs: Vec<TopSong> = group(named(), |l| l.row.song_id.clone())
            .into_iter()
            .filter_map(|(_, l)| {
                let song = l.last()?.row.song.clone()?;
                let plays = l.iter().filter(|l| l.row.seconds_heard >= LISTEN_SEC).count() as u32;
                Some(TopSong {
                    song,
                    seconds: secs(&l),
                    plays,
                })
            })
            .collect();
        top_songs.sort_by_key(|a| std::cmp::Reverse(a.seconds));
        top_songs.truncate(TOP_SONGS);
        Period {
            id,
            label,
            seconds: secs(&within),
            songs: heard
                .iter()
                .map(|l| l.row.song_id.clone())
                .collect::<HashSet<_>>()
                .len() as u32,
            plays: heard.len() as u32,
            artist_count: artist_names.len() as u32,
            new_songs: from.map_or(0, |f| first_heard.values().filter(|d| **d >= f).count() as u32),
            active_days: within.iter().map(|l| l.date).collect::<HashSet<_>>().len() as u32,
            hours,
            hour_songs,
            artists,
            top_songs,
        }
    };

    // a period holding all of the log would only repeat All time, and one holding the same as the week would repeat that
    let mut periods = Vec::new();
    if first_date < week {
        periods.push(period(PeriodId::Week, "This week", Some(week)));
    }
    if first_date < month {
        let m = period(PeriodId::Month, "This month", Some(month));
        if periods.first().map(|p: &Period| p.seconds) != Some(m.seconds) {
            periods.push(m);
        }
    }
    periods.push(period(
        PeriodId::All,
        if periods.is_empty() { "So far" } else { "All time" },
        None,
    ));

    let day_of = |d: Date| first_date.until(d).map_or(0, |s| i64::from(s.get_days()));
    let len = (day_of(today).max(0) + 1) as usize;
    let mut days = vec![0u64; len];
    for l in &lines {
        days[day_of(l.date).clamp(0, len as i64 - 1) as usize] += u64::from(l.row.seconds_heard);
    }
    let (mut run, mut longest) = (0u32, 0u32);
    for s in &days {
        run = if *s > 0 { run + 1 } else { 0 };
        longest = longest.max(run);
    }

    let at = zoned(first_row.started_at);
    let clock = format!("{:02}:{:02}", at.hour(), at.minute());
    let first_at = if first_date == today {
        format!("Today, {clock}")
    } else {
        format!(
            "{} {}, {clock}",
            first_date.day(),
            MONTHS[first_date.month() as usize - 1]
        )
    };
    Some(ListeningStats {
        periods,
        first_day: first_date == today,
        first_date,
        days,
        longest_run: longest,
        first: first_row.song.clone(),
        first_at,
    })
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
