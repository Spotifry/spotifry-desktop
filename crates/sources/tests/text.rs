use model::{Song, SongId};
use sources::text::*;

fn song(title: &str, artist: &str, sec: u32) -> Song {
    Song {
        id: SongId("yt".into()),
        title: title.into(),
        artist: artist.into(),
        duration_sec: sec,
        thumbnail_url: None,
        saved_at: None,
        file_path: None,
        thumb_path: None,
        album: None,
    }
}

fn youtube() -> Song {
    song("Tum Hi Ho", "Arijit Singh", 262)
}

fn same(s: &Song, title: &str, artists: &[&str], album: &str, sec: i64) -> bool {
    let a: Vec<String> = artists.iter().map(|x| x.to_string()).collect();
    is_same_recording(s, title, &a, album, sec)
}

fn ok(s: &Song) -> bool {
    same(s, "Tum Hi Ho", &["Mithoon", "Arijit Singh"], "Aashiqui 2", 262)
}

fn with_title(t: &str) -> Song {
    Song {
        title: t.into(),
        ..youtube()
    }
}

fn with_artist(a: &str) -> Song {
    Song {
        artist: a.into(),
        ..youtube()
    }
}

#[test]
fn the_same_song_matches() {
    assert!(ok(&youtube()));
}

#[test]
fn extras_on_either_side_do_not_matter() {
    for t in [
        "Tum Hi Ho (Official Video)",
        "Tum Hi Ho - Remastered 2011",
        "Tum Hi Ho [2013 Remaster]",
        "Tum Hi Ho (feat. Someone)",
        "Tum Hi Ho ft. Someone",
        "TUM HI HO!",
        "Tum Hi Ho | Official Lyric Video",
    ] {
        assert!(ok(&with_title(t)), "{t}");
    }
    assert!(same(
        &youtube(),
        "Tum Hi Ho (From \"Aashiqui 2\")",
        &["Mithoon", "Arijit Singh"],
        "Aashiqui 2",
        262
    ));
}

#[test]
fn youtube_channel_names_count() {
    assert!(ok(&with_artist("Arijit Singh - Topic")));
    assert!(same(&with_artist("Beyoncé"), "Tum Hi Ho", &["Beyonce"], "A", 262));
    assert!(same(
        &with_artist("Arijit Singh, Mithoon"),
        "Tum Hi Ho",
        &["Arijit Singh"],
        "A",
        262
    ));
}

#[test]
fn other_versions_do_not_match() {
    for t in [
        "Tum Hi Ho (Live)",
        "Tum Hi Ho - Live at Wembley",
        "Tum Hi Ho (Remix)",
        "Tum Hi Ho (Cover)",
        "Tum Hi Ho (Karaoke Version)",
        "Tum Hi Ho (Instrumental)",
        "Tum Hi Ho (Acoustic)",
        "Tum Hi Ho (Nightcore)",
        "Tum Hi Ho (Slowed + Reverb)",
        "Tum Hi Ho Again",
    ] {
        assert!(
            !same(&youtube(), t, &["Mithoon", "Arijit Singh"], "Aashiqui 2", 262),
            "{t}"
        );
    }
    assert!(!ok(&with_title("Tum Hi Ho (Official Live Video)")));
}

#[test]
fn a_plain_title_on_a_cover_album_or_by_a_cover_act_does_not_match() {
    let y = youtube();
    let a = ["Mithoon", "Arijit Singh"];
    assert!(!same(&y, "Tum Hi Ho", &a, "Karaoke Hits Vol. 3", 262));
    assert!(!same(&y, "Tum Hi Ho", &a, "Dolce Remixes", 262));
    assert!(!same(&y, "Tum Hi Ho", &a, "Live at Wembley", 262));
    assert!(!same(&y, "Tum Hi Ho", &["Arijit Singh", "Tribute Stars"], "A", 262));
}

#[test]
fn a_live_song_matches_its_own_live_version() {
    assert!(same(
        &with_title("Tum Hi Ho (Live)"),
        "Tum Hi Ho (Live)",
        &["Mithoon", "Arijit Singh"],
        "Live at Wembley",
        262
    ));
}

#[test]
fn another_artist_does_not_match() {
    let y = youtube();
    assert!(!same(&y, "Tum Hi Ho", &["Nxsser"], "A", 262));
    assert!(!same(&y, "Tum Hi Ho", &[], "A", 262));
    assert!(!ok(&with_artist("Arijit")));
}

