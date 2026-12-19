//! Locked streams: the TV client's answer, unlocked with the player script's challenges (see `jsc`).
//! The cut-down player is kept in `<data_dir>/yt-player/<id>.js`, so preparing it (slow) happens once per player.

use super::jsc;
use super::player::now_ms;
use super::{Json, TV, YouTube, pick_stream};
use crate::http::{net_error, status_error};
use crate::{Http, Result, SourceError, Stream};
use regex::Regex;
use reqwest::Url;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::LazyLock;
use tokio::sync::Mutex;

const MAX_PLAYER: u64 = 12_000_000;
/// How long a looked-up player id is trusted before asking which one is current.
const PLAYER_ID_FOR_MS: i64 = 3600 * 1000;

/// The current player: its id, its signature timestamp and the cut-down script.
#[derive(Clone)]
pub(super) struct Player {
    id: String,
    sts: u64,
    pre: std::sync::Arc<String>,
    checked_at: i64,
}

/// Held while a player is being prepared, so it is prepared once.
#[derive(Default)]
pub struct Players(Mutex<Option<Player>>);

fn no_audio(why: impl std::fmt::Display) -> SourceError {
    SourceError::NoAudio(format!("locked link: {why}"))
}

impl YouTube {
    fn player_dir(&self) -> PathBuf {
        self.data_dir.join("yt-player")
    }

    async fn get_text(&self, url: &str) -> Result<String> {
        let resp = self
            .tube
            .http()
            .client()
            .get(url)
            .header("User-Agent", TV.user_agent)
            .send()
            .await
            .map_err(|e| net_error(&e, "youtube.com"))?;
        if !resp.status().is_success() {
            return Err(status_error(resp.status().as_u16(), "youtube.com"));
        }
        Http::text_capped(resp, MAX_PLAYER).await
    }

    async fn current_player_id(&self) -> Result<String> {
        static ID: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"player\\?/([0-9a-fA-F]{8})\\?/").expect("valid regex"));
        let api = self.get_text(&format!("{}/iframe_api", self.tube.www_origin())).await?;
        ID.captures(&api)
            .map(|c| c[1].to_string())
            .ok_or_else(|| no_audio("no player id"))
    }

    /// The raw player script: the "tcl" variant yt-dlp uses for TV, else the plain TV one.
    async fn player_script(&self, id: &str) -> Result<String> {
        let base = format!("{}/s/player/{id}", self.tube.www_origin());
        match self
            .get_text(&format!("{base}/player_ias_tcl.vflset/en_US/base.js"))
            .await
        {
            Ok(js) => Ok(js),
            Err(_) => {
                self.get_text(&format!("{base}/tv-player-ias.vflset/tv-player-ias.js"))
                    .await
            }
        }
    }

    /// The current player, from memory, disk or prepared now. `wait: false` gives up when another call is preparing.
    pub(super) async fn current_player(&self, wait: bool) -> Result<Player> {
        let mut slot = if wait {
            self.players.0.lock().await
        } else {
            self.players
                .0
                .try_lock()
                .map_err(|_| no_audio("player still being prepared"))?
        };
        let now = now_ms();
        if let Some(p) = slot.as_ref().filter(|p| now - p.checked_at < PLAYER_ID_FOR_MS) {
            return Ok(p.clone());
        }
        let id = self.current_player_id().await?;
        if let Some(p) = slot.as_mut().filter(|p| p.id == id) {
            p.checked_at = now;
            return Ok(p.clone());
        }
        let dir = self.player_dir();
        let (pre_path, sts_path) = (dir.join(format!("{id}.js")), dir.join(format!("{id}.sts")));
        let saved = match (std::fs::read_to_string(&pre_path), std::fs::read_to_string(&sts_path)) {
            (Ok(pre), Ok(sts)) => sts.trim().parse().ok().map(|sts| (pre, sts)),
            _ => None,
        };
        let (pre, sts) = match saved {
            Some(found) => found,
            None => {
                static STS: LazyLock<Regex> = LazyLock::new(|| {
                    Regex::new(r"(?:signatureTimestamp|sts)\s*:\s*([0-9]{5,8})").expect("valid regex")
                });
                let raw = self.player_script(&id).await?;
                let sts: u64 = STS
                    .captures(&raw)
                    .and_then(|c| c[1].parse().ok())
                    .ok_or_else(|| no_audio("no signature timestamp"))?;
                let started = std::time::Instant::now();
                let pre = tokio::task::spawn_blocking(move || jsc::preprocess(&raw))
                    .await
                    .map_err(no_audio)??;
                log::info!("prepared youtube player {id} in {:?}", started.elapsed());
                forget_old_players(&dir);
                if std::fs::create_dir_all(&dir).is_ok() {
                    let _ = std::fs::write(&pre_path, &pre);
                    let _ = std::fs::write(&sts_path, sts.to_string());
                }
                (pre, sts)
            }
        };
        let p = Player {
            id,
            sts,
            pre: std::sync::Arc::new(pre),
            checked_at: now,
        };
        *slot = Some(p.clone());
        Ok(p)
    }

    /// Prepares the current player in the background, so the first locked song does not wait for it.
    pub async fn warm_links(&self) {
        if let Err(e) = self.current_player(true).await {
            log::warn!("youtube player not prepared: {e}");
        }
    }

    pub async fn resolve_ciphered(&self, id: &str, low: bool) -> Result<Stream> {
        let player = self.current_player(false).await?;
        let body = json!({
            "videoId": id,
            "contentCheckOk": true,
            "racyCheckOk": true,
            "playbackContext": {"contentPlaybackContext": {"html5Preference": "HTML5_PREF_WANTS", "signatureTimestamp": player.sts}},
        });
        // each answer comes with its own random ad to wait out, so ask a few times and keep the shortest wait
        let asks = (0..3).map(|_| self.tube.post("player", &TV, body.clone()));
        let mut answers: Vec<(std::time::Duration, Json)> = Vec::new();
        let mut first_err = None;
        for got in futures_util::future::join_all(asks).await {
            match got {
                Ok(a) if a.get("playabilityStatus").get("status").str() == Some("OK") => {
                    answers.push((ad_wait(&a.0), a))
                }
                Ok(a) => drop(first_err.get_or_insert(pick_stream(&a, &TV, low, now_ms()).err())),
                Err(e) => drop(first_err.get_or_insert(Some(e))),
            }
        }
        let Some((wait, mut answer)) = answers.into_iter().min_by_key(|(w, _)| *w) else {
            return Err(first_err.flatten().unwrap_or_else(|| no_audio("no answer")));
        };
        let usable_at = tokio::time::Instant::now() + wait;
        let pre = player.pre.clone();
        let formats = std::mem::take(&mut answer.0["streamingData"]["adaptiveFormats"]);
        let unlocked = tokio::task::spawn_blocking(move || unlock(formats, &pre))
            .await
            .map_err(no_audio)??;
        if answer.0["streamingData"].is_object() {
            answer.0["streamingData"]["adaptiveFormats"] = unlocked;
        }
        let (stream, length) = pick_stream(&answer, &TV, low, now_ms())?.ok_or_else(|| no_audio("no audio formats"))?;
        // the link answers 403 until the ad before the song would have ended
        tokio::time::sleep_until(usable_at).await;
        if let Some(n) = length
            && !self.serves_whole_song(&stream, n).await
        {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            if !self.serves_whole_song(&stream, n).await {
                return Err(no_audio("serves only part of the song"));
            }
        }
        Ok(stream)
    }
}

