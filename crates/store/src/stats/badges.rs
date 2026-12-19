use std::collections::{BTreeSet, HashMap, HashSet};

use jiff::Timestamp;
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use model::{Song, SongId};
use regex::Regex;

use super::{clean_artist, long_duration};
use crate::ListenRow;

const LISTEN_SEC: u32 = 30;
const DAY_MS: i64 = 24 * 3600 * 1000;

/// Stored by a backup restore: everything earned so far counts as seen, so a restore never fires a flood of shows.
pub const BADGES_SEEN_ALL: &str = "*";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    Common,
    Rare,
    Legendary,
}

impl Tier {
    pub fn label(self) -> &'static str {
        match self {
            Tier::Common => "Common",
            Tier::Rare => "Rare",
            Tier::Legendary => "Legendary",
        }
    }
}

/// Declared in display order; the derived order is the badge order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BadgeId {
    FirstNote,
    Week,
    Month,
    NightOwl,
    EarlyBird,
    Plays1000,
    OnRepeat,
    LongDay,
    Explorer,
    FreshEars,
    Collector,
    PlaylistMaker,
    LoyalFan,
    WeekendMood,
    Plays10000,
    HundredDays,
    WorldTour,
    HeavyRotation,
    Year,
    FirstOfYear,
    OneYear,
    Completionist,
    TurnOfDay,
    RightOnDay,
    AToZ,
    ThatOneSong,
    PatientEar,
    Comeback,
    LeapDay,
}

impl BadgeId {
    pub const ALL: [BadgeId; 29] = [
        BadgeId::FirstNote,
        BadgeId::Week,
        BadgeId::Month,
        BadgeId::NightOwl,
        BadgeId::EarlyBird,
        BadgeId::Plays1000,
        BadgeId::OnRepeat,
        BadgeId::LongDay,
        BadgeId::Explorer,
        BadgeId::FreshEars,
        BadgeId::Collector,
        BadgeId::PlaylistMaker,
        BadgeId::LoyalFan,
        BadgeId::WeekendMood,
        BadgeId::Plays10000,
        BadgeId::HundredDays,
        BadgeId::WorldTour,
        BadgeId::HeavyRotation,
        BadgeId::Year,
        BadgeId::FirstOfYear,
        BadgeId::OneYear,
        BadgeId::Completionist,
        BadgeId::TurnOfDay,
        BadgeId::RightOnDay,
        BadgeId::AToZ,
        BadgeId::ThatOneSong,
        BadgeId::PatientEar,
        BadgeId::Comeback,
        BadgeId::LeapDay,
    ];

    /// The badges from before tiers: earned ones are seen silently on the first run.
    fn is_original(self) -> bool {
        (self as usize) < 12
    }

