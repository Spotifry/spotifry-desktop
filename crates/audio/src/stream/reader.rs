use crate::error::AudioError;
use futures_util::StreamExt;
use std::fs::File;
use std::io::{Read, Result, Seek, SeekFrom};
use std::path::Path;
use symphonia::core::io::MediaSource;
use tokio::sync::watch;

/// A song on disk.
pub struct FileReader {
    file: File,
    len: u64,
}

impl FileReader {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self { file, len })
    }
}

impl Read for FileReader {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        self.file.read(buf)
    }
}

impl Seek for FileReader {
    fn seek(&mut self, pos: SeekFrom) -> Result<u64> {
        self.file.seek(pos)
    }
}

impl MediaSource for FileReader {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

/// A song still coming in to its replay copy: reads wait for the bytes, a jump far ahead fetches that part at once.
pub struct CopyReader {
    copy: std::sync::Arc<super::replay::Copy>,
    pos: u64,
}

impl CopyReader {
    pub(super) fn new(copy: std::sync::Arc<super::replay::Copy>) -> Self {
        Self { copy, pos: 0 }
    }
}

impl Read for CopyReader {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        let n = self.copy.read_at(self.pos, buf)?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for CopyReader {
    fn seek(&mut self, to: SeekFrom) -> Result<u64> {
        let bad = || std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek before the start");
        self.pos = match to {
            SeekFrom::Start(n) => n,
            SeekFrom::Current(d) => self.pos.checked_add_signed(d).ok_or_else(bad)?,
            SeekFrom::End(d) => self.copy.wait_total()?.checked_add_signed(d).ok_or_else(bad)?,
        };
        Ok(self.pos)
    }
}

impl MediaSource for CopyReader {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        self.copy.total()
    }
}

/// Pieces in flight between the network thread and the decoder (a few seconds of sound).
const LIVE_QUEUE: usize = 64;

/// A radio station straight from its own link: no length, no seeking. Titles sent inside the sound (ICY) are cut out and
/// handed on as "now playing".
pub struct LiveReader {
    rx: std::sync::Mutex<std::sync::mpsc::Receiver<Result<Vec<u8>>>>,
    cur: Vec<u8>,
    at: usize,
}

/// Where the sound-and-titles stream is: sound left before a title block, the block's length byte, or the block itself.
enum Icy {
    Sound(usize),
    Len,
    Block(usize, Vec<u8>),
}

impl LiveReader {
    pub fn open(
        client: &reqwest::Client,
        url: &str,
    ) -> std::result::Result<(Self, watch::Receiver<Option<String>>), AudioError> {
        let (tx, rx) = std::sync::mpsc::sync_channel(LIVE_QUEUE);
        let (title_tx, title_rx) = watch::channel(None);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (client, url) = (client.clone(), url.to_owned());
        // its own thread: the decoder reads blocking, and the player may have no async runtime at hand
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime");
            rt.block_on(async move {
                let sent = client.get(&url).header("Icy-MetaData", "1").send().await;
                let r = match sent {
                    Ok(r) if r.status().is_success() => r,
                    Ok(r) => {
                        return drop(ready_tx.send(Err(AudioError::Http(format!("answer {}", r.status().as_u16())))));
                    }
                    Err(e) => return drop(ready_tx.send(Err(AudioError::Http(e.to_string())))),
                };
                let kind = r
                    .headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if super::hls::is_playlist(r.url().as_str(), kind) {
                    let at = r.url().to_string();
                    let first = match r.text().await {
                        Ok(t) => t,
                        Err(e) => return drop(ready_tx.send(Err(AudioError::Http(e.to_string())))),
                    };
                    let ready = move |r| drop(ready_tx.send(r));
                    return super::hls::follow(&client, &at, first, ready, |piece| tx.send(piece).is_ok()).await;
                }
                let every = r
                    .headers()
                    .get("icy-metaint")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<usize>().ok())
                    .filter(|&n| n > 0);
                let _ = ready_tx.send(Ok(()));
                let mut state = every.map(Icy::Sound);
                let mut body = r.bytes_stream();
                while let Some(chunk) = body.next().await {
                    let out = match chunk {
                        Ok(c) => Ok(match (&mut state, every) {
                            (Some(st), Some(n)) => strip_icy(st, n, &c, &title_tx),
                            _ => c.to_vec(),
                        }),
                        Err(e) => Err(std::io::Error::other(e)),
                    };
                    let failed = out.is_err();
                    if (!matches!(&out, Ok(v) if v.is_empty()) && tx.send(out).is_err()) || failed {
                        return;
                    }
                }
            });
        });
        ready_rx.recv().map_err(|_| AudioError::Dropped)??;
        Ok((
            Self {
                rx: rx.into(),
                cur: Vec::new(),
                at: 0,
            },
            title_rx,
        ))
    }
}

