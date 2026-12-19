//! Picks the best lyrics for a song from every source the listener left on.

use super::{
    BETTER_LYRICS, DEEZER, KUGOU, LASTWAVE, LRC_RED, LRCLIB, Lyrics, NETEASE, PORTATO, Providers, SIMPMUSIC, UNISON,
    YOUTUBE_MUSIC, changed_tempo, without_tempo,
};
use crate::text::{artist_for_lyrics, artist_in_title, nearly_same_title, title_for_lyrics, words};
use crate::{Catalog, LyricsLookup, Result, SearchType, Song, SourceSettings};
use futures_util::future::join_all;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

/// Where lyrics come from; a trait so tests can set each source's answer.
#[async_trait::async_trait]
pub trait LyricsProviders: Send + Sync {
    /// One source other than LRCLIB. Any failure is a miss.
    async fn ask(&self, source: &str, song: &Song) -> Option<Lyrics>;
    /// An error means LRCLIB could not be asked (offline, busy).
    async fn lrclib(&self, song: &Song) -> Result<Option<Lyrics>>;
}

#[async_trait::async_trait]
impl LyricsProviders for Providers {
    async fn ask(&self, source: &str, song: &Song) -> Option<Lyrics> {
        match source {
            YOUTUBE_MUSIC => self.youtube_music(song).await,
            KUGOU => self.kugou(song).await,
            BETTER_LYRICS => self.better_lyrics(song).await,
            LRC_RED => self.lrc_red(song).await,
            PORTATO => self.qq(song).await,
            SIMPMUSIC => self.simp_music(song).await,
            NETEASE => self.netease(song).await,
            DEEZER => self.deezer(song).await,
            LASTWAVE => self.lastwave(song).await,
            UNISON => self.unison(song).await,
            _ => None,
        }
    }

    async fn lrclib(&self, song: &Song) -> Result<Option<Lyrics>> {
        Providers::lrclib(self, song).await
    }
}

pub struct LyricsService {
    providers: Arc<dyn LyricsProviders>,
    catalog: Arc<dyn Catalog>,
    settings: watch::Receiver<SourceSettings>,
    // shortcut: kept for this run of the app only; a disk copy would make lyrics work offline
    known: Mutex<HashMap<String, Option<Lyrics>>>,
    by_source: Mutex<HashMap<String, Option<Lyrics>>>,
}

/// The names to look the song up by: the channel's first, then the artist written in the title, if any.
fn namings(song: &Song) -> Vec<Song> {
    let named = Song {
        title: title_for_lyrics(&song.title, &song.artist),
        artist: artist_for_lyrics(&song.artist),
        ..song.clone()
    };
    let in_title = artist_in_title(&song.title, &song.artist).map(|(title, artist)| Song {
        title,
        artist,
        ..song.clone()
    });
    std::iter::once(named).chain(in_title).collect()
}

impl LyricsService {
    pub fn new(
        providers: Arc<dyn LyricsProviders>,
        catalog: Arc<dyn Catalog>,
        settings: watch::Receiver<SourceSettings>,
    ) -> Self {
        LyricsService {
            providers,
            catalog,
            settings,
            known: Mutex::default(),
            by_source: Mutex::default(),
        }
    }

