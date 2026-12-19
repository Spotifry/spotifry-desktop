use base64::Engine;
use flate2::{Compression, write::ZlibEncoder};
use serde_json::{Value, json};
use sources::lyrics::*;
use std::io::Write;

fn texts(lines: &[LyricLine]) -> Vec<&str> {
    lines.iter().map(|l| l.text.as_str()).collect()
}

#[test]
fn reads_timed_lines_and_drops_empty_ones() {
    let lines = parse_lrc("[00:04.44]Easy come\n[00:08.30] Easy go\n[00:10.00]\n[01:02.5]Last");
    assert_eq!(
        lines.iter().map(|l| l.at_ms).collect::<Vec<_>>(),
        [4_440, 8_300, 62_500]
    );
    assert_eq!(lines[1].text, "Easy go");
    assert_eq!(index_at(&lines, 1_000), -1);
    assert_eq!(index_at(&lines, 9_000), 1);
    assert_eq!(index_at(&lines, 4_440), 0);
}

#[test]
fn instrumental_or_empty_has_no_lyrics() {
    assert_eq!(from_entry(&json!({"instrumental": true, "plainLyrics": "la"})), None);
    assert_eq!(from_entry(&json!({"syncedLyrics": null, "plainLyrics": null})), None);
    assert!(
        matches!(from_entry(&json!({"syncedLyrics": null, "plainLyrics": "a\n\nb"})), Some(Lyrics::Plain(l)) if l == ["a", "b"])
    );
    assert!(
        matches!(from_entry(&json!({"syncedLyrics": "[00:01.00]x"})), Some(Lyrics::Timed { from, .. }) if from == "LRCLIB")
    );
}

const TTML: &str = concat!(
    r#"<tt xmlns="http://www.w3.org/ns/ttml" itunes:timing="Word"><head></head><body dur="4:11.668">"#,
    r#"<div begin="9.147" end="20.0"><p begin="9.147" end="15.034" ttm:agent="v2"><span begin="9.147" end="10.363">I,</span> "#,
    r#"<span begin="11.520" end="11.899">I</span> <span begin="17.603" end="18.155">say</span> <span begin="18.155" end="18.393">good</span>"#,
    r#"<span begin="18.393" end="19.844">bye</span><span ttm:role="x-bg"><span begin="19.0" end="19.5">(ooh)</span></span></p>"#,
    r#"<p begin="1:02.5" end="1:05.0">Rock &amp; roll</p></div></body></tt>"#
);

#[test]
fn reads_word_times_from_apple_lyrics() {
    let lines = parse_ttml(TTML);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].at_ms, 9_147);
    assert_eq!(lines[0].text, "I, I say goodbye");
    assert_eq!(
        lines[0].words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(),
        ["I, ", "I ", "say ", "good", "bye"]
    );
    assert_eq!(lines[0].words.last().unwrap().start_ms, 18_393);
    assert_eq!(lines[1].at_ms, 62_500);
    assert_eq!(lines[1].text, "Rock & roll");
    assert!(lines[1].words.is_empty());
    assert!(parse_ttml("no body here").is_empty());
}

#[test]
fn clock_reads_every_form() {
    assert_eq!(clock("1:02.345"), Some(62_345));
    assert_eq!(clock("62.345"), Some(62_345));
    assert_eq!(clock("1:01:02.3"), Some(3_662_300));
    assert_eq!(clock("x"), None);
}

#[test]
fn unison_entry_shapes() {
    assert_eq!(unison_lines("la la", "lrc", "plain"), None);
    assert_eq!(unison_lines("", "lrc", "linesync"), None);
    assert_eq!(
        unison_lines("[00:01.00]a\n[00:02.00]b", "lrc", "linesync")
            .unwrap()
            .len(),
        2
    );
    assert_eq!(unison_lines(TTML, "TTML", "wordsync").unwrap().len(), 2);
}

