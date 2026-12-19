//! Stations that send their sound as short pieces listed in a playlist (HLS), turned into one plain stream.
use crate::error::AudioError;
use reqwest::Url;
use std::collections::HashMap;
use std::time::Duration;

/// Pieces a live list keeps behind its newest one; starting this far back rides out a slow fetch.
const START_BACK: usize = 3;
/// A list may chain to other lists (a choice of streams); this many hops at most.
const MAX_HOPS: usize = 3;

pub fn is_playlist(url: &str, content_type: &str) -> bool {
    let ct = content_type.to_ascii_lowercase();
    ct.contains("mpegurl")
        || url
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .ends_with(".m3u8")
}

#[derive(Debug, Default, PartialEq)]
pub struct Playlist {
    /// Other lists to choose from (a master list); empty for a list of pieces.
    pub streams: Vec<Url>,
    /// Each piece with its number in the station's running count.
    pub pieces: Vec<(u64, Url)>,
    pub target: Duration,
    pub ended: bool,
    /// The pieces are locked (`#EXT-X-KEY`), which this player can't open.
    pub locked: bool,
}

pub fn parse_playlist(base: &Url, text: &str) -> Playlist {
    let mut p = Playlist {
        target: Duration::from_secs(6),
        ..Playlist::default()
    };
    let (mut seq, mut next_is_stream) = (0u64, false);
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(v) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            seq = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            p.target = Duration::from_secs_f64(v.trim().parse().unwrap_or(6.0f64).clamp(1.0, 30.0));
        } else if line.starts_with("#EXT-X-ENDLIST") {
            p.ended = true;
        } else if let Some(v) = line.strip_prefix("#EXT-X-KEY:") {
            p.locked |= !v.contains("METHOD=NONE");
        } else if line.starts_with("#EXT-X-STREAM-INF") {
            next_is_stream = true;
        } else if !line.starts_with('#')
            && let Ok(u) = base.join(line)
        {
            if std::mem::take(&mut next_is_stream) {
                p.streams.push(u);
            } else {
                p.pieces.push((seq, u));
                seq += 1;
            }
        }
    }
    p
}

/// The sound inside one piece: unpacked from an MPEG-TS piece, else as it came with any leading ID3 tag cut off.
pub fn piece_sound(data: &[u8]) -> Vec<u8> {
    if data.len() >= 188 && data[0] == 0x47 {
        ts_audio(data)
    } else {
        skip_id3(data).to_vec()
    }
}

fn skip_id3(data: &[u8]) -> &[u8] {
    if data.len() < 10 || &data[..3] != b"ID3" {
        return data;
    }
    // the tag's size is four 7-bit bytes, after a 10-byte header (and a 10-byte footer when flagged)
    let size = data[6..10].iter().fold(0usize, |n, b| (n << 7) | usize::from(b & 0x7f));
    let footer = if data[5] & 0x10 != 0 { 10 } else { 0 };
    data.get(10 + size + footer..).unwrap_or(&[])
}

/// The first audio stream's bytes (AAC or MP3 frames) out of MPEG-TS packets.
fn ts_audio(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut audio_pid = None;
    // a packet that starts a PES says what its stream holds; later ones of that PID just continue it
    let mut kinds: HashMap<u16, bool> = HashMap::new();
    for p in data.as_chunks::<188>().0.iter().filter(|p| p[0] == 0x47) {
        let start = p[1] & 0x40 != 0;
        let pid = (u16::from(p[1] & 0x1f) << 8) | u16::from(p[2]);
        let adapt = (p[3] >> 4) & 0x3;
        let mut at = 4;
        if adapt & 0x2 != 0 {
            at += 1 + usize::from(p[4]);
        }
        if adapt & 0x1 == 0 || at >= 188 {
            continue;
        }
        let mut payload = &p[at..];
        if start {
            if payload.len() < 9 || payload[..3] != [0, 0, 1] {
                continue;
            }
            // MPEG audio stream ids, 0xC0 to 0xDF
            let is_audio = (0xC0..=0xDF).contains(&payload[3]);
            kinds.insert(pid, is_audio);
            if is_audio && audio_pid.is_none() {
                audio_pid = Some(pid);
            }
            let skip = 9 + usize::from(payload[8]);
            payload = payload.get(skip..).unwrap_or(&[]);
        }
        if Some(pid) == audio_pid && kinds.get(&pid) == Some(&true) {
            out.extend_from_slice(payload);
        }
    }
    out
}

/// Follows a live list from `first` (its body already read): sends each new piece's sound until the list ends or
/// `send` says nobody listens. `ready` hears once, when the first piece is out or the list fails before that.
pub async fn follow<R: FnOnce(Result<(), AudioError>)>(
    client: &reqwest::Client,
    url: &str,
    first: String,
    ready: R,
    mut send: impl FnMut(std::io::Result<Vec<u8>>) -> bool,
) {
    let mut ready = Some(ready);
    if let Err(e) = run(client, url, first, &mut ready, &mut send).await {
        match ready.take() {
            Some(r) => r(Err(e)),
            None => drop(send(Err(std::io::Error::other(e.to_string())))),
        }
    }
}

