//! The sleep timer menu's words. The timer is audio's; nothing here keeps time.

use audio::{Command, PlayerDetail, SleepCommand, SleepState, clock_text};

use crate::AppCx;

pub const SLEEP_CHOICES: [(&str, SleepCommand); 5] = [
    ("15 minutes", SleepCommand::Minutes(15)),
    ("30 minutes", SleepCommand::Minutes(30)),
    ("45 minutes", SleepCommand::Minutes(45)),
    ("1 hour", SleepCommand::Minutes(60)),
    ("End of this song", SleepCommand::EndOfSong),
];

/// Starts choice `i`; the player turns the old timer off first, so a new time starts over.
pub fn pick_sleep(cx: &AppCx, i: usize) {
    if let Some((_, c)) = SLEEP_CHOICES.get(i) {
        cx.send(Command::Sleep(*c));
    }
}

/// "29:12" while a timed timer runs; `Off` shows nothing whatever the left time says.
fn left(d: &PlayerDetail) -> Option<String> {
    match d.sleep {
        SleepState::Minutes { .. } => d.sleep_left_ms.map(|ms| clock_text(ms as i64)),
        _ => None,
    }
}

pub fn sleep_say(d: &PlayerDetail) -> String {
    match (d.sleep, left(d)) {
        (SleepState::Off, _) => "Music fades out and stops. Play starts again from there.".into(),
        (SleepState::EndOfSong, _) => "Stops after this song. Pick a new time to start over.".into(),
        (_, Some(t)) => format!("Stops in {t}. Pick a new time to start over."),
        (_, None) => "Pick a new time to start over.".into(),
    }
}

/// "29:12 left", "after this song"
pub fn sleep_tag(d: &PlayerDetail) -> Option<String> {
    match d.sleep {
        SleepState::Off => None,
        SleepState::EndOfSong => Some("after this song".into()),
        SleepState::Minutes { .. } => left(d).map(|t| format!("{t} left")),
    }
}

/// "29:12 left", "Stops after this song"
pub fn corner_sleep_tag(d: &PlayerDetail) -> Option<String> {
    match d.sleep {
        SleepState::EndOfSong => Some("Stops after this song".into()),
        _ => sleep_tag(d),
    }
}

/// The row to mark as running.
pub fn running_choice(d: &PlayerDetail) -> Option<usize> {
    let now = match d.sleep {
        SleepState::Off => return None,
        SleepState::EndOfSong => SleepCommand::EndOfSong,
        SleepState::Minutes { minutes, .. } => SleepCommand::Minutes(minutes),
    };
    SLEEP_CHOICES.iter().position(|c| c.1 == now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    fn detail(sleep: SleepState, left: Option<u64>) -> PlayerDetail {
        PlayerDetail {
            sleep,
            sleep_left_ms: left,
            ..Default::default()
        }
    }
    fn minutes(m: u32) -> SleepState {
        SleepState::Minutes { minutes: m, ends_at: 0 }
    }

    #[test]
    fn choices() {
        assert_eq!(
            SLEEP_CHOICES.map(|c| c.0),
            ["15 minutes", "30 minutes", "45 minutes", "1 hour", "End of this song"]
        );
        assert_eq!(SLEEP_CHOICES[3].1, SleepCommand::Minutes(60));
        assert_eq!(SLEEP_CHOICES[4].1, SleepCommand::EndOfSong);
    }
    #[test]
    fn picking_sends_without_panicking() {
        // the fake player keeps no command log; the mapping is covered by `choices`
        testkit::with_fake_cx(|cx| {
            pick_sleep(cx, 1);
            pick_sleep(cx, 9);
        });
    }
    #[test]
    fn words_follow_the_player() {
        assert_eq!(
            sleep_say(&detail(SleepState::Off, None)),
            "Music fades out and stops. Play starts again from there."
        );
        assert_eq!(
            sleep_say(&detail(minutes(30), Some(1_752_000))),
            "Stops in 29:12. Pick a new time to start over."
        );
        assert_eq!(
            sleep_say(&detail(SleepState::EndOfSong, None)),
            "Stops after this song. Pick a new time to start over."
        );
        assert_eq!(sleep_tag(&detail(SleepState::Off, Some(5_000))), None);
    }
    #[test]
    fn tags() {
        assert_eq!(
            sleep_tag(&detail(minutes(30), Some(1_752_000))).as_deref(),
            Some("29:12 left")
        );
        assert_eq!(
            sleep_tag(&detail(SleepState::EndOfSong, None)).as_deref(),
            Some("after this song")
        );
        assert_eq!(
            corner_sleep_tag(&detail(SleepState::EndOfSong, None)).as_deref(),
            Some("Stops after this song")
        );
        assert_eq!(
            corner_sleep_tag(&detail(minutes(15), Some(60_000))).as_deref(),
            Some("1:00 left")
        );
    }
    #[test]
    fn running_one_is_marked() {
        assert_eq!(running_choice(&detail(minutes(45), Some(1))), Some(2));
        assert_eq!(running_choice(&detail(SleepState::EndOfSong, None)), Some(4));
        assert_eq!(running_choice(&detail(SleepState::Off, None)), None);
    }
}