/// The sound in `chunk` with the title blocks cut out; a new title goes to `title`.
fn strip_icy(st: &mut Icy, every: usize, chunk: &[u8], title: &watch::Sender<Option<String>>) -> Vec<u8> {
    let (mut out, mut i) = (Vec::with_capacity(chunk.len()), 0);
    while i < chunk.len() {
        match st {
            Icy::Sound(left) => {
                let n = (*left).min(chunk.len() - i);
                out.extend_from_slice(&chunk[i..i + n]);
                i += n;
                *left -= n;
                if *left == 0 {
                    *st = Icy::Len;
                }
            }
            Icy::Len => {
                let len = chunk[i] as usize * 16;
                i += 1;
                *st = if len == 0 {
                    Icy::Sound(every)
                } else {
                    Icy::Block(len, Vec::new())
                };
            }
            Icy::Block(need, buf) => {
                let n = (*need).min(chunk.len() - i);
                buf.extend_from_slice(&chunk[i..i + n]);
                i += n;
                *need -= n;
                if *need == 0 {
                    let t = stream_title(buf);
                    title.send_if_modified(|cur| (*cur != t).then(|| *cur = t).is_some());
                    *st = Icy::Sound(every);
                }
            }
        }
    }
    out
}

/// `StreamTitle='Artist - Song';` out of a title block; empty is none.
fn stream_title(block: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(block);
    let rest = &text[text.find("StreamTitle='")? + "StreamTitle='".len()..];
    // a title may hold a quote itself, so stop at the quote that ends the field
    let t = rest.find("';").map_or(rest, |e| &rest[..e]).trim_matches(['\0', ' ']);
    (!t.is_empty()).then(|| t.to_owned())
}

impl Read for LiveReader {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        if self.at == self.cur.len() {
            match self.rx.get_mut().unwrap().recv() {
                Ok(piece) => (self.cur, self.at) = (piece?, 0),
                Err(_) => return Ok(0), // the station ended
            }
        }
        let n = buf.len().min(self.cur.len() - self.at);
        buf[..n].copy_from_slice(&self.cur[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

impl Seek for LiveReader {
    fn seek(&mut self, _: SeekFrom) -> Result<u64> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "a live station can't be sought",
        ))
    }
}

impl MediaSource for LiveReader {
    fn is_seekable(&self) -> bool {
        false
    }
    fn byte_len(&self) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::http::http_client;
    use crate::testutil::TestServer;

    fn icy_body(audio: &[u8], every: usize, meta: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for (n, part) in audio.chunks(every).enumerate() {
            out.extend_from_slice(part);
            if part.len() < every {
                break;
            }
            let mut b = if n == 0 { meta.as_bytes().to_vec() } else { Vec::new() };
            b.resize(b.len().div_ceil(16) * 16, 0);
            out.push((b.len() / 16) as u8);
            out.extend(b);
        }
        out
    }

    #[test]
    fn icy_titles_are_read_and_stripped_from_the_sound() {
        let audio: Vec<u8> = (0..48_000).map(|i| (i % 251) as u8).collect();
        let body = icy_body(&audio, 16_000, "StreamTitle='Tulus - Hati';");
        let s = TestServer::builder(body).header("icy-metaint: 16000").start();
        let (mut r, title) = LiveReader::open(&http_client(), &s.url("/live")).unwrap();
        let mut buf = vec![0u8; 40_000];
        r.read_exact(&mut buf).unwrap();
        assert_eq!(buf, audio[..40_000]);
        assert_eq!(title.borrow().as_deref(), Some("Tulus - Hati"));
        assert!(!r.is_seekable() && r.byte_len().is_none());
    }

    #[test]
    fn a_station_with_no_titles_passes_through_and_a_bad_answer_fails() {
        let s = TestServer::start(vec![9u8; 5000]);
        let (mut r, title) = LiveReader::open(&http_client(), &s.url("/live")).unwrap();
        let mut all = Vec::new();
        r.read_to_end(&mut all).unwrap();
        assert_eq!(all, vec![9u8; 5000]);
        assert_eq!(*title.borrow(), None);
        let bad = TestServer::builder(vec![]).status(404).start();
        assert!(matches!(
            LiveReader::open(&http_client(), &bad.url("/x")),
            Err(AudioError::Http(_))
        ));
    }
}