/// Players YouTube served (it rolls out several at once); one unused for two weeks is dropped.
fn forget_old_players(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(14 * 24 * 3600);
    for e in entries.flatten() {
        if e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < old) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// How long the ads before the song last (to where they can be skipped), as yt-dlp counts them.
fn ad_wait(answer: &Value) -> std::time::Duration {
    fn ads<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
        match v {
            Value::Object(m) => {
                if let Some(ad) = m.get("instreamVideoAdRenderer") {
                    out.push(ad);
                }
                m.values().for_each(|x| ads(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| ads(x, out)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for p in answer["adPlacements"].as_array().into_iter().flatten() {
        if p["adPlacementRenderer"]["config"]["adPlacementConfig"]["kind"] == "AD_PLACEMENT_KIND_START" {
            ads(&p["adPlacementRenderer"]["renderer"], &mut found);
        }
    }
    for slot in answer["adSlots"].as_array().into_iter().flatten() {
        if slot["adSlotRenderer"]["adSlotMetadata"]["triggerEvent"] == "SLOT_TRIGGER_EVENT_BEFORE_CONTENT" {
            ads(&slot["adSlotRenderer"]["fulfillmentContent"], &mut found);
        }
    }
    let ms: u64 = found
        .iter()
        .filter_map(|ad| {
            ad["skipOffsetMilliseconds"].as_u64().or_else(|| {
                let vars = ad["playerVars"].as_str()?;
                Url::parse(&format!("http://x/?{vars}"))
                    .ok()?
                    .query_pairs()
                    .find(|(k, _)| k == "length_seconds")
                    .and_then(|(_, v)| v.parse::<u64>().ok())
                    .map(|s| s * 1000)
            })
        })
        .sum();
    std::time::Duration::from_millis(ms.min(60_000))
}

/// Every audio format of `formats` with a working `url`: signature and `n` solved. Others are dropped.
fn unlock(formats: Value, pre: &str) -> Result<Value> {
    let audio: Vec<Value> = match formats {
        Value::Array(all) => all
            .into_iter()
            .filter(|f| f["mimeType"].as_str().is_some_and(|m| m.starts_with("audio/")))
            .collect(),
        _ => Vec::new(),
    };
    // (format, base url, signature, signature parameter)
    let mut parts = Vec::new();
    for f in audio {
        let (base, sig, sp) = if let Some(c) = f["signatureCipher"].as_str().or(f["cipher"].as_str()) {
            let q: std::collections::HashMap<String, String> = Url::parse(&format!("http://x/?{c}"))
                .map_err(no_audio)?
                .query_pairs()
                .into_owned()
                .collect();
            let Some(url) = q.get("url") else { continue };
            (
                url.clone(),
                q.get("s").cloned(),
                q.get("sp").cloned().unwrap_or_else(|| "signature".into()),
            )
        } else if let Some(u) = f["url"].as_str() {
            (u.to_string(), None, String::new())
        } else {
            continue;
        };
        parts.push((f, Url::parse(&base).map_err(no_audio)?, sig, sp));
    }
    let mut asks: Vec<(&str, String)> = Vec::new();
    for (_, url, sig, _) in &parts {
        if let Some((_, n)) = url.query_pairs().find(|(k, _)| k == "n") {
            asks.push(("n", n.into_owned()));
        }
        if let Some(s) = sig {
            asks.push(("sig", s.clone()));
        }
    }
    asks.sort();
    asks.dedup();
    let pairs: Vec<(&str, &str)> = asks.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let answers = jsc::solve(pre, &pairs)?;
    let solved = |kind: &str, input: &str| {
        asks.iter()
            .position(|(k, v)| *k == kind && v == input)
            .map(|i| answers[i].clone())
    };
    let out = parts
        .into_iter()
        .map(|(mut f, mut url, sig, sp)| {
            let mut q: Vec<(String, String)> = url.query_pairs().into_owned().collect();
            for (k, v) in &mut q {
                if k == "n"
                    && let Some(a) = solved("n", v)
                {
                    *v = a;
                }
            }
            if let Some(a) = sig.as_deref().and_then(|s| solved("sig", s)) {
                q.push((sp, a));
            }
            url.query_pairs_mut().clear().extend_pairs(q);
            f["url"] = Value::String(url.into());
            f
        })
        .collect();
    Ok(Value::Array(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ad_wait_counts_ads_before_the_song() {
        let answer = json!({
            "adPlacements": [
                {"adPlacementRenderer": {"config": {"adPlacementConfig": {"kind": "AD_PLACEMENT_KIND_START"}},
                    "renderer": {"instreamVideoAdRenderer": {"skipOffsetMilliseconds": 5000, "playerVars": "length_seconds=15"}}}},
                {"adPlacementRenderer": {"config": {"adPlacementConfig": {"kind": "AD_PLACEMENT_KIND_MILLISECONDS"}},
                    "renderer": {"instreamVideoAdRenderer": {"skipOffsetMilliseconds": 9000}}}},
            ],
            "adSlots": [{"adSlotRenderer": {"adSlotMetadata": {"triggerEvent": "SLOT_TRIGGER_EVENT_BEFORE_CONTENT"},
                "fulfillmentContent": {"x": [{"instreamVideoAdRenderer": {"playerVars": "a=1&length_seconds=6"}}]}}}],
        });
        assert_eq!(ad_wait(&answer), std::time::Duration::from_secs(11));
        assert_eq!(ad_wait(&json!({})), std::time::Duration::ZERO);
    }

    #[test]
    fn unlock_keeps_audio_and_fills_url() {
        // a tiny stand-in for a cut-down player: n reverses, sig upper-cases
        let pre = r#"_result.n = (x) => x.split("").reverse().join(""); _result.sig = (x) => x.toUpperCase();"#;
        let formats = json!([
            {"mimeType": "video/mp4", "url": "https://v.example/v?n=zz"},
            {"mimeType": "audio/mp4", "signatureCipher": "s=abc&sp=sig&url=https%3A%2F%2Fa.example%2Fp%3Fn%3Dxyz%26id%3D1"},
            {"mimeType": "audio/webm", "url": "https://a.example/q?n=xyz"},
        ]);
        let out = unlock(formats, pre).unwrap();
        let urls: Vec<&str> = out
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["url"].as_str().unwrap())
            .collect();
        assert_eq!(
            urls,
            ["https://a.example/p?n=zyx&id=1&sig=ABC", "https://a.example/q?n=zyx"]
        );
    }
}
