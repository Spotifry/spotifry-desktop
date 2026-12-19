//! Records one live answer for `tests/fixtures/`. Dev only, never run in CI.
//! `cargo run -p sources --example record -- <kind> <args...> > tests/fixtures/<name>`

use sources::{BROWSER_AGENT, Http};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let kind = args.first().map(String::as_str).unwrap_or("");
    let rest = &args[args.len().min(1)..];
    match kind {
        "get" => match rest.first() {
            Some(url) => print!("{}", get(url).await),
            None => eprintln!("usage: get <url>"),
        },
        // Each kind is filled by the task that adds its request function.
        "yt-search" | "yt-suggest" => print!("{}", innertube(kind, rest).await),
        "yt-browse" => print!("{}", browse(rest).await),
        "yt-next" => print!("{}", next(rest).await),
        "yt-player" | "yt-basejs" => {
            eprintln!("{kind}: not yet")
        }
        _ => eprintln!(
            "kinds: yt-search <type> <query>, yt-suggest <query>, yt-browse <browseId>, \
             yt-next <videoId> [playlistId], yt-player <client> <videoId>, yt-basejs, get <url>"
        ),
    }
}

async fn innertube(kind: &str, args: &[String]) -> String {
    use sources::SearchType::*;
    use sources::youtube::{InnerTube, WEB_REMIX, YouTube};
    let http = Http::new(env!("CARGO_PKG_VERSION"));
    let tube = InnerTube::new(http, "https://music.youtube.com", "https://www.youtube.com");
    let (endpoint, body) = if kind == "yt-suggest" {
        ("music/get_search_suggestions", serde_json::json!({"input": args[0]}))
    } else {
        let t = match args[0].as_str() {
            "songs" => Songs,
            "videos" => Videos,
            "albums" => Albums,
            "artists" => Artists,
            _ => Playlists,
        };
        (
            "search",
            serde_json::json!({"query": args[1], "params": YouTube::search_params(t)}),
        )
    };
    let json = tube.post(endpoint, &WEB_REMIX, body).await.expect("request failed");
    json.0.to_string()
}

/// `yt-browse <browseId>` or `yt-browse <ctoken> continue`.
async fn browse(args: &[String]) -> String {
    use sources::youtube::{InnerTube, WEB_REMIX};
    let tube = InnerTube::new(
        Http::new(env!("CARGO_PKG_VERSION")),
        "https://music.youtube.com",
        "https://www.youtube.com",
    );
    let (endpoint, body) = if args.get(1).is_some() {
        (
            format!("browse?ctoken={0}&continuation={0}&type=next", args[0]),
            serde_json::json!({}),
        )
    } else {
        ("browse".to_string(), serde_json::json!({"browseId": args[0]}))
    };
    tube.post(&endpoint, &WEB_REMIX, body)
        .await
        .expect("request failed")
        .0
        .to_string()
}

/// `yt-next <videoId> [playlistId]`.
async fn next(args: &[String]) -> String {
    use sources::youtube::{InnerTube, WEB_REMIX};
    let tube = InnerTube::new(
        Http::new(env!("CARGO_PKG_VERSION")),
        "https://music.youtube.com",
        "https://www.youtube.com",
    );
    let mut body = serde_json::json!({"videoId": args[0], "isAudioOnly": true});
    if let Some(list) = args.get(1) {
        body["playlistId"] = serde_json::json!(list);
    }
    tube.post("next", &WEB_REMIX, body)
        .await
        .expect("request failed")
        .0
        .to_string()
}

async fn get(url: &str) -> String {
    let http = Http::new(env!("CARGO_PKG_VERSION"));
    let resp = http
        .client()
        .get(url)
        .header("User-Agent", BROWSER_AGENT)
        .send()
        .await
        .expect("request failed");
    Http::text_capped(resp, 20_000_000).await.expect("bad answer")
}