    /// The enum name stored in `badges_seen`.
    pub fn name(self) -> &'static str {
        use BadgeId::*;
        match self {
            FirstNote => "FIRST_NOTE",
            Week => "WEEK",
            Month => "MONTH",
            NightOwl => "NIGHT_OWL",
            EarlyBird => "EARLY_BIRD",
            Plays1000 => "PLAYS_1000",
            OnRepeat => "ON_REPEAT",
            LongDay => "LONG_DAY",
            Explorer => "EXPLORER",
            FreshEars => "FRESH_EARS",
            Collector => "COLLECTOR",
            PlaylistMaker => "PLAYLIST_MAKER",
            LoyalFan => "LOYAL_FAN",
            WeekendMood => "WEEKEND_MOOD",
            Plays10000 => "PLAYS_10000",
            HundredDays => "HUNDRED_DAYS",
            WorldTour => "WORLD_TOUR",
            HeavyRotation => "HEAVY_ROTATION",
            Year => "YEAR",
            FirstOfYear => "FIRST_OF_YEAR",
            OneYear => "ONE_YEAR",
            Completionist => "COMPLETIONIST",
            TurnOfDay => "TURN_OF_DAY",
            RightOnDay => "RIGHT_ON_DAY",
            AToZ => "A_TO_Z",
            ThatOneSong => "THAT_ONE_SONG",
            PatientEar => "PATIENT_EAR",
            Comeback => "COMEBACK",
            LeapDay => "LEAP_DAY",
        }
    }

    /// The drawable's name after `badge_`.
    pub fn art(self) -> &'static str {
        use BadgeId::*;
        match self {
            FirstNote => "first_note",
            Week => "week_in_a_row",
            Month => "month_in_a_row",
            NightOwl => "night_owl",
            EarlyBird => "early_bird",
            Plays1000 => "1000_plays",
            OnRepeat => "on_repeat",
            LongDay => "long_day",
            Explorer => "explorer",
            FreshEars => "fresh_ears",
            Collector => "collector",
            PlaylistMaker => "playlist_maker",
            LoyalFan => "loyal_fan",
            WeekendMood => "weekend_mood",
            Plays10000 => "10000_plays",
            HundredDays => "hundred_days",
            WorldTour => "world_tour",
            HeavyRotation => "heavy_rotation",
            Year => "year_in_a_row",
            FirstOfYear => "first_of_the_year",
            OneYear => "one_year_together",
            Completionist => "completionist",
            TurnOfDay => "turn_of_the_day",
            RightOnDay => "right_on_the_day",
            AToZ => "a_to_z",
            ThatOneSong => "that_one_song",
            PatientEar => "patient_ear",
            Comeback => "comeback",
            LeapDay => "leap_day",
        }
    }

    pub fn title(self) -> &'static str {
        use BadgeId::*;
        match self {
            FirstNote => "First note",
            Week => "Week in a row",
            Month => "Month in a row",
            NightOwl => "Night owl",
            EarlyBird => "Early bird",
            Plays1000 => "1,000 plays",
            OnRepeat => "On repeat",
            LongDay => "Long day",
            Explorer => "Explorer",
            FreshEars => "Fresh ears",
            Collector => "Collector",
            PlaylistMaker => "Playlist maker",
            LoyalFan => "Loyal fan",
            WeekendMood => "Weekend mood",
            Plays10000 => "10,000 plays",
            HundredDays => "Hundred days",
            WorldTour => "World tour",
            HeavyRotation => "Heavy rotation",
            Year => "Year in a row",
            FirstOfYear => "First of the year",
            OneYear => "One year together",
            Completionist => "Completionist",
            TurnOfDay => "Turn of the day",
            RightOnDay => "Right on the day",
            AToZ => "A to Z",
            ThatOneSong => "That one song",
            PatientEar => "Patient ear",
            Comeback => "Comeback",
            LeapDay => "Leap day",
        }
    }

    pub fn how(self) -> &'static str {
        use BadgeId::*;
        match self {
            FirstNote => "Play your first song.",
            Week => "Play music 7 days in a row.",
            Month => "Play music 30 days in a row.",
            NightOwl => "Play 100 songs between 10 p.m. and 5 a.m.",
            EarlyBird => "Play 100 songs between 5 and 8 a.m.",
            Plays1000 => "Play 1,000 songs.",
            OnRepeat => "Play one song 50 times.",
            LongDay => "Listen for 8 hours in one day.",
            Explorer => "Hear 100 different artists.",
            FreshEars => "Hear 50 songs new to you in one month.",
            Collector => "Save 100 songs to your phone.",
            PlaylistMaker => "Make 5 playlists.",
            LoyalFan => "Play one artist 200 times.",
            WeekendMood => "Play music on 10 weekends.",
            Plays10000 => "Play 10,000 songs.",
            HundredDays => "Play music 100 days in a row.",
            WorldTour => "Hear 1,000 different artists.",
            HeavyRotation => "Play one song 200 times.",
            Year => "Play music 365 days in a row.",
            FirstOfYear => "Start a song in the first 5 minutes of 1 January.",
            OneYear => "Still listening a year after your first song.",
            Completionist => "Earn every other badge.",
            TurnOfDay => "A song playing as the clock passes midnight.",
            RightOnDay => "Play a song with today's weekday in its title.",
            AToZ => "Hear artists starting with every letter, A to Z.",
            ThatOneSong => "Play the same song 10 times in one day.",
            PatientEar => "Hear a song over 10 minutes to the end.",
            Comeback => "Play again after 30 days without music.",
            LeapDay => "Play music on 29 February.",
        }
    }

    /// Plays, days, artists..., or seconds for `LongDay`.
    pub fn goal(self) -> u32 {
        use BadgeId::*;
        match self {
            FirstNote => 1,
            Week => 7,
            Month => 30,
            NightOwl => 100,
            EarlyBird => 100,
            Plays1000 => 1000,
            OnRepeat => 50,
            LongDay => 28800,
            Explorer => 100,
            FreshEars => 50,
            Collector => 100,
            PlaylistMaker => 5,
            LoyalFan => 200,
            WeekendMood => 10,
            Plays10000 => 10000,
            HundredDays => 100,
            WorldTour => 1000,
            HeavyRotation => 200,
            Year => 365,
            FirstOfYear => 1,
            OneYear => 365,
            Completionist => 28,
            TurnOfDay => 1,
            RightOnDay => 1,
            AToZ => 26,
            ThatOneSong => 10,
            PatientEar => 1,
            Comeback => 1,
            LeapDay => 1,
        }
    }

    pub fn tier(self) -> Tier {
        use BadgeId::*;
        match self {
            FirstNote => Tier::Common,
            Week => Tier::Common,
            Month => Tier::Rare,
            NightOwl => Tier::Common,
            EarlyBird => Tier::Common,
            Plays1000 => Tier::Rare,
            OnRepeat => Tier::Common,
            LongDay => Tier::Common,
            Explorer => Tier::Common,
            FreshEars => Tier::Common,
            Collector => Tier::Common,
            PlaylistMaker => Tier::Common,
            LoyalFan => Tier::Common,
            WeekendMood => Tier::Common,
            Plays10000 => Tier::Rare,
            HundredDays => Tier::Rare,
            WorldTour => Tier::Rare,
            HeavyRotation => Tier::Rare,
            Year => Tier::Legendary,
            FirstOfYear => Tier::Legendary,
            OneYear => Tier::Legendary,
            Completionist => Tier::Legendary,
            TurnOfDay => Tier::Rare,
            RightOnDay => Tier::Rare,
            AToZ => Tier::Rare,
            ThatOneSong => Tier::Rare,
            PatientEar => Tier::Rare,
            Comeback => Tier::Rare,
            LeapDay => Tier::Legendary,
        }
    }

    /// A riddle makes the badge hidden.
    pub fn riddle(self) -> Option<&'static str> {
        use BadgeId::*;
        match self {
            TurnOfDay => Some("Be there when the day turns over."),
            RightOnDay => Some("Some songs know what day it is."),
            AToZ => Some("From A all the way to Z."),
            ThatOneSong => Some("Some days only one song makes sense."),
            PatientEar => Some("Patience, all the way through."),
            Comeback => Some("Every story has a comeback."),
            LeapDay => Some("Come back on a day that isn't always there."),
            _ => None,
        }
    }
}

