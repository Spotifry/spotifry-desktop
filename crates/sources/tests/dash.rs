mod common;

use futures_util::StreamExt;
use sources::Http;
use sources::lossless::dash::{FlacFromMp4, flac_stream, parse_dash, save_dash};
use std::sync::Mutex;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A DASH playlist like the add-ons send, with `codecs` and parts under `base`.
fn mpd(base: &str, codecs: &str, timeline: &str) -> String {
    format!(
        r#"<?xml version='1.0' encoding='UTF-8'?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2M55.459S"><Period id="0">
<AdaptationSet contentType="audio" mimeType="audio/mp4"><Representation id="FLAC,44100,16" codecs="{codecs}" bandwidth="1011966" audioSamplingRate="44100">
<SegmentTemplate timescale="44100" initialization="{base}/0.mp4?token=a&amp;info=b" media="{base}/$Number$.mp4?token=a&amp;info=b" startNumber="1">
<SegmentTimeline>{timeline}</SegmentTimeline></SegmentTemplate></Representation></AdaptationSet></Period></MPD>"#
    )
}

const TIMELINE: &str = r#"<S d="176128" r="1"/><S d="164257"/>"#;

fn box_of(kind: &str, payload: &[u8]) -> Vec<u8> {
    let mut v = ((8 + payload.len()) as u32).to_be_bytes().to_vec();
    v.extend_from_slice(kind.as_bytes());
    v.extend_from_slice(payload);
    v
}

/// The FLAC header blocks inside dfLa: STREAMINFO, flagged last, 34 bytes.
fn flac_blocks() -> Vec<u8> {
    [vec![0x80, 0, 0, 34], (0..34).collect::<Vec<u8>>()].concat()
}

fn init_part() -> Vec<u8> {
    let dfla = box_of("dfLa", &[vec![0; 4], flac_blocks()].concat());
    [box_of("ftyp", b"iso6"), box_of("moov", &box_of("trak", &dfla))].concat()
}

fn media_part(n: u32) -> Vec<u8> {
    [
        box_of("moof", &[0; 12]),
        box_of("mdat", format!("frames-{n};").as_bytes()),
    ]
    .concat()
}

fn expected_file() -> Vec<u8> {
    [b"fLaC".to_vec(), flac_blocks(), b"frames-1;frames-2;frames-3;".to_vec()].concat()
}

async fn serve_parts(s: &MockServer, playlist: &str) {
    common::serve(s, "/m.mpd", playlist.to_string()).await;
    common::serve(s, "/a/0.mp4", init_part()).await;
    for n in 1..=3 {
        common::serve(s, &format!("/a/{n}.mp4"), media_part(n)).await;
    }
}

/// Answers 500 to the first `times` requests for `at`.
async fn fail_first(s: &MockServer, at: &str, times: u64) {
    Mock::given(path(at))
        .respond_with(ResponseTemplate::new(500))
        .up_to_n_times(times)
        .with_priority(1)
        .mount(s)
        .await;
}

async fn server() -> MockServer {
    let s = common::mock().await;
    serve_parts(&s, &mpd(&format!("{}/a", s.uri()), "flac", TIMELINE)).await;
    s
}

#[test]
fn reads_a_timeline_with_repeats() {
    let t = parse_dash(
        &mpd(
            "https://cdn.example/x",
            "flac",
            r#"<S d="10" r="2"/><S t="100" d="5"/>"#,
        ),
        "https://add.on/m.mpd",
    )
    .unwrap();
    assert!(t.is_flac());
    assert_eq!(t.bandwidth, 1011966);
    let mut want = vec!["https://cdn.example/x/0.mp4?token=a&info=b".to_string()];
    want.extend((1..=4).map(|i| format!("https://cdn.example/x/{i}.mp4?token=a&info=b")));
    assert_eq!(t.parts, want);
}

