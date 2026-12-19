use super::{MusicBrainz, YearResult};
use model::Song;
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const RETRY_AFTER_MS: i64 = 21 * 24 * 60 * 60 * 1000;
const FIRST_WAIT: Duration = Duration::from_secs(60);
const LONGEST_WAIT: Duration = Duration::from_secs(30 * 60);
/// MusicBrainz allows about one request a second.
const PAUSE: Duration = Duration::from_secs(1);

#[async_trait::async_trait]
pub trait YearBook: Send + Sync {
    async fn play_counts(&self) -> HashMap<String, u32>;
    /// (song id, year, checked_at in ms)
    async fn known_years(&self) -> Vec<(String, Option<u16>, i64)>;
    async fn song(&self, id: &str) -> Option<Song>;
    async fn put_year(&self, id: &str, year: Option<u16>, checked_at: i64);
}

/// Played songs without a year, most played first. A song that found nothing is asked again after three weeks.
pub fn next_to_look_up(
    plays: &HashMap<String, u32>,
    known: &[(String, Option<u16>, i64)],
    now: i64,
    limit: usize,
) -> Vec<String> {
    let done: std::collections::HashSet<&str> = known
        .iter()
        .filter(|(_, year, at)| year.is_some() || now - at <= RETRY_AFTER_MS)
        .map(|(id, _, _)| id.as_str())
        .collect();
    let mut todo: Vec<(&String, u32)> = plays
        .iter()
        .filter(|(id, n)| **n > 0 && !done.contains(id.as_str()))
        .map(|(id, n)| (id, *n))
        .collect();
    // ties by id so the order does not change between runs
    todo.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    todo.into_iter().take(limit).map(|(id, _)| id.clone()).collect()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// One request per song, `pause` after each. False when it asked to wait: nothing is stored then.
pub async fn look_up_years(songs: &[Song], mb: &MusicBrainz, book: &dyn YearBook, pause: Duration) -> bool {
    for s in songs {
        match mb.year_of(&s.title, &s.artist).await {
            YearResult::Found(y) => book.put_year(&s.id.0, Some(y), now_ms()).await,
            YearResult::NotFound => book.put_year(&s.id.0, None, now_ms()).await,
            YearResult::TryLater => return false,
        }
        tokio::time::sleep(pause).await;
    }
    true
}

/// Release years for played songs, most played first, one a second. Ends when `enabled()` turns false or every played song
/// has been asked. Offline or turned away, it waits 60 s, then twice as long each time, up to 30 min.
pub async fn year_loop(mb: &MusicBrainz, book: &dyn YearBook, enabled: &(dyn Fn() -> bool + Sync)) {
    let mut wait = FIRST_WAIT;
    while enabled() {
        let ids = next_to_look_up(&book.play_counts().await, &book.known_years().await, now_ms(), 50);
        let mut songs = Vec::new();
        for id in &ids {
            songs.extend(book.song(id).await);
        }
        // a played song with no row would be picked again for ever
        if songs.is_empty() {
            break;
        }
        if look_up_years(&songs, mb, book, PAUSE).await {
            wait = FIRST_WAIT;
        } else {
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(LONGEST_WAIT);
        }
    }
}
