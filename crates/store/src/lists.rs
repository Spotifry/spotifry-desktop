use crate::PrefsFile;
use model::{PlaylistId, Song};

/// How a playlist's songs are listed and played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistOrder {
    Custom,
    Recent,
    Title,
    Artist,
}

impl PlaylistOrder {
    pub fn label(self) -> &'static str {
        match self {
            PlaylistOrder::Custom => "Your order",
            PlaylistOrder::Recent => "Recently added",
            PlaylistOrder::Title => "Song name A–Z",
            PlaylistOrder::Artist => "Artist A–Z",
        }
    }

    fn name(self) -> &'static str {
        match self {
            PlaylistOrder::Custom => "CUSTOM",
            PlaylistOrder::Recent => "RECENT",
            PlaylistOrder::Title => "TITLE",
            PlaylistOrder::Artist => "ARTIST",
        }
    }

    /// Custom and Recent keep the input order (it already comes from the database that way).
    pub fn arrange(self, mut songs: Vec<Song>) -> Vec<Song> {
        match self {
            PlaylistOrder::Custom | PlaylistOrder::Recent => {}
            PlaylistOrder::Title => songs.sort_by_cached_key(|s| s.title.to_lowercase()),
            PlaylistOrder::Artist => songs.sort_by_cached_key(|s| (s.artist.to_lowercase(), s.title.to_lowercase())),
        }
        songs
    }
}

/// The song's name or artist contains every word typed, in any case.
pub fn song_matches(s: &Song, query: &str) -> bool {
    let (title, artist) = (s.title.to_lowercase(), s.artist.to_lowercase());
    query
        .split_whitespace()
        .map(str::to_lowercase)
        .all(|w| title.contains(&w) || artist.contains(&w))
}

/// The order picked for each playlist.
#[derive(Clone)]
pub struct PlaylistOrders(PrefsFile);

impl PlaylistOrders {
    pub fn new(p: PrefsFile) -> PlaylistOrders {
        PlaylistOrders(p)
    }

    pub fn key(id: PlaylistId) -> String {
        format!("playlist_order_{}", id.0)
    }

    pub fn get(&self, id: PlaylistId) -> PlaylistOrder {
        match self.0.get_string(&Self::key(id)).as_deref() {
            Some("RECENT") => PlaylistOrder::Recent,
            Some("TITLE") => PlaylistOrder::Title,
            Some("ARTIST") => PlaylistOrder::Artist,
            _ => PlaylistOrder::Custom,
        }
    }

    pub fn set(&self, id: PlaylistId, o: PlaylistOrder) {
        let _ = self.0.edit().put_string(&Self::key(id), Some(o.name())).commit();
    }
}

/// The favourite stations as JSON text, newest first. The station JSON itself is read and written elsewhere.
#[derive(Clone)]
pub struct RadioFavourites(PrefsFile);

impl RadioFavourites {
    pub fn new(p: PrefsFile) -> RadioFavourites {
        RadioFavourites(p)
    }

    pub fn raw(&self) -> Option<String> {
        self.0.get_string("radio_favourites")
    }

    /// The one way to edit the list: a copy read earlier would undo what a sync wrote since.
    pub fn change(&self, change: impl FnOnce(&mut Vec<serde_json::Value>)) {
        self.0.change_list("radio_favourites", change);
    }

    pub fn set_raw(&self, json: &str) {
        let _ = self.0.edit().put_string("radio_favourites", Some(json)).commit();
    }
}

/// The station played last, as JSON text.
#[derive(Clone)]
pub struct LastStation(PrefsFile);

impl LastStation {
    pub fn new(p: PrefsFile) -> LastStation {
        LastStation(p)
    }

    pub fn raw(&self) -> Option<String> {
        self.0.get_string("radio_last")
    }

    /// `None` removes it.
    pub fn set_raw(&self, json: Option<&str>) {
        let _ = self.0.edit().put_string("radio_last", json).commit();
    }
}

const MAX_SEARCHES: usize = 10;

/// The last 10 searches, newest first.
#[derive(Clone)]
pub struct RecentSearches(PrefsFile);

impl RecentSearches {
    pub fn new(p: PrefsFile) -> RecentSearches {
        RecentSearches(p)
    }

    pub fn list(&self) -> Vec<String> {
        let s = self.0.get_string("recent_searches").unwrap_or_default();
        s.split('\n').filter(|l| !l.is_empty()).map(String::from).collect()
    }

    pub fn add(&self, q: &str) {
        let q = q.trim();
        if !q.chars().any(char::is_alphanumeric) {
            return;
        }
        let mut l = vec![q.to_string()];
        l.extend(self.list().into_iter().filter(|x| x.to_lowercase() != q.to_lowercase()));
        l.truncate(MAX_SEARCHES);
        self.save(&l);
    }

    pub fn remove(&self, q: &str) {
        let mut l = self.list();
        if let Some(i) = l.iter().position(|x| x == q) {
            l.remove(i);
            self.save(&l);
        }
    }

    pub fn clear(&self) {
        self.save(&[]);
    }

    fn save(&self, l: &[String]) {
        let _ = self
            .0
            .edit()
            .put_string("recent_searches", Some(&l.join("\n")))
            .commit();
    }
}