#[test]
fn start_number_time_and_relative_links() {
    let xml = r#"<MPD type="static"><Period><AdaptationSet mimeType="audio/mp4"><Representation id="r1" codecs="flac" bandwidth="900000">
        <SegmentTemplate initialization="i-$RepresentationID$.mp4" media="s/$Number%03d$-$Time$.mp4" startNumber="7">
        <SegmentTimeline><S t="50" d="10" r="1"/></SegmentTimeline></SegmentTemplate></Representation></AdaptationSet></Period></MPD>"#;
    assert_eq!(
        parse_dash(xml, "https://h.example/p/m.mpd").unwrap().parts,
        [
            "https://h.example/p/i-r1.mp4",
            "https://h.example/p/s/007-50.mp4",
            "https://h.example/p/s/008-60.mp4"
        ]
    );
}

#[test]
fn a_segment_list_and_the_best_bandwidth() {
    let xml = r#"<MPD type="static"><Period><BaseURL>parts/</BaseURL><AdaptationSet mimeType="audio/mp4">
        <Representation id="lo" codecs="mp4a.40.2" bandwidth="100"><SegmentList><SegmentURL media="lo.mp4"/></SegmentList></Representation>
        <Representation id="hi" codecs="flac" bandwidth="900"><SegmentList><Initialization sourceURL="i.mp4"/>
        <SegmentURL media="1.mp4"/><SegmentURL media="2.mp4"/></SegmentList></Representation></AdaptationSet></Period></MPD>"#;
    let t = parse_dash(xml, "https://h.example/p/m.mpd").unwrap();
    assert!(t.is_flac());
    assert_eq!(
        t.parts,
        [
            "https://h.example/p/parts/i.mp4",
            "https://h.example/p/parts/1.mp4",
            "https://h.example/p/parts/2.mp4"
        ]
    );
}

#[test]
fn lossy_and_unknown_shapes_are_not_taken() {
    assert!(
        !parse_dash(&mpd("https://cdn.example/x", "mp4a.40.2", TIMELINE), "https://a/m.mpd")
            .unwrap()
            .is_flac()
    );
    assert!(
        parse_dash(
            &mpd("https://cdn.example/x", "flac", r#"<S d="10" r="-1"/>"#),
            "https://a/m.mpd"
        )
        .is_none()
    );
    assert!(parse_dash(r#"<MPD type="dynamic"><Period/></MPD>"#, "https://a/m.mpd").is_none());
    assert!(
        parse_dash(
            r#"<!DOCTYPE MPD [<!ENTITY x SYSTEM "file:///etc/passwd">]><MPD>&x;</MPD>"#,
            "https://a/m.mpd"
        )
        .is_none()
    );
    assert!(parse_dash("#EXTM3U", "https://a/m.mpd").is_none());
}

#[test]
fn doctype_is_refused() {
    let xml = format!("<!DOCTYPE MPD>{}", mpd("https://cdn.example/x", "flac", TIMELINE));
    assert!(parse_dash(&xml, "https://a/m.mpd").is_none());
}

#[test]
fn only_web_links_are_taken() {
    let p = |base: &str, url: &str| parse_dash(&mpd(base, "flac", TIMELINE), url);
    assert!(p("file:///data/x", "https://a/m.mpd").is_none());
    assert!(p("content://media/x", "https://a/m.mpd").is_none());
    // plain http parts only from a playlist on the home network
    assert!(p("http://cdn.example/x", "https://a/m.mpd").is_none());
    assert!(p("http://192.168.1.5/x", "http://192.168.1.5/m.mpd").is_some());
    // an add-on out on the internet can't point the app at the home network
    assert!(p("https://192.168.1.1/x", "https://a/m.mpd").is_none());
    assert!(p("https://[fd00::1]/x", "https://a/m.mpd").is_none());
    assert!(p("https://fcbarcelona.example/x", "https://a/m.mpd").is_some());
}

#[tokio::test]
async fn an_oversized_part_is_refused() {
    let s = common::mock().await;
    common::serve(&s, "/m.mpd", mpd(&format!("{}/a", s.uri()), "flac", TIMELINE)).await;
    common::serve(&s, "/a/0.mp4", vec![0u8; 33_000_000]).await;
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x.flac");
    let r = save_dash(&Http::new("0"), &format!("{}/m.mpd", s.uri()), &out, &|| true, &|_| {}).await;
    assert!(r.is_err());
    assert!(!out.exists());
}

#[tokio::test]
async fn joins_the_parts_into_one_flac_file() {
    let s = server().await;
    fail_first(&s, "/a/2.mp4", 1).await; // asked again once
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x.flac");
    let seen = Mutex::new(Vec::new());
    save_dash(&Http::new("0"), &format!("{}/m.mpd", s.uri()), &out, &|| true, &|p| {
        seen.lock().unwrap().push(p)
    })
    .await
    .unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), expected_file());
    let seen = seen.into_inner().unwrap();
    assert_eq!(seen.len(), 4);
    assert_eq!(*seen.last().unwrap(), 1.0);
}

#[tokio::test]
async fn a_part_that_fails_twice_drops_the_file() {
    let s = server().await;
    fail_first(&s, "/a/3.mp4", 2).await;
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x.flac");
    let r = save_dash(&Http::new("0"), &format!("{}/m.mpd", s.uri()), &out, &|| true, &|_| {}).await;
    assert!(r.is_err());
    assert!(!out.exists());
}

#[tokio::test]
async fn waits_while_it_may_not_go() {
    let s = server().await;
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x.flac");
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let may_go = || calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 2;
    save_dash(&Http::new("0"), &format!("{}/m.mpd", s.uri()), &out, &may_go, &|_| {})
        .await
        .unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), expected_file());
}

