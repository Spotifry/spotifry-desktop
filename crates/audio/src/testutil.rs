//! Generated sounds and a small local web server for tests. Nothing here ships in the app.
use rand::{RngExt, SeedableRng, rngs::StdRng};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// A test's own folder, deleted with all in it when dropped, so test runs leave nothing behind.
pub struct TempFolder(std::path::PathBuf);

impl TempFolder {
    pub fn new(name: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("spotifry-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
}

impl std::ops::Deref for TempFolder {
    type Target = std::path::PathBuf;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<std::path::Path> for TempFolder {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Interleaved f32 samples of a sine wave.
pub fn sine(hz: f32, secs: f32, rate: u32, ch: u16, amp: f32) -> Vec<f32> {
    let frames = (secs * rate as f32).round() as usize;
    (0..frames)
        .flat_map(|i| {
            let v = amp * (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin();
            std::iter::repeat_n(v, ch as usize)
        })
        .collect()
}

/// A 16-bit PCM wav file (44-byte header, little endian).
pub fn write_wav(samples: &[i16], rate: u32, ch: u16) -> Vec<u8> {
    let data = samples.len() as u32 * 2;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&ch.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * ch as u32 * 2).to_le_bytes());
    b.extend_from_slice(&(ch * 2).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

pub fn wav_sine(hz: f32, secs: f32, rate: u32, ch: u16, amp: f32) -> Vec<u8> {
    let pcm: Vec<i16> = sine(hz, secs, rate, ch, amp)
        .iter()
        .map(|v| (v * 32767.0) as i16)
        .collect();
    write_wav(&pcm, rate, ch)
}

/// 8 kHz mono silence.
pub fn wav_silence(secs: u32, rate: u32, ch: u16) -> Vec<u8> {
    write_wav(&vec![0; (secs * rate * ch as u32) as usize], rate, ch)
}

fn gaussian(r: &mut StdRng) -> f64 {
    let (u, v): (f64, f64) = (1.0 - r.random::<f64>(), r.random());
    (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()
}

/// 8 kHz mono: a short noise click on every beat, the first at `offset_ms`.
pub fn wav_clicks(secs: u32, bpm: u32, offset_ms: u32) -> Vec<u8> {
    let rate = 8000usize;
    let n = rate * secs as usize;
    let mut pcm = vec![0i16; n];
    let mut at = offset_ms as usize * rate / 1000;
    let mut r = StdRng::seed_from_u64(1);
    while at < n {
        for i in 0..160 {
            if at + i < n {
                pcm[at + i] = (gaussian(&mut r) * 9000.0 * (-(i as f64) / 30.0).exp()) as i16;
            }
        }
        at += rate * 60 / bpm as usize;
    }
    write_wav(&pcm, rate as u32, 1)
}

/// 48 kHz stereo 440 Hz (peak 8000), loud for `loud_for` seconds and silent after.
pub fn wav_tone_then_silence(secs: u32, loud_for: u32) -> Vec<u8> {
    let n = 48_000 * secs as usize;
    let pcm: Vec<i16> = (0..n)
        .flat_map(|i| {
            let v = if i >= loud_for as usize * 48_000 {
                0
            } else {
                ((2.0 * std::f64::consts::PI * 440.0 * i as f64 / 48_000.0).sin() * 8000.0) as i16
            };
            [v, v]
        })
        .collect();
    write_wav(&pcm, 48_000, 2)
}

#[derive(Clone, Debug, Default)]
pub struct ServerOptions {
    /// Wait this long before answering.
    pub delay_ms: u64,
    /// The first response stops after this many bytes (headers still promise the full length).
    pub cut_first_at: Option<usize>,
    /// Read the range from `?range=a-b` and answer 206 without `Content-Range`.
    pub range_in_query: bool,
    /// Answer every request with this status and no body.
    pub status_override: Option<u16>,
    /// Send the body in 32 KB pieces with this pause after each (a slow server).
    pub chunk_pause_ms: u64,
    /// Extra response headers, each as `Name: value`.
    pub extra_headers: Vec<String>,
}

/// `TestServer::builder(body).delay_ms(300).chunk_pause_ms(20).start()`.
pub struct ServerBuilder(Vec<u8>, ServerOptions);

impl ServerBuilder {
    pub fn delay_ms(mut self, ms: u64) -> Self {
        self.1.delay_ms = ms;
        self
    }
    pub fn chunk_pause_ms(mut self, ms: u64) -> Self {
        self.1.chunk_pause_ms = ms;
        self
    }
    pub fn cut_first_at(mut self, bytes: usize) -> Self {
        self.1.cut_first_at = Some(bytes);
        self
    }
    pub fn header(mut self, line: &str) -> Self {
        self.1.extra_headers.push(line.to_owned());
        self
    }
    pub fn status(mut self, code: u16) -> Self {
        self.1.status_override = Some(code);
        self
    }
    pub fn start(self) -> TestServer {
        TestServer::with(self.0, self.1)
    }
}

pub struct TestServer {
    addr: std::net::SocketAddr,
    count: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    ranges: Arc<std::sync::Mutex<Vec<String>>>,
}

impl TestServer {
    pub fn builder(body: Vec<u8>) -> ServerBuilder {
        ServerBuilder(body, ServerOptions::default())
    }

    pub fn start(body: Vec<u8>) -> Self {
        Self::with(body, ServerOptions::default())
    }

    pub fn with(body: Vec<u8>, opts: ServerOptions) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (count, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let ranges = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (body, opts) = (Arc::new(body), Arc::new(opts));
        let (c, s, rg) = (count.clone(), stop.clone(), ranges.clone());
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                if s.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                let (body, opts, c, r) = (body.clone(), opts.clone(), c.clone(), rg.clone());
                std::thread::spawn(move || serve(conn, &body, &opts, &c, &r));
            }
        });
        Self {
            addr,
            count,
            stop,
            ranges,
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    /// The Range header of each request, in the order they came (empty when it had none).
    pub fn ranges(&self) -> Vec<String> {
        self.ranges.lock().unwrap().clone()
    }

    pub fn requests(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr); // wakes the accept loop
    }
}

fn serve(
    mut conn: TcpStream,
    body: &[u8],
    o: &ServerOptions,
    count: &AtomicUsize,
    seen: &std::sync::Mutex<Vec<String>>,
) {
    let mut req = Vec::new();
    let mut buf = [0u8; 1024];
    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
        match conn.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => req.extend_from_slice(&buf[..n]),
        }
    }
    let text = String::from_utf8_lossy(&req).into_owned();
    let nth = count.fetch_add(1, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(o.delay_ms));
    let target = text.split_whitespace().nth(1).unwrap_or("/");
    let header_range = text.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case("range")
            .then(|| v.trim().strip_prefix("bytes=").map(str::to_owned))?
    });
    let query_range = o
        .range_in_query
        .then(|| target.split_once("?range=").map(|x| x.1.to_owned()))
        .flatten();
    seen.lock()
        .unwrap()
        .push(header_range.as_ref().map(|r| format!("bytes={r}")).unwrap_or_default());
    let spec = if o.range_in_query {
        query_range.clone()
    } else {
        header_range
    };