#[test]
fn qq_karaoke_lines_keep_words_and_drop_credits() {
    let raw = "<Lyric_1 LyricType=\"1\" LyricContent=\"[ti:Here]\n[0,1660]Here(0,75) (75,75)-(525,75) (600,75)Alessia(675,75)\n\
        [1660,1660]Lyrics(1660,47) (1707,47)by(1754,47)：(1801,47)Someone(1848,47)\n\
        [4984,1956]I (4984,178)guess (5162,167)right (5329,167)\n\"/>";
    let lines = parse_qrc(raw);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, "I guess right");
    assert_eq!(
        lines[0].words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(),
        ["I ", "guess ", "right "]
    );
    assert_eq!(lines[0].words[1].start_ms, 5_162);
}

#[test]
fn qq_lyrics_go_on_past_a_quote_mark() {
    let raw = "<Lyric_1 LyricContent=\"[33860,2820]Beggin' (33860,690)please (34550,880)\"stay (35430,440)with (35870,300)me\"(36170,510)\n\
        [38670,4680]But (38670,310)honestly(38980,1060)\n\"/>";
    assert_eq!(
        texts(&parse_qrc(raw)),
        ["Beggin' please \"stay with me\"", "But honestly"]
    );
}

#[test]
fn qq_plain_lrc_inside_the_wrapper_is_line_timed() {
    let lines = parse_qrc("<Lyric_1 LyricContent=\"[00:01.00]hello\n[00:02.00]world\"/>");
    assert_eq!(texts(&lines), ["hello", "world"]);
}

#[test]
fn reads_simpmusic_words_and_drops_tags() {
    let raw = "[00:27.39] <00:27.39>I <00:27.54>been <00:27.74>tryna <00:28.07>call\n[00:30.18] {agent:v2} <00:30.18>I've <00:30.39>been {bg}<00:30.64>on\n[00:31.00]\nnot a line";
    let lines = parse_rich_sync(raw);
    assert_eq!(lines.iter().map(|l| l.at_ms).collect::<Vec<_>>(), [27_390, 30_180]);
    assert_eq!(lines[0].text, "I been tryna call");
    assert_eq!(
        lines[0].words.iter().map(|w| w.start_ms).collect::<Vec<_>>(),
        [27_390, 27_540, 27_740, 28_070]
    );
    assert_eq!(lines[0].words[0].end_ms, 27_540);
    assert_eq!(lines[0].words[3].end_ms, 30_180);
    assert_eq!(lines[1].text, "I've been on");
    assert_eq!(lines[1].words[0].start_ms, 30_180);
}

#[test]
fn simpmusic_keeps_a_space_that_comes_as_its_own_blank_tag() {
    let raw = "[00:50.38] <00:50.38>It's<00:50.42> <00:50.55>late<00:50.81> <00:50.88>at<00:51.00> <00:51.16>night";
    let lines = parse_rich_sync(raw);
    let line = &lines[0];
    assert_eq!(line.text, "It's late at night");
    assert_eq!(
        line.words.iter().map(|w| w.start_ms).collect::<Vec<_>>(),
        [50_380, 50_550, 50_880, 51_160]
    );
    assert_eq!(line.words[0].text, "It's ");
}

#[test]
fn simpmusic_picks_the_entry_nearest_in_length_and_never_beyond_three_seconds() {
    let a = json!({"durationSeconds": 240, "richSyncLyrics": "[00:01.00] <00:01.00>wrong <00:01.50>cut"});
    let b = json!({"durationSeconds": 201, "richSyncLyrics": "[00:02.00] <00:02.00>right <00:02.50>cut"});
    assert_eq!(simpmusic_lines(&json!([a, b]), 200).unwrap()[0].text, "right cut");
    assert_eq!(simpmusic_lines(&json!([a]), 200), None);
    assert_eq!(
        simpmusic_lines(
            &json!([{"durationSeconds": 200, "syncedLyrics": "[00:01.00]line only"}]),
            200
        ),
        None
    );
}

#[test]
fn reads_netease_words_and_drops_credit_lines() {
    let raw = "{\"t\":0,\"c\":[{\"tx\":\"meta\"}]}\n[0,1000](0,1000,0)作词 : Someone\n[1000,1000](1000,1000,0)Lyrics by: Other\n\
        [22720,4620](22720,270,0)what (22990,180,0)you (23170,600,0)want (23770,210,0)me\n[30340,3300](30340,510,0)Don't (30850,240,0)know";
    let lines = parse_yrc(raw);
    assert_eq!(texts(&lines), ["what you want me", "Don't know"]);
    assert_eq!(
        lines[0].words.iter().map(|w| w.start_ms).collect::<Vec<_>>(),
        [22_720, 22_990, 23_170, 23_770]
    );
    assert_eq!(lines[0].words[0].end_ms, 22_990);
    assert_eq!(lines[0].words[0].text, "what ");
}

