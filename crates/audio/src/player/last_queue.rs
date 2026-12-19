//! `last_queue.json`: what was playing, so the app picks up where it left off. Same shape the Kotlin app wrote.

use model::{QueueSong, Song, SongId};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub struct LastQueue {
    pub songs: Vec<QueueSong>,
    pub index: usize,
    pub position_ms: u64,
    pub shuffle: bool,
    /// See `repeat_number`.
    pub repeat_mode: i32,
    pub from: Option<String>,
}

impl LastQueue {
    pub fn encode(&self) -> String {
        let songs: Vec<Value> = self
            .songs
            .iter()
            .map(|q| {
                json!({
                    "id": q.song.id.0,
                    "title": q.song.title,
                    "artist": q.song.artist,
                    "durationSec": q.song.duration_sec,
                    "thumbnailUrl": q.song.thumbnail_url,
                    "localThumbPath": q.song.thumb_path,
                    "streamUrl": q.stream_url,
                })
            })
            .collect();
        json!({
            "index": self.index,
            "positionMs": self.position_ms,
            "shuffle": self.shuffle,
            "repeatMode": self.repeat_mode,
            "from": self.from,
            "songs": songs,
        })
        .to_string()
    }

    /// None for anything unreadable or empty, so a broken file just means a fresh start.
    pub fn decode(text: &str) -> Option<LastQueue> {
        let o: Value = serde_json::from_str(text).ok()?;
        let text_of = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let songs = o
            .get("songs")?
            .as_array()?
            .iter()
            .map(|s| {
                Some(QueueSong {
                    song: Song {
                        id: SongId(text_of(s, "id")?),
                        title: text_of(s, "title")?,
                        artist: text_of(s, "artist")?,
                        duration_sec: u32::try_from(s.get("durationSec")?.as_i64()?.max(0)).unwrap_or(u32::MAX),
                        thumbnail_url: text_of(s, "thumbnailUrl"),
                        saved_at: None,
                        file_path: None,
                        thumb_path: text_of(s, "localThumbPath").map(Into::into),
                        album: None,
                    },
                    stream_url: text_of(s, "streamUrl"),
                    suggested: false,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        if songs.is_empty() {
            return None;
        }
        let index = (o.get("index")?.as_i64()?.max(0) as usize).min(songs.len() - 1);
        Some(LastQueue {
            index,
            position_ms: o.get("positionMs")?.as_i64()?.max(0) as u64,
            shuffle: o.get("shuffle")?.as_bool()?,
            repeat_mode: i32::try_from(o.get("repeatMode")?.as_i64()?).ok()?,
            from: text_of(&o, "from"),
            songs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_queue_reads_what_kotlin_wrote() {
        let text = r#"{"index":1,"positionMs":4200,"shuffle":false,"repeatMode":2,"from":"Saved","songs":[
      {"id":"a","title":"A","artist":"X","durationSec":100,"thumbnailUrl":null,"localThumbPath":null,"streamUrl":null},
      {"id":"radio:1","title":"Some FM","artist":"Indonesia · pop","durationSec":0,"thumbnailUrl":"http://t","localThumbPath":null,"streamUrl":"http://s"}]}"#;
        let l = LastQueue::decode(text).unwrap();
        assert_eq!((l.index, l.position_ms, l.repeat_mode), (1, 4200, 2));
        assert_eq!(l.songs[1].stream_url.as_deref(), Some("http://s"));
        assert_eq!(LastQueue::decode(&l.encode()).unwrap(), l);
        assert!(LastQueue::decode("{").is_none());
        assert!(
            LastQueue::decode(r#"{"index":0,"positionMs":0,"shuffle":false,"repeatMode":0,"from":null,"songs":[]}"#)
                .is_none()
        );
    }

    #[test]
    fn index_and_position_are_clamped() {
        let text = r#"{"index":9,"positionMs":-5,"shuffle":true,"repeatMode":0,"from":null,"songs":[
      {"id":"a","title":"A","artist":"X","durationSec":1,"thumbnailUrl":null,"localThumbPath":"/t.jpg","streamUrl":null}]}"#;
        let l = LastQueue::decode(text).unwrap();
        assert_eq!((l.index, l.position_ms), (0, 0));
        assert_eq!(
            l.songs[0].song.thumb_path.as_deref(),
            Some(std::path::Path::new("/t.jpg"))
        );
    }
}
