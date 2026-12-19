use platform::{NowPlaying, links};

#[test]
fn links_agree() {
    let repo = links::REPO_PAGE.trim_start_matches("https://github.com/");
    assert_eq!(
        links::TRUSTED_DOWNLOADS,
        format!("https://github.com/{repo}/releases/download/")
    );
    assert_eq!(links::DISCORD_APP_ID, "1575113956924588182");
}

#[test]
fn now_playing_default_is_empty() {
    let n = NowPlaying::default();
    assert!(n.song.is_none() && !n.wants_play && n.up_next.is_empty());
}
