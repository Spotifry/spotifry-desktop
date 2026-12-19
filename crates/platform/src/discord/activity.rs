use crate::{NowPlaying, links};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    pub title: String,
    pub artist: String,
    pub cover: Option<String>,
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub link: Option<String>,
}

fn fit(text: &str) -> String {
    let mut s: String = text.chars().take(128).collect();
    while s.chars().count() < 2 {
        s.push(' ');
    }
    s
}

impl Activity {
    pub fn of_song(
        id: &str,
        title: &str,
        artist: &str,
        cover: Option<&str>,
        position_ms: u64,
        duration_ms: u64,
        now_ms: i64,
    ) -> Activity {
        let start_ms = now_ms - position_ms as i64;
        let valid_id = id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        Activity {
            title: title.to_string(),
            artist: artist.to_string(),
            cover: cover.filter(|c| c.starts_with("https://")).map(String::from),
            start_ms,
            end_ms: (duration_ms > 0).then(|| start_ms + duration_ms as i64),
            link: valid_id.then(|| format!("https://youtu.be/{id}")),
        }
    }

    pub fn of(n: &NowPlaying, now_ms: i64) -> Option<Activity> {
        let song = n.song.as_ref()?;
        if !n.wants_play || n.failed {
            return None;
        }
        Some(Activity::of_song(
            &song.id.0,
            &song.title,
            &song.artist,
            song.thumbnail_url.as_deref(),
            n.position_ms,
            n.duration_ms,
            now_ms,
        ))
    }

    /// Same card, give or take a seek smaller than 3 s, so ticks don't resend it.
    pub fn same_as(&self, other: Option<&Activity>) -> bool {
        let Some(o) = other else { return false };
        self.title == o.title
            && self.artist == o.artist
            && self.cover == o.cover
            && self.link == o.link
            && (self.start_ms - o.start_ms).abs() < 3000
            && self.end_ms.is_some() == o.end_ms.is_some()
    }

    pub fn to_json(&self) -> Value {
        let mut timestamps = json!({ "start": self.start_ms });
        if let Some(e) = self.end_ms {
            timestamps["end"] = json!(e);
        }
        let mut a = json!({ "type": 2, "details": fit(&self.title), "timestamps": timestamps });
        if !self.artist.trim().is_empty() {
            a["state"] = json!(fit(&self.artist));
            a["status_display_type"] = json!(1);
        }
        if let Some(c) = &self.cover {
            a["assets"] = json!({ "large_image": c });
        }
        let mut buttons = Vec::new();
        if let Some(l) = &self.link {
            buttons.push(json!({ "label": "Listen to this song", "url": l }));
        }
        buttons.push(json!({ "label": "Get Spotifry", "url": links::SITE }));
        a["buttons"] = Value::Array(buttons);
        a
    }
}
