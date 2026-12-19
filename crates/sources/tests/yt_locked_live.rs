//! Live: `cargo test -p sources --test yt_locked_live -- --ignored --nocapture`. Talks to YouTube.

use sources::Http;
use sources::youtube::YouTube;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "talks to youtube"]
async fn locked_link_plays() {
    let dir = std::env::var("YT_DATA").map_or_else(|_| std::env::temp_dir().join("yt-live"), Into::into);
    let yt = YouTube::new(
        Http::new("test"),
        "https://music.youtube.com",
        "https://www.youtube.com",
        dir,
    );
    for id in ["dQw4w9WgXcQ", "kJQP7kiw5Fk", "fJ9rUzIMcZQ", "hTWKbfoikeg"] {
        let t = std::time::Instant::now();
        let s = yt.resolve_ciphered(id, false).await;
        eprintln!("{id}: {:?} {:?}", t.elapsed(), s.as_ref().map(|s| (&s.mime, s.bitrate)));
        assert!(s.is_ok() || matches!(s, Err(sources::SourceError::Refused(_))));
    }
}