#[test]
fn more_version_words_do_not_match() {
    let a = ["Mithoon", "Arijit Singh"];
    for w in [
        "Extended",
        "Radio",
        "Club",
        "Dub",
        "Piano",
        "Orchestral",
        "Mashup",
        "Bootleg",
        "Session",
    ] {
        assert!(!same(&youtube(), &format!("Tum Hi Ho ({w})"), &a, "A", 262), "{w}");
        assert!(
            !same(&youtube(), "Tum Hi Ho", &a, &format!("{w} Collection"), 262),
            "{w}"
        );
    }
}

#[test]
fn with_someone_is_the_same_song_but_with_an_orchestra_is_not() {
    assert!(ok(&with_title("Tum Hi Ho (with Someone)")));
    assert!(!ok(&with_title("Tum Hi Ho (with Orchestra)")));
}

#[test]
fn artist_in_front_of_the_title_is_dropped() {
    for t in [
        "Arijit Singh - Tum Hi Ho",
        "Arijit Singh, Mithoon - Tum Hi Ho (Lyric Video)",
        "Mithoon - Tum Hi Ho (Official Audio)",
    ] {
        assert!(ok(&with_title(t)), "{t}");
    }
    assert!(!ok(&with_title("Nxsser - Tum Hi Ho")));
    assert!(!ok(&with_title("Tum Hi Ho - Arijit Singh Live")));
}

#[test]
fn video_words_next_to_a_version_are_dropped() {
    let a = ["Mithoon", "Arijit Singh"];
    assert!(same(
        &with_title("Arijit Singh - Tum Hi Ho (Remix / Lyric Video)"),
        "Tum Hi Ho - Remix",
        &a,
        "A",
        262
    ));
    assert!(same(
        &with_title("Tum Hi Ho (Official Remix Video)"),
        "Tum Hi Ho - Remix",
        &a,
        "A",
        262
    ));
    assert!(!ok(&with_title("Tum Hi Ho (Remix / Lyric Video)")));
}

#[test]
fn more_youtube_extras_are_dropped() {
    for t in [
        "Tum Hi Ho (Audio)",
        "Tum Hi Ho [Official Music Video]",
        "Tum Hi Ho (Lyrics Video)",
        "Tum Hi Ho [MV]",
        "Tum Hi Ho (HD)",
    ] {
        assert!(ok(&with_title(t)), "{t}");
    }
    assert!(!ok(&with_title("Tum Hi Ho (8D Audio)")));
}

#[test]
fn vevo_channels_count() {
    assert!(ok(&with_artist("ArijitSinghVEVO")));
    assert!(ok(&with_artist("Arijit Singh VEVO")));
}

#[test]
fn hindi_titles_keep_their_vowels() {
    let a = ["Mithoon", "Arijit Singh"];
    let hindi = with_title("तुम ही हो");
    assert!(same(&hindi, "तुम ही हो", &a, "A", 262));
    assert!(!same(&hindi, "तम ह ह", &a, "A", 262));
    assert!(!same(&with_title("राम"), "रम", &a, "A", 262));
}

#[test]
fn hindi_marks_are_kept() {
    assert_ne!(plain("तुम ही हो"), plain("तम ह ह"));
}

#[test]
fn three_seconds_apart_is_the_limit() {
    let y = youtube();
    let a = ["Mithoon", "Arijit Singh"];
    for (sec, want) in [(265, true), (259, true), (266, false), (267, false), (258, false)] {
        assert_eq!(same(&y, "Tum Hi Ho", &a, "A", sec), want, "{sec}");
    }
}

#[test]
fn nothing_known_does_not_match() {
    let a = ["Mithoon", "Arijit Singh"];
    assert!(!ok(&Song {
        duration_sec: 0,
        ..youtube()
    }));
    assert!(!same(&with_title(""), "", &a, "A", 262));
    let s = song("Shape of You", "Ed Sheeran", 234);
    assert!(!same(&s, "Shape Of You", &["LuxeBeats"], "Shape Of You", 192));
}