    fn order(&self) -> Vec<&'static str> {
        super::lyrics_order(&self.settings.borrow().lyrics_order)
    }

    fn off(&self) -> HashSet<String> {
        self.settings.borrow().lyrics_off.clone()
    }

    /// The original of a slowed or sped-up upload, found in the Songs search: same title, an artist in common, not
    /// itself another tempo.
    async fn original_of(&self, song: &Song) -> Option<Song> {
        let n = namings(song).pop()?;
        let title = without_tempo(&n.title);
        if title.is_empty() {
            return None;
        }
        let ours = words(&n.artist);
        let found = self
            .catalog
            .search(&format!("{} {title}", n.artist), SearchType::Songs)
            .await
            .ok()?;
        found.into_iter().map(|t| t.song).find(|r| {
            r.id != song.id
                && !changed_tempo(r)
                && nearly_same_title(&title_for_lyrics(&r.title, &r.artist), &title)
                && words(&r.artist).iter().any(|w| ours.contains(w))
        })
    }

    /// Every source but LRCLIB asked together; the first timed answer in the listener's order, else the first.
    async fn ask_sources(&self, song: &Song, skip: &HashSet<String>) -> Option<Lyrics> {
        let asked = self
            .order()
            .into_iter()
            .filter(|s| *s != LRCLIB && !skip.contains(*s))
            .map(|s| self.providers.ask(s, song));
        let answers: Vec<Lyrics> = join_all(asked).await.into_iter().flatten().collect();
        let at = answers
            .iter()
            .position(|a| matches!(a, Lyrics::Timed { .. }))
            .unwrap_or(0);
        answers.into_iter().nth(at)
    }

    /// Each naming in turn until one has lyrics: the sources together, then LRCLIB when they have nothing timed. A
    /// slowed or sped-up upload gets its original's words, untimed, since the timing would not line up.
    async fn look_up(&self, song: &Song, skip: &HashSet<String>) -> Result<Option<Lyrics>> {
        let (song, tempo) = if changed_tempo(song) {
            match self.original_of(song).await {
                Some(o) => (o, true),
                None => return Ok(None),
            }
        } else {
            (song.clone(), false)
        };
        let mut untimed: Option<Lyrics> = None;
        let mut found = None;
        for (i, named) in namings(&song).iter().enumerate() {
            // YouTube Music is asked by the video id, which the second naming doesn't change
            let mut skipped = skip.clone();
            if i > 0 {
                skipped.insert(YOUTUBE_MUSIC.into());
            }
            let sourced = self.ask_sources(named, &skipped).await;
            if matches!(sourced, Some(Lyrics::Timed { .. })) {
                found = sourced;
                break;
            }
            untimed = untimed.or(sourced);
            let lrc = if skip.contains(LRCLIB) {
                None
            } else {
                match self.providers.lrclib(named).await {
                    Ok(l) => l,
                    Err(e) if untimed.is_none() => return Err(e),
                    Err(_) => None,
                }
            };
            if matches!(lrc, Some(Lyrics::Timed { .. })) {
                found = lrc;
                break;
            }
            untimed = untimed.or(lrc);
            if untimed.is_some() {
                break;
            }
        }
        let found = found.or(untimed);
        Ok(if tempo { found.map(Lyrics::untimed) } else { found })
    }

    /// What one source has for the song, tried under each naming.
    async fn one_source(&self, song: &Song, source: &str) -> Result<Option<Lyrics>> {
        for named in namings(song) {
            let l = if source == LRCLIB {
                self.providers.lrclib(&named).await?
            } else {
                self.providers.ask(source, &named).await
            };
            if l.is_some() {
                return Ok(l);
            }
        }
        Ok(None)
    }
}

#[async_trait::async_trait]
impl LyricsLookup for LyricsService {
    /// `pick` is the source the listener chose for this song: used when it has lyrics, else the best one is.
    async fn get(&self, song: &Song, pick: Option<&str>) -> Result<Option<Lyrics>> {
        let skip = self.off();
        if let Some(p) = pick.filter(|p| !skip.contains(*p))
            && let Some(l) = self.from_source(song, p).await
        {
            return Ok(Some(l));
        }
        let mut off: Vec<&String> = skip.iter().collect();
        off.sort();
        let key = format!("{}{off:?}{:?}", song.id.0, self.order());
        if let Some(l) = self.known.lock().unwrap().get(&key) {
            return Ok(l.clone());
        }
        let found = self.look_up(song, &skip).await?.map(Lyrics::cleaned);
        self.known.lock().unwrap().insert(key, found.clone());
        Ok(found)
    }

    /// Kept for this run of the app. Feeds the lyrics source sheet and a source the listener picked.
    async fn from_source(&self, song: &Song, source: &str) -> Option<Lyrics> {
        let key = format!("{}/{source}", song.id.0);
        if let Some(l) = self.by_source.lock().unwrap().get(&key) {
            return l.clone();
        }
        let found = if changed_tempo(song) {
            let original = self.original_of(song).await?;
            self.one_source(&original, source).await.ok()?.map(Lyrics::untimed)
        } else {
            self.one_source(song, source).await.ok()?
        }
        .map(Lyrics::cleaned);
        self.by_source.lock().unwrap().insert(key, found.clone());
        found
    }

    fn enabled_sources(&self) -> Vec<&'static str> {
        let off = self.off();
        self.order().into_iter().filter(|s| !off.contains(*s)).collect()
    }
}