async fn run<R: FnOnce(Result<(), AudioError>)>(
    client: &reqwest::Client,
    url: &str,
    first: String,
    ready: &mut Option<R>,
    send: &mut impl FnMut(std::io::Result<Vec<u8>>) -> bool,
) -> Result<(), AudioError> {
    let mut url = Url::parse(url).map_err(|e| AudioError::Http(e.to_string()))?;
    let mut list = parse_playlist(&url, &first);
    for _ in 0..MAX_HOPS {
        let Some(next) = list.streams.first().cloned() else {
            break;
        };
        url = next;
        list = parse_playlist(&url, &get_text(client, &url).await?);
    }
    if list.locked {
        return Err(AudioError::Http("the station's sound is locked".into()));
    }
    let mut done = list
        .pieces
        .iter()
        .rev()
        .nth(START_BACK)
        .map(|p| p.0)
        .filter(|_| !list.ended);
    loop {
        let fresh: Vec<_> = list
            .pieces
            .iter()
            .filter(|p| done.is_none_or(|d| p.0 > d))
            .cloned()
            .collect();
        for (n, u) in fresh {
            let r = client.get(u).send().await.and_then(reqwest::Response::error_for_status);
            let bytes = match r {
                Ok(r) => r.bytes().await,
                Err(e) => Err(e),
            }
            .map_err(|e| AudioError::Http(e.to_string()))?;
            done = Some(n);
            if let Some(r) = ready.take() {
                r(Ok(()));
            }
            let sound = piece_sound(&bytes);
            if !sound.is_empty() && !send(Ok(sound)) {
                return Ok(());
            }
        }
        if list.ended {
            return match ready.is_some() {
                true => Err(AudioError::Http("the station sent nothing".into())),
                false => Ok(()),
            };
        }
        tokio::time::sleep(list.target / 2).await;
        list = parse_playlist(&url, &get_text(client, &url).await?);
    }
}

async fn get_text(client: &reqwest::Client, url: &Url) -> Result<String, AudioError> {
    let r = client
        .get(url.clone())
        .send()
        .await
        .map_err(|e| AudioError::Http(e.to_string()))?;
    if !r.status().is_success() {
        return Err(AudioError::Http(format!("answer {}", r.status().as_u16())));
    }
    r.text().await.map_err(|e| AudioError::Http(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("http://radio.test/live/chunklist.m3u8?t=1").unwrap()
    }

    #[test]
    fn a_live_list_numbers_its_pieces_from_the_media_sequence() {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:10\n#EXT-X-MEDIA-SEQUENCE:7858\n#EXTINF:9.98,\nmedia_7858.ts\n#EXTINF:9.98,\nhttp://cdn.test/media_7859.ts\n";
        let p = parse_playlist(&base(), text);
        assert_eq!(p.target, Duration::from_secs(10));
        assert_eq!(
            p.pieces,
            vec![
                (7858, Url::parse("http://radio.test/live/media_7858.ts").unwrap()),
                (7859, Url::parse("http://cdn.test/media_7859.ts").unwrap()),
            ]
        );
        assert!(p.streams.is_empty() && !p.ended && !p.locked);
    }

    #[test]
    fn a_master_list_offers_streams_and_a_key_locks() {
        let p = parse_playlist(
            &base(),
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=64000\naudio/64.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=128000\naudio/128.m3u8\n",
        );
        assert_eq!(p.streams[0].as_str(), "http://radio.test/live/audio/64.m3u8");
        assert!(p.pieces.is_empty());
        let locked = parse_playlist(&base(), "#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\na.ts\n#EXT-X-ENDLIST\n");
        assert!(locked.locked && locked.ended);
    }

    #[test]
    fn playlists_are_known_by_type_or_name() {
        assert!(is_playlist("http://x/a.m3u8?x=1", ""));
        assert!(is_playlist("http://x/live", "application/vnd.apple.mpegurl"));
        assert!(!is_playlist("http://x/stream.mp3", "audio/mpeg"));
    }

    /// One 188-byte packet of `pid` carrying `payload`, padded with an adaptation field.
    fn packet(pid: u16, start: bool, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0x47, (u8::from(start) << 6) | (pid >> 8) as u8, pid as u8];
        let pad = 184 - payload.len();
        if pad == 0 {
            p.push(0x10);
        } else {
            p.push(0x30);
            p.push((pad - 1) as u8);
            p.extend(std::iter::repeat_n(0xff, pad - 1));
        }
        p.extend_from_slice(payload);
        p
    }

    fn pes(stream_id: u8, body: &[u8]) -> Vec<u8> {
        // a PES header with 5 bytes of optional fields (a timestamp)
        let mut h = vec![0, 0, 1, stream_id, 0, 0, 0x80, 0x80, 5, 0x21, 0, 1, 0, 1];
        h.extend_from_slice(body);
        h
    }

    #[test]
    fn ts_pieces_give_their_audio_and_drop_the_rest() {
        let mut ts = packet(0, true, &[0; 20]); // a PAT, not a PES
        ts.extend(packet(0x102, true, &pes(0xBD, b"timed id3")));
        ts.extend(packet(0x101, true, &pes(0xC0, b"\xff\xf1first")));
        ts.extend(packet(0x101, false, b"-second"));
        ts.extend(packet(0x102, false, b"more id3"));
        assert_eq!(piece_sound(&ts), b"\xff\xf1first-second");
    }

    #[test]
    fn packed_audio_loses_its_id3_tag() {
        let mut d = b"ID3\x04\x00\x00\x00\x00\x00\x03abc".to_vec();
        d.extend_from_slice(b"\xff\xf1sound");
        assert_eq!(piece_sound(&d), b"\xff\xf1sound");
        assert_eq!(piece_sound(b"\xff\xfbmp3"), b"\xff\xfbmp3");
    }
}