#[test]
fn search_title_and_artist_names() {
    assert_eq!(
        search_title(&with_title("Arijit Singh - Tum Hi Ho (Official Video)")),
        "tum hi ho"
    );
    let n = artist_names("Arijit Singh feat. Mithoon & A/B");
    assert_eq!(
        n,
        ["arijitsingh", "mithoon", "a", "b"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    );
}

#[test]
fn words_are_lowercase_runs_of_three_or_more() {
    let w = words("Indila - Love, ok 22 Story");
    assert_eq!(w, ["indila", "love", "story"].iter().map(|s| s.to_string()).collect());
}

#[test]
fn entities() {
    assert_eq!(
        plain_text("Tum Hi Ho (From &quot;Aashiqui 2&quot;)"),
        "Tum Hi Ho (From \"Aashiqui 2\")"
    );
    assert_eq!(plain_text("Love &amp; Hits"), "Love & Hits");
    assert_eq!(plain_text("Don&#039;t"), "Don't");
    assert_eq!(plain_text("Don&#x27;t"), "Don't");
    assert_eq!(plain_text("<b>Bold</b>"), "Bold");
    assert_eq!(plain_text("a &madeup; b"), "a &madeup; b");
    assert_eq!(decode_entities("&amp;lt;"), "&lt;");
}

#[test]
fn web_codes_become_their_characters() {
    assert_eq!(
        decode_entities("don&#x27;t &#39;bout &quot;me&quot; &amp; you &lt;3 &#233;"),
        "don't 'bout \"me\" & you <3 é"
    );
    assert_eq!(decode_entities("a &bogus; b &#xZZ; c"), "a &bogus; b &#xZZ; c");
}

#[test]
fn satru_is_not_satru_2() {
    assert!(!nearly_same_title("Satru", "Satru 2"));
    assert!(nearly_same_title("Satru", "Satruu"));
}

#[test]
fn channel_labels_come_off_the_artist() {
    assert_eq!(artist_for_lyrics("Nella Kharisma Official"), "Nella Kharisma");
    assert_eq!(artist_for_lyrics("AronChupa VEVO"), "AronChupa");
    assert_eq!(artist_for_lyrics("Indila - Topic"), "Indila");
    assert_eq!(artist_for_lyrics("Official"), "Official");
}

#[test]
fn upload_packaging_comes_off_the_title() {
    assert_eq!(
        title_for_lyrics("Konco Mesra (Official Music Video)", "Nella Kharisma"),
        "Konco Mesra"
    );
    assert_eq!(title_for_lyrics("Dracula (feat. JENNIE)", "Tame Impala"), "Dracula");
    assert_eq!(
        title_for_lyrics(
            "AronChupa, Little Sis Nora - I'm an Albatraoz | OFFICIAL VIDEO",
            "AronChupa & Little Sis Nora"
        ),
        "I'm an Albatraoz"
    );
}

#[test]
fn another_recording_keeps_its_name() {
    assert_eq!(title_for_lyrics("Song (Remix) [HD]", "Artist"), "Song (Remix)");
    assert_eq!(title_for_lyrics("Song (Live)", "Artist"), "Song (Live)");
    assert_eq!(title_for_lyrics("Love - Remix", "Someone Else"), "Love - Remix");
    assert_eq!(title_for_lyrics("(Official Video)", "Artist"), "(Official Video)");
}

#[test]
fn artist_in_title_from_a_fan_channel() {
    assert_eq!(
        artist_in_title("Mac Miller - Cinderella (Lyrics) ft. Ty Dolla $ign", "SLOWED"),
        Some(("Cinderella".to_string(), "Mac Miller".to_string()))
    );
    assert_eq!(artist_in_title("Mac Miller - Cinderella", "Mac Miller"), None);
    assert_eq!(artist_in_title("Negoro Angin", "Muslih Fvnky"), None);
}

#[test]
fn a_feat_in_the_artist_part_keeps_the_song_name() {
    assert_eq!(
        title_for_lyrics(
            "DENNY CAKNAN feat. GUYON WATON - WIDODARI (Official Music Video)",
            "DENNY CAKNAN"
        ),
        "WIDODARI"
    );
    assert_eq!(
        title_for_lyrics(
            "Denny Caknan - Kalih Welasku (Official Music Video) #albumkalihwelasku",
            "DENNY CAKNAN"
        ),
        "Kalih Welasku"
    );
    assert_eq!(title_for_lyrics("Satru feat. Happy Asmara", "Denny Caknan"), "Satru");
    assert_eq!(
        title_for_lyrics("KISINAN 2 - MASDDDHO (OFFICIAL MUSIC VIDEO)", "MASDDDHO"),
        "KISINAN 2"
    );
}

#[test]
fn artist_dash_song() {
    assert_eq!(
        title_for_lyrics("DENNY CAKNAN - SATRU (Official Music Video)", "Denny Caknan"),
        "SATRU"
    );
}