/// `earned_at` is None until the goal is reached; `note` is the "Not yet" line under the bar; `song` is set for
/// First note and On repeat.
#[derive(Debug, Clone, PartialEq)]
pub struct Badge {
    pub id: BadgeId,
    pub earned_at: Option<i64>,
    pub progress: u32,
    pub note: String,
    pub song: Option<Song>,
}

fn num(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

fn epoch_day(d: Date) -> i64 {
    d.to_zoned(TimeZone::UTC)
        .map_or(0, |z| z.timestamp().as_second().div_euclid(86400))
}

fn weekday_word(w: Weekday) -> Regex {
    let name = match w {
        Weekday::Monday => "Monday",
        Weekday::Tuesday => "Tuesday",
        Weekday::Wednesday => "Wednesday",
        Weekday::Thursday => "Thursday",
        Weekday::Friday => "Friday",
        Weekday::Saturday => "Saturday",
        Weekday::Sunday => "Sunday",
    };
    Regex::new(&format!(r"(?i)\b{name}\b")).expect("weekday pattern")
}

/// Every badge in `BadgeId` order. Only plays of 30 seconds or more count, as in `listening_stats`.
pub fn badges(
    rows: &[ListenRow],
    saved_at: &[i64],
    playlists_created_at: &[i64],
    now: i64,
    tz: &TimeZone,
) -> Vec<Badge> {
    let mut plays: Vec<&ListenRow> = rows.iter().filter(|r| r.seconds_heard >= LISTEN_SEC).collect();
    plays.sort_by_key(|r| r.started_at);
    let local = |ms: i64| Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(tz.clone());
    let mut earned: HashMap<BadgeId, i64> = HashMap::new();
    let mut reach = |id: BadgeId, value: i64, at: i64| {
        if value >= i64::from(id.goal()) {
            earned.entry(id).or_insert(at);
        }
    };

    let (mut night, mut early) = (0i64, 0i64);
    let (mut run, mut longest) = (0i64, 0i64);
    let mut last_day: Option<Date> = None;
    let mut per_song: HashMap<&SongId, i64> = HashMap::new();
    let mut song_of: HashMap<&SongId, &Song> = HashMap::new();
    let (mut top, mut top_id) = (0i64, None::<&SongId>);
    let mut artists: HashSet<String> = HashSet::new();
    let mut day_seconds: HashMap<Date, i64> = HashMap::new();
    let mut best_day = 0i64;
    let mut new_by_month: HashMap<(i16, i8), i64> = HashMap::new();
    let this_month = {
        let t = local(now);
        (t.year(), t.month())
    };
    let mut per_artist: HashMap<String, i64> = HashMap::new();
    let mut top_artist = 0i64;
    let mut weekends: HashSet<(i16, i8)> = HashSet::new();
    let mut letters: HashSet<char> = HashSet::new();
    let mut per_day_song: HashMap<(Date, &SongId), i64> = HashMap::new();
    let mut best_day_song = 0i64;
    let first_at = plays.first().map(|r| r.started_at);
    let words: Vec<Regex> = [
        Weekday::Monday,
        Weekday::Tuesday,
        Weekday::Wednesday,
        Weekday::Thursday,
        Weekday::Friday,
        Weekday::Saturday,
        Weekday::Sunday,
    ]
    .into_iter()
    .map(weekday_word)
    .collect();

    for (i, r) in plays.iter().enumerate() {
        let at = r.started_at;
        let t = local(at);
        let day = t.date();
        let n = i as i64 + 1;
        reach(BadgeId::FirstNote, n, at);
        reach(BadgeId::Plays1000, n, at);
        if t.hour() >= 22 || t.hour() <= 4 {
            night += 1;
        }
        if (5..=7).contains(&t.hour()) {
            early += 1;
        }
        reach(BadgeId::NightOwl, night, at);
        reach(BadgeId::EarlyBird, early, at);

        if last_day != Some(day) {
            if let Some(prev) = last_day
                && epoch_day(day) - epoch_day(prev) >= 31
            {
                reach(BadgeId::Comeback, 1, at);
            }
            let yesterday = day.yesterday().ok();
            run = if last_day.is_some() && last_day == yesterday {
                run + 1
            } else {
                1
            };
            last_day = Some(day);
        }
        longest = longest.max(run);
        for id in [BadgeId::Week, BadgeId::Month, BadgeId::HundredDays, BadgeId::Year] {
            reach(id, longest, at);
        }
        reach(BadgeId::Plays10000, n, at);
        if matches!(t.weekday(), Weekday::Saturday | Weekday::Sunday) {
            let w = day.iso_week_date();
            weekends.insert((w.year(), w.week()));
        }
        reach(BadgeId::WeekendMood, weekends.len() as i64, at);
        if day.month() == 2 && day.day() == 29 {
            reach(BadgeId::LeapDay, 1, at);
        }
        if day.month() == 1 && day.day() == 1 && t.hour() == 0 && t.minute() < 5 {
            reach(BadgeId::FirstOfYear, 1, at);
        }
        if local(at + i64::from(r.seconds_heard) * 1000).date() > day {
            reach(BadgeId::TurnOfDay, 1, at);
        }
        if first_at.is_some_and(|f| at - f >= 365 * DAY_MS) {
            reach(BadgeId::OneYear, i64::from(BadgeId::OneYear.goal()), at);
        }
        let ds = per_day_song.entry((day, &r.song_id)).or_insert(0);
        *ds += 1;
        best_day_song = best_day_song.max(*ds);
        reach(BadgeId::ThatOneSong, best_day_song, at);
        if let Some(song) = &r.song {
            if words[t.weekday().to_monday_zero_offset() as usize].is_match(&song.title) {
                reach(BadgeId::RightOnDay, 1, at);
            }
            if song.duration_sec >= 600 && r.seconds_heard + 5 >= song.duration_sec {
                reach(BadgeId::PatientEar, 1, at);
            }
        }

        let c = per_song.entry(&r.song_id).or_insert(0);
        *c += 1;
        let c = *c;
        if let Some(song) = &r.song {
            song_of.insert(&r.song_id, song);
        }
        if c == 1 {
            let m = new_by_month.entry((t.year(), t.month())).or_insert(0);
            *m += 1;
            reach(BadgeId::FreshEars, *m, at);
        }
        if c > top {
            top = c;
            top_id = Some(&r.song_id);
        }
        reach(BadgeId::OnRepeat, top, at);
        reach(BadgeId::HeavyRotation, top, at);

        if let Some(a) = r
            .song
            .as_ref()
            .map(|s| clean_artist(&s.artist))
            .filter(|a| !a.trim().is_empty())
        {
            let c = per_artist.entry(a.clone()).or_insert(0);
            *c += 1;
            top_artist = top_artist.max(*c);
            if let Some(l) = a
                .chars()
                .next()
                .map(|c| c.to_ascii_uppercase())
                .filter(char::is_ascii_uppercase)
            {
                letters.insert(l);
            }
            artists.insert(a);
        }
        reach(BadgeId::Explorer, artists.len() as i64, at);
        reach(BadgeId::WorldTour, artists.len() as i64, at);
        reach(BadgeId::LoyalFan, top_artist, at);
        reach(BadgeId::AToZ, letters.len() as i64, at);

        let s = day_seconds.entry(day).or_insert(0);
        *s += i64::from(r.seconds_heard);
        best_day = best_day.max(*s);
        reach(BadgeId::LongDay, best_day, at);
    }
    let nth = |list: &[i64], id: BadgeId| {
        let mut v = list.to_vec();
        v.sort_unstable();
        v.get(id.goal() as usize - 1).copied()
    };
    if let Some(t) = nth(saved_at, BadgeId::Collector) {
        earned.insert(BadgeId::Collector, t);
    }
    if let Some(t) = nth(playlists_created_at, BadgeId::PlaylistMaker) {
        earned.insert(BadgeId::PlaylistMaker, t);
    }
    let others_earned = BadgeId::ALL
        .iter()
        .filter(|i| **i != BadgeId::Completionist && earned.contains_key(i))
        .count();
    if others_earned == BadgeId::ALL.len() - 1 {
        let latest = BadgeId::ALL
            .iter()
            .filter(|i| **i != BadgeId::Completionist)
            .map(|i| earned[i])
            .max();
        if let Some(t) = latest {
            earned.insert(BadgeId::Completionist, t);
        }
    }
    let today = local(now).date();

    let value = |id: BadgeId| -> i64 {
        use BadgeId::*;
        match id {
            FirstNote | Plays1000 | Plays10000 => plays.len() as i64,
            Week | Month | HundredDays | Year => longest,
            HeavyRotation | OnRepeat => top,
            WorldTour | Explorer => artists.len() as i64,
            LoyalFan => top_artist,
            WeekendMood => weekends.len() as i64,
            AToZ => letters.len() as i64,
            ThatOneSong => best_day_song,
            OneYear => first_at.map_or(0, |f| ((now - f) / DAY_MS).max(0)),
            Completionist => others_earned as i64,
            FirstOfYear | TurnOfDay | RightOnDay | PatientEar | Comeback | LeapDay => {
                i64::from(earned.contains_key(&id))
            }
            NightOwl => night,
            EarlyBird => early,
            LongDay => best_day,
            FreshEars => new_by_month.get(&this_month).copied().unwrap_or(0),
            Collector => saved_at.len() as i64,
            PlaylistMaker => playlists_created_at.len() as i64,
        }
    };
    BadgeId::ALL
        .iter()
        .map(|&id| {
            let v = value(id);
            let note = if let Some(riddle) = id.riddle() {
                riddle.to_string()
            } else {
                use BadgeId::*;
                match id {
                    FirstOfYear => {
                        let next = Date::constant(today.year() + 1, 1, 1);
                        let d = epoch_day(next) - epoch_day(today);
                        format!(
                            "Next chance 1 Jan, {}",
                            if d == 1 {
                                "tomorrow".to_string()
                            } else {
                                format!("in {d} days")
                            }
                        )
                    }
                    Week | Month | HundredDays | Year | OneYear => format!("{v} of {} days", id.goal()),
                    LongDay => format!("best {}", long_duration((v / 60) as u32)),
                    FreshEars => format!("{v} this month"),
                    _ => format!("{} of {}", num(v), num(i64::from(id.goal()))),
                }
            };
            let song = match id {
                BadgeId::FirstNote => plays.first().and_then(|r| r.song.clone()),
                BadgeId::OnRepeat => top_id.and_then(|t| song_of.get(t)).map(|s| (*s).clone()),
                _ => None,
            };
            Badge {
                id,
                earned_at: earned.get(&id).copied(),
                progress: v.clamp(0, i64::from(id.goal())) as u32,
                note,
                song,
            }
        })
        .collect()
}

/// `shows` get one full show each, `summary` one "N new badges" show; store `seen` before showing anything.
#[derive(Debug, Clone, PartialEq)]
pub struct BadgeNews {
    pub shows: Vec<BadgeId>,
    pub summary: Vec<BadgeId>,
    pub seen: BTreeSet<String>,
}

fn names(ids: &[BadgeId]) -> BTreeSet<String> {
    ids.iter().map(|i| i.name().to_string()).collect()
}

/// Which of `earned` are news against `stored`, the comma-joined ids already seen (None: never stored).
pub fn badge_news(earned: &[BadgeId], stored: Option<&str>) -> BadgeNews {
    let before: BTreeSet<String> = stored
        .unwrap_or("")
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .collect();
    let mut seen = before.clone();
    seen.remove(BADGES_SEEN_ALL);
    seen.extend(names(earned));
    let mut fresh: Vec<BadgeId> = earned.iter().copied().filter(|i| !before.contains(i.name())).collect();
    fresh.sort_by(|a, b| b.tier().cmp(&a.tier()).then(a.cmp(b)));
    let none = |seen| BadgeNews {
        shows: vec![],
        summary: vec![],
        seen,
    };
    if stored.is_none() {
        fresh.retain(|i| !i.is_original());
        if fresh.len() == 1 {
            BadgeNews {
                shows: fresh,
                summary: vec![],
                seen,
            }
        } else {
            BadgeNews {
                shows: vec![],
                summary: fresh,
                seen,
            }
        }
    } else if before.contains(BADGES_SEEN_ALL) {
        none(seen)
    } else {
        BadgeNews {
            shows: fresh,
            summary: vec![],
            seen,
        }
    }
}

/// One show waiting: its `ids`, and the "seen" ids to add the moment it starts.
#[derive(Debug, Clone, PartialEq)]
pub struct BadgeShowItem {
    pub ids: Vec<BadgeId>,
    pub seen_at_start: BTreeSet<String>,
}

impl BadgeNews {
    /// Splits this into what to store now and the shows to queue. A badge waiting for its show is stored only when
    /// its show starts, so a show lost before it plays comes back next time. Ids already `waiting` are not queued
    /// twice. The first value is None when nothing should be stored yet.
    pub fn plan(&self, stored: Option<&str>, waiting: &HashSet<BadgeId>) -> (Option<String>, Vec<BadgeShowItem>) {
        let pending: BTreeSet<String> = self
            .shows
            .iter()
            .chain(&self.summary)
            .map(|i| i.name().to_string())
            .collect();
        let now = if stored.is_none() && !pending.is_empty() {
            None
        } else {
            Some(self.seen.difference(&pending).cloned().collect::<Vec<_>>().join(","))
        };
        let item = |ids: &[BadgeId]| {
            let own = names(ids);
            let held_back: BTreeSet<String> = pending.difference(&own).cloned().collect();
            BadgeShowItem {
                ids: ids.to_vec(),
                seen_at_start: self.seen.difference(&held_back).cloned().collect(),
            }
        };
        let mut items: Vec<BadgeShowItem> = self
            .shows
            .iter()
            .filter(|i| !waiting.contains(i))
            .map(|i| item(&[*i]))
            .collect();
        if !self.summary.is_empty() && !self.summary.iter().any(|i| waiting.contains(i)) {
            items.push(item(&self.summary));
        }
        (now, items)
    }
}

/// `stored` with `ids` added, as stored.
pub fn seen_with(stored: Option<&str>, ids: &BTreeSet<String>) -> String {
    let all: BTreeSet<&str> = stored
        .unwrap_or("")
        .split(',')
        .chain(ids.iter().map(String::as_str))
        .filter(|s| !s.trim().is_empty() && *s != BADGES_SEEN_ALL)
        .collect();
    all.into_iter().collect::<Vec<_>>().join(",")
}