#[test]
fn not_flac_inside_is_refused() {
    let mut buf = Vec::new();
    let part = [box_of("moov", &box_of("trak", &[0; 20])), media_part(1)].concat();
    assert!(FlacFromMp4::new(&mut buf).add(&part).is_err());
}

#[test]
fn audio_before_the_header_and_cut_boxes_are_errors() {
    let mut buf = Vec::new();
    assert!(FlacFromMp4::new(&mut buf).add(&media_part(1)).is_err());
    let mut cut = init_part();
    cut.truncate(cut.len() - 3);
    assert!(FlacFromMp4::new(&mut buf).add(&cut).is_err());
}

#[test]
fn sixty_four_bit_and_to_the_end_boxes_are_read() {
    let mut mdat = vec![0, 0, 0, 1];
    mdat.extend_from_slice(b"mdat");
    mdat.extend_from_slice(&(16u64 + 3).to_be_bytes());
    mdat.extend_from_slice(b"abc");
    let mut last = vec![0, 0, 0, 0];
    last.extend_from_slice(b"mdat");
    last.extend_from_slice(b"xyz");
    let mut buf = Vec::new();
    let mut f = FlacFromMp4::new(&mut buf);
    f.add(&init_part()).unwrap();
    f.add(&[mdat, last].concat()).unwrap();
    assert!(f.started());
    assert_eq!(buf, [b"fLaC".to_vec(), flac_blocks(), b"abcxyz".to_vec()].concat());
}

#[tokio::test]
async fn flac_stream_yields_the_joined_file() {
    let s = server().await;
    let url = format!("{}/m.mpd", s.uri());
    let got: Vec<u8> = flac_stream(&Http::new("0"), &url)
        .map(|c| c.unwrap().to_vec())
        .concat()
        .await;
    assert!(got.starts_with(b"fLaC"));
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x.flac");
    save_dash(&Http::new("0"), &url, &out, &|| true, &|_| {}).await.unwrap();
    assert_eq!(got, std::fs::read(&out).unwrap());
}

#[tokio::test]
async fn flac_stream_ends_with_an_error_when_the_playlist_is_not_flac() {
    let s = common::mock().await;
    common::serve(&s, "/m.mpd", mpd(&format!("{}/a", s.uri()), "mp4a.40.2", TIMELINE)).await;
    let items: Vec<_> = flac_stream(&Http::new("0"), &format!("{}/m.mpd", s.uri()))
        .collect()
        .await;
    assert_eq!(items.len(), 1);
    assert!(items[0].is_err());
}
