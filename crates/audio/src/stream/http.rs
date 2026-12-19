//! Ranged requests and a whole-file download that goes on from where a cut connection got.
use futures_util::StreamExt;
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// How long to rest after the server said "too many requests".
pub const RATE_LIMIT_WAIT_MS: u64 = 60_000;

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("Spotifry")
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()
        .expect("http client")
}

/// YouTube's links take their range in the link: asked with a Range header (or none) it sends about 33 KB/s, barely faster
/// than the song plays.
pub fn range_in_link(url: &str) -> bool {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.ends_with("googlevideo.com")))
        .unwrap_or(false)
}

/// A request for the bytes of `url` from `from` to `to` (to the end when None): in the link for YouTube, in a Range header
/// for the rest. `headers` are the stream's own and go on every request.
pub fn ranged_request(
    client: &reqwest::Client,
    url: &str,
    from: u64,
    to: Option<u64>,
    headers: &[(String, String)],
) -> reqwest::RequestBuilder {
    let span = format!("{from}-{}", to.map(|t| t.to_string()).unwrap_or_default());
    let mut rb = match url::Url::parse(url) {
        Ok(mut u) if range_in_link(url) => {
            let kept: Vec<(String, String)> = u
                .query_pairs()
                .filter(|(k, _)| k != "range")
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            u.query_pairs_mut()
                .clear()
                .extend_pairs(kept)
                .append_pair("range", &span);
            client.get(u)
        }
        _ => client.get(url).header("Range", format!("bytes={span}")),
    };
    for (k, v) in headers {
        rb = rb.header(k, v);
    }
    rb
}

/// One attempt: appends what arrives to `part` (or starts it over). Returns the whole size once known, even when cut.
async fn attempt(
    client: &reqwest::Client,
    url: &str,
    headers: &[(String, String)],
    part: &Path,
    have: u64,
    total: &mut Option<u64>,
    may_go: &impl Fn() -> bool,
) -> Result<(), String> {
    let r = ranged_request(client, url, have, None, headers)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let code = r.status().as_u16();
    if code != 206 && code != 200 {
        return Err(format!("answer {code}"));
    }
    let link = range_in_link(url);
    // a server ignoring the Range header sends it all again
    let again = !link && code == 200;
    let size = if link {
        r.content_length().map(|l| l + have)
    } else {
        r.headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit('/').next())
            .and_then(|t| t.parse().ok())
            .or(r.content_length())
    };
    let size = size.filter(|&s| s > 0).ok_or("no length")?;
    if total.is_some_and(|t| t != size) {
        return Err("the file changed".into());
    }
    *total = Some(size);
    let mut f = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!again)
        .truncate(again)
        .open(part)
        .await
        .map_err(|e| e.to_string())?;
    let mut body = r.bytes_stream();
    while let Some(chunk) = body.next().await {
        while !may_go() {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        match chunk {
            Ok(c) => f.write_all(&c).await.map_err(|e| e.to_string())?,
            Err(e) => {
                // keep what arrived before a cut: tokio's File may still be writing it, and the next try starts from its length
                f.flush().await.map_err(|e| e.to_string())?;
                return Err(e.to_string());
            }
        }
    }
    f.flush().await.map_err(|e| e.to_string())
}

/// Downloads `url` whole into `part`, waiting while `may_go` is false (the playing song has little ready). A cut connection
/// goes on from where it got. None when whole, else why not.
pub async fn fetch_resuming(
    client: &reqwest::Client,
    url: &str,
    headers: &[(String, String)],
    part: &Path,
    may_go: impl Fn() -> bool,
    say: impl Fn(&str),
) -> Option<String> {
    let _ = std::fs::remove_file(part);
    let len = || std::fs::metadata(part).map_or(0, |m| m.len());
    let (mut total, mut fails) = (None, 0u32);
    while total.is_none_or(|t| len() < t) {
        let have = len();
        let why = attempt(client, url, headers, part, have, &mut total, &may_go)
            .await
            .err();
        if len() > have {
            fails = 0;
        } else {
            fails += 1;
            if fails > 8 {
                return Some(why.unwrap_or_else(|| "no progress".into()));
            }
            // "too many" (429) is the server's rest of about a minute; asking sooner only keeps it going
            let ms = if why.as_deref().is_some_and(|w| w.ends_with("answer 429")) {
                RATE_LIMIT_WAIT_MS
            } else {
                1000 * u64::from(fails)
            };
            tokio::time::sleep(Duration::from_millis(ms)).await;
        }
        if let Some(t) = total.filter(|&t| len() < t) {
            say(&format!(
                "going on from {} KB of {}: {}",
                len() / 1024,
                t / 1024,
                why.as_deref().unwrap_or("")
            ));
        }
    }
    (len() == total.unwrap_or(0))
        .then_some(())
        .map_or(Some("longer than said".into()), |_| None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{ServerOptions, TestServer};

    fn query(r: &reqwest::Request, key: &str) -> Option<String> {
        r.url()
            .query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    }

    #[test]
    fn youtube_takes_its_range_in_the_link() {
        let c = http_client();
        let yt = ranged_request(
            &c,
            "https://rr1---sn-x.googlevideo.com/videoplayback?id=1",
            0,
            None,
            &[],
        )
        .build()
        .unwrap();
        assert_eq!(query(&yt, "range").as_deref(), Some("0-"));
        assert!(yt.headers().get("range").is_none());
        let yt2 = ranged_request(
            &c,
            "https://rr1---sn-x.googlevideo.com/videoplayback?id=1&range=5-",
            100,
            Some(199),
            &[],
        )
        .build()
        .unwrap();
        assert_eq!(query(&yt2, "range").as_deref(), Some("100-199"));
        assert_eq!(query(&yt2, "id").as_deref(), Some("1"));
        let ll = ranged_request(
            &c,
            "https://lossless.example/a.flac",
            100,
            None,
            &[("X-A".into(), "b".into())],
        )
        .build()
        .unwrap();
        assert_eq!(ll.headers()["range"], "bytes=100-");
        assert_eq!(ll.headers()["x-a"], "b");
        assert_eq!(query(&ll, "range"), None);
    }

    #[tokio::test]
    async fn a_cut_download_goes_on_from_where_it_got() {
        let data: Vec<u8> = (0..300_000).map(|i| (i % 251) as u8).collect();
        let s = TestServer::with(
            data.clone(),
            ServerOptions {
                cut_first_at: Some(150_000),
                ..Default::default()
            },
        );
        let folder = crate::testutil::TempFolder::new("resume");
        let part = folder.join("a.monochrome.better");
        let got = fetch_resuming(&http_client(), &s.url("/a.flac"), &[], &part, || true, |_| {}).await;
        assert_eq!(got, None);
        assert_eq!(std::fs::read(&part).unwrap(), data);
        assert_eq!(s.ranges(), ["bytes=0-", "bytes=150000-"]);
    }
}
