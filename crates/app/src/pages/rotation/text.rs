//! The words and numbers on Your rotation.

use crate::pages::kit::count;
use store::{hour_kind, hour_name, long_duration};

pub fn listener_title(seconds: u64, first_day: bool, peak: usize) -> String {
    if seconds == 0 {
        "Still warm".into()
    } else if first_day {
        "First spark".into()
    } else {
        format!("{} listener", hour_kind(peak))
    }
}

pub fn listener_line(seconds: u64, minutes: u32, label: &str, first_day: bool, peak: usize) -> String {
    if seconds == 0 {
        format!("Nothing yet {}. Play something.", label.to_lowercase())
    } else if first_day {
        format!(
            "{minutes} {} in. This grows as you listen.",
            if minutes == 1 { "minute" } else { "minutes" }
        )
    } else {
        format!(
            "{} of music. Most of it around {}",
            long_duration(minutes),
            hour_name(peak)
        )
    }
}

pub fn sun_label(h: usize) -> String {
    if h == 12 { "noon".into() } else { hour_name(h) }
}

pub fn period_chip(label: &str, minutes: u32) -> String {
    format!("{label} · {} min", count(minutes.into()))
}

/// Number and word pairs; artists are left out when there are none.
pub fn tally(plays: u32, songs: u32, artists: u32, days: u32) -> Vec<(String, &'static str)> {
    let item = |n: u32, one, many| (count(n.into()), if n == 1 { one } else { many });
    let mut v = vec![item(plays, "play", "plays"), item(songs, "song", "songs")];
    if artists > 0 {
        v.push(item(artists, "artist", "artists"));
    }
    v.push(item(days, "day", "days"));
    v
}

/// The words after the accent-coloured number.
pub fn new_songs_rest(n: u32) -> &'static str {
    if n == 1 {
        " song new to you"
    } else {
        " songs new to you"
    }
}

pub fn number_one_line(artist: &str, plays: u32, minutes: u32) -> String {
    format!("{artist} · {plays} plays · {}", long_duration(minutes))
}

pub fn artist_size(seconds: u64, first: u64) -> f32 {
    16.0 + 18.0 * (seconds as f32 / first.max(1) as f32).powf(1.1)
}

pub fn artist_time(minutes: u32) -> String {
    if minutes >= 600 {
        format!("{} hours", minutes / 60)
    } else {
        format!("{} min", count(minutes.into()))
    }
}

pub fn run_line(days: u32) -> String {
    format!(
        "{days} {} in a row, your longest.",
        if days == 1 { "day" } else { "days" }
    )
}

pub fn played_line(played: u32, of: u32) -> String {
    format!("You've played on {played} of {of} days.")
}

pub fn still_going(days: u32, songs: u32) -> String {
    format!("{days} days. {} songs. Still going.", count(songs.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: &str, w: &'static str) -> (String, &'static str) {
        (n.into(), w)
    }

    #[test]
    fn titles() {
        assert_eq!(listener_title(0, false, 22), "Still warm");
        assert_eq!(listener_title(60, true, 22), "First spark");
        assert_eq!(listener_title(60, false, 22), "Night listener");
        assert_eq!(listener_title(60, false, 9), "Morning listener");
    }
    #[test]
    fn lines() {
        assert_eq!(
            listener_line(0, 0, "This week", false, 0),
            "Nothing yet this week. Play something."
        );
        assert_eq!(
            listener_line(60, 1, "This week", true, 0),
            "1 minute in. This grows as you listen."
        );
        assert_eq!(
            listener_line(24_720, 412, "This week", false, 22),
            "6 h 52 min of music. Most of it around 10 pm"
        );
    }
    #[test]
    fn sun_labels() {
        assert_eq!(sun_label(0), "12 am");
        assert_eq!(sun_label(6), "6 am");
        assert_eq!(sun_label(12), "noon");
        assert_eq!(sun_label(18), "6 pm");
    }
    #[test]
    fn chips() {
        assert_eq!(period_chip("This month", 1820), "This month · 1,820 min");
    }
    #[test]
    fn tallies() {
        assert_eq!(
            tally(138, 96, 41, 6),
            vec![s("138", "plays"), s("96", "songs"), s("41", "artists"), s("6", "days")]
        );
        assert_eq!(tally(1, 1, 0, 1), vec![s("1", "play"), s("1", "song"), s("1", "day")]);
    }
    #[test]
    fn new_songs() {
        assert_eq!(new_songs_rest(23), " songs new to you");
        assert_eq!(new_songs_rest(1), " song new to you");
    }
    #[test]
    fn number_one_line_text() {
        assert_eq!(number_one_line("SZA", 24, 110), "SZA · 24 plays · 1 h 50 min");
    }
    #[test]
    fn artists() {
        assert!((artist_size(100, 100) - 34.0).abs() < 1e-3);
        assert!((artist_size(50, 100) - (16.0 + 18.0 * 0.5f32.powf(1.1))).abs() < 1e-3);
        assert_eq!(artist_time(840), "14 hours");
        assert_eq!(artist_time(45), "45 min");
    }
    #[test]
    fn runs() {
        assert_eq!(run_line(12), "12 days in a row, your longest.");
        assert_eq!(run_line(1), "1 day in a row, your longest.");
        assert_eq!(played_line(84, 108), "You've played on 84 of 108 days.");
        assert_eq!(still_going(108, 1204), "108 days. 1,204 songs. Still going.");
    }
}