    let range = spec.and_then(|s| {
        let (a, b) = s.split_once('-')?;
        let a: usize = a.parse().ok()?;
        let b = b
            .parse::<usize>()
            .ok()
            .map_or(body.len() - 1, |b| b.min(body.len() - 1));
        (a <= b).then_some((a, b))
    });
    let extra: String = o.extra_headers.iter().map(|h| format!("{h}\r\n")).collect();
    let (head, payload): (String, &[u8]) = if let Some(code) = o.status_override {
        (
            format!("HTTP/1.1 {code} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            &[],
        )
    } else if let Some((a, b)) = range {
        let cr = if o.range_in_query {
            String::new()
        } else {
            format!("Content-Range: bytes {a}-{b}/{}\r\n", body.len())
        };
        (
            format!(
                "HTTP/1.1 206 Partial Content\r\n{cr}Content-Length: {}\r\nConnection: close\r\n\r\n",
                b - a + 1
            ),
            &body[a..=b],
        )
    } else {
        (
            format!(
                "HTTP/1.1 200 OK\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            ),
            body,
        )
    };
    let _ = conn.write_all(head.as_bytes());
    let cut = if nth == 0 {
        o.cut_first_at.map_or(payload.len(), |c| c.min(payload.len()))
    } else {
        payload.len()
    };
    if o.chunk_pause_ms == 0 {
        let _ = conn.write_all(&payload[..cut]);
        return;
    }
    for piece in payload[..cut].chunks(32 * 1024) {
        if conn.write_all(piece).is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(o.chunk_pause_ms));
    }
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A blocking GET over plain `http://host:port/path`; `range` is the value after `bytes=`.
pub fn http_get(url: &str, range: Option<&str>) -> Response {
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest
        .split_once('/')
        .map_or((rest, "/".to_owned()), |(h, p)| (h, format!("/{p}")));
    let mut s = TcpStream::connect(host).unwrap();
    let r = range.map(|r| format!("Range: {r}\r\n")).unwrap_or_default();
    write!(s, "GET {path} HTTP/1.1\r\nHost: {host}\r\n{r}Connection: close\r\n\r\n").unwrap();
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw); // a cut response ends early; keep what came
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").expect("no header end") + 4;
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.lines();
    let status = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect();
    Response {
        status,
        headers,
        body: raw[split..].to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_has_the_asked_length_and_rate() {
        let bytes = wav_sine(1000.0, 2.0, 48_000, 2, 0.5);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 48_000);
        assert_eq!(bytes.len(), 44 + 48_000 * 2 * 2 * 2);
    }

    #[test]
    fn clicks_start_at_the_offset() {
        let b = wav_clicks(2, 120, 130);
        let pcm: Vec<i16> = b[44..].chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        assert!(pcm[..1040].iter().all(|&s| s == 0));
        assert!(pcm[1040] != 0);
    }

    #[test]
    fn the_server_answers_ranges_and_counts_requests() {
        let s = TestServer::start(vec![7u8; 1000]);
        let r = http_get(&s.url("/a"), Some("bytes=100-199"));
        assert_eq!(r.status, 206);
        assert_eq!(r.body.len(), 100);
        assert_eq!(r.header("content-range").unwrap(), "bytes 100-199/1000");
        assert_eq!(s.requests(), 1);
    }

    #[test]
    fn the_server_can_cut_the_first_answer_and_take_ranges_from_the_query() {
        let s = TestServer::with(
            vec![1u8; 500],
            ServerOptions {
                cut_first_at: Some(10),
                ..Default::default()
            },
        );
        assert_eq!(http_get(&s.url("/a"), None).body.len(), 10);
        assert_eq!(http_get(&s.url("/a"), None).body.len(), 500);
        let q = TestServer::with(
            vec![1u8; 500],
            ServerOptions {
                range_in_query: true,
                ..Default::default()
            },
        );
        let r = http_get(&q.url("/a?range=5-14"), None);
        assert_eq!((r.status, r.body.len(), r.header("content-range")), (206, 10, None));
        let e = TestServer::with(
            vec![],
            ServerOptions {
                status_override: Some(503),
                ..Default::default()
            },
        );
        assert_eq!(http_get(&e.url("/"), None).status, 503);
    }
}