fn dz_line(words: &[(i64, &str)]) -> Value {
    json!({"words": words.iter().map(|(t, w)| json!({"start": t, "end": t + 100, "word": w})).collect::<Vec<_>>()})
}

#[test]
fn deezer_words_get_their_spaces_back() {
    let lines = json!([
        dz_line(&[(1000, "Hey"), (1200, ","), (1400, "you")]),
        dz_line(&[(5000, "夜"), (5100, "曲"), (5200, "(oh)")])
    ]);
    let out = deezer_lines(&lines, 200);
    assert_eq!(out[0].text, "Hey, you");
    assert_eq!(out[1].text, "夜曲 (oh)");
    assert_eq!(
        out[0].words.iter().map(|w| w.text.trim()).collect::<Vec<_>>(),
        ["Hey", ",", "you"]
    );
}

#[test]
fn no_space_between_han_words() {
    assert!(!space_between("你", "好"));
    assert!(space_between("hello", "world"));
    assert!(space_between("don't", "know"));
    assert!(!space_between("know", ","));
    assert!(!space_between("know", "!"));
    assert!(!space_between("(", "oh"));
    assert!(!space_between("", "x"));
}

#[test]
fn deezer_lyrics_that_run_far_past_the_song_are_another_version() {
    let w = json!([{"words": [{"start": 460_000, "end": 466_000, "word": "gone"}]}]);
    assert!(deezer_lines(&w, 393).is_empty());
    assert_eq!(deezer_lines(&w, 466).len(), 1);
}

#[test]
fn lastwave_keeps_words_and_leaves_out_background_singing() {
    let lines = json!([
        {"start": 1000, "end": 3000, "text": " Hello world ", "words": [{"start": 1000, "end": 1500, "text": "Hello "}, {"start": 1500, "text": "world"}]},
        {"start": 4000, "text": "(ooh)", "isBg": true},
        {"start": 5000, "text": "   "}
    ]);
    let out = lastwave_lines(&lines);
    assert_eq!(texts(&out), ["Hello world"]);
    assert_eq!(out[0].words[0].end_ms, 1_500);
    assert_eq!(out[0].words[1].end_ms, 3_000);
}

#[test]
fn youtube_timed_and_plain() {
    let timed = r#"{"a":[{"timedLyricsData":[{"lyricLine":"one","cueRange":{"startTimeMilliseconds":"1500"}},{"lyricLine":"x"}]}]}"#;
    assert_eq!(
        youtube_timed(timed),
        Some(vec![LyricLine {
            at_ms: 1_500,
            text: "one".into(),
            words: vec![]
        }])
    );
    assert_eq!(youtube_timed("{}"), None);
    assert_eq!(youtube_timed("not json"), None);
    let plain = r#"{"x":{"musicDescriptionShelfRenderer":{"description":{"runs":[{"text":"a\nb"},{"text":"\nc"}]}}}}"#;
    assert_eq!(youtube_plain(plain), Some(vec!["a".into(), "b".into(), "c".into()]));
    assert_eq!(
        youtube_plain(r#"{"musicDescriptionShelfRenderer":{"description":{"runs":[{"text":" \n "}]}}}"#),
        None
    );
}

#[test]
fn entities_decoded_once() {
    let cleaned = Lyrics::Plain(vec!["Don&#x27;t &amp;amp;".into()]).cleaned();
    assert_eq!(cleaned, Lyrics::Plain(vec!["Don't &amp;".into()]));
    let timed = Lyrics::Timed {
        lines: vec![LyricLine {
            at_ms: 0,
            text: "it&#x27;s".into(),
            words: vec![LyricWord {
                start_ms: 0,
                end_ms: 1,
                text: "it&#x27;s".into(),
            }],
        }],
        from: "X".into(),
    }
    .cleaned();
    let Lyrics::Timed { lines, .. } = timed else { panic!() };
    assert_eq!(
        (lines[0].text.as_str(), lines[0].words[0].text.as_str()),
        ("it's", "it's")
    );
}

#[test]
fn source_order() {
    assert_eq!(
        LYRICS_SOURCES,
        [
            "BetterLyrics",
            "lrc.red",
            "QQ Music",
            "Lastwave",
            "YouTube Music",
            "Unison",
            "SimpMusic",
            "NetEase",
            "Deezer",
            "KuGou",
            "LRCLIB"
        ]
    );
}

#[test]
fn saved_order_made_whole() {
    let saved = ["KuGou", "nope", "LRCLIB", "KuGou"].map(String::from);
    let o = lyrics_order(&saved);
    assert_eq!(&o[..3], ["KuGou", "BetterLyrics", "lrc.red"]);
    assert_eq!(o.len(), 11);
    assert_eq!(o.last(), Some(&"LRCLIB"));
}

#[test]
fn kind_and_untimed() {
    let timed = Lyrics::Timed {
        lines: parse_ttml(TTML),
        from: "lrc.red".into(),
    };
    assert_eq!(timed.kind(), LyricsKind::Word);
    let by_line = Lyrics::Timed {
        lines: parse_lrc("[00:01.00]a"),
        from: "LRCLIB".into(),
    };
    assert_eq!(by_line.kind(), LyricsKind::Line);
    assert_eq!(by_line.untimed(), Lyrics::Plain(vec!["a".into()]));
    assert_eq!(Lyrics::Plain(vec![]).kind(), LyricsKind::Plain);
}

const KEY: [u8; 16] = [
    0x40, 0x47, 0x61, 0x77, 0x5e, 0x32, 0x74, 0x47, 0x51, 0x36, 0x31, 0x2d, 0xce, 0xd2, 0x6e, 0x69,
];

fn krc_file(text: &str) -> String {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
    z.write_all(text.as_bytes()).unwrap();
    let mut raw = b"krc1".to_vec();
    raw.extend(z.finish().unwrap().iter().enumerate().map(|(i, b)| b ^ KEY[i % 16]));
    base64::engine::general_purpose::STANDARD.encode(raw)
}

#[test]
fn krc_decodes() {
    let text = "\u{FEFF}[ti:Song]\n[0,2000]<0,500,0>Song <500,500,0>- <1000,900,0>Artist\n[3000,1000]<0,400,0>Hel<400,600,0>lo\n[5000,800]<0,800,0>作词：X";
    let file = krc_file(text);
    let decoded = decode_krc(&file).unwrap();
    assert_eq!(decoded, &text[3..]);
    // line breaks inside the base64 are skipped
    assert_eq!(
        decode_krc(&format!("{}\r\n{}", &file[..8], &file[8..])).unwrap(),
        decoded
    );
    assert_eq!(decode_krc("!!"), None);

    let lines = parse_krc(&decoded).unwrap();
    assert_eq!(texts(&lines), ["Hello"]);
    assert_eq!(lines[0].words[1].start_ms, 3_400);
    assert_eq!(lines[0].words[1].end_ms, 4_000);
}

#[test]
fn kugou_lrc_drops_credits_and_pure_music_notice() {
    let lrc = "[00:00.50]Song - Artist\n[00:01.00]作词：X\n[00:05.00]Real line\n[04:00.00]制作人：Y";
    assert_eq!(texts(&kugou_lines(lrc).unwrap()), ["Real line"]);
    assert_eq!(kugou_lines("[00:01.00]纯音乐，请欣赏"), None);
    assert_eq!(kugou_lines(""), None);
}

#[test]
fn other_edition_names_a_version_the_song_is_not() {
    assert!(other_edition("[ti:Song (Live)]\n[00:01.00]x", "Song"));
    assert!(!other_edition("[ti:Song (Live)]\n[00:01.00]x", "Song (Live)"));
    assert!(!other_edition("[ti:Song]\n[00:01.00]x", "Song"));
    assert!(!other_edition("[00:01.00]x", "Song"));
}
