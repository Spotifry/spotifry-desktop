mod common;
use common::fixture;
use sources::autoeq::*;
use sources::{Http, SourceError};
use std::path::Path;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

const L1: &str = "- [Sony WH-1000XM5](./Rtings/Bruel%20%26%20Kjaer%205128%20over-ear/Sony%20WH-1000XM5) by Rtings on Bruel & Kjaer 5128";
const L2: &str = "- [Sennheiser HD 600](./oratory1990/over-ear/Sennheiser%20HD%20600) by oratory1990";

fn source(dir: &Path, base: &str, min: usize) -> AutoEqSource {
    AutoEqSource::new(Http::new("test"), dir.to_path_buf(), base.to_string(), min)
}

fn age(file: &Path) {
    let f = std::fs::File::options().write(true).open(file).unwrap();
    f.set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
}

fn entry(p: &str) -> AutoEqEntry {
    AutoEqEntry {
        name: "x".into(),
        source: "y".into(),
        rig: None,
        path: p.into(),
    }
}

#[test]
fn crinacle_is_left_out_and_labels_read_well() {
    let all = parse_autoeq_index(&fixture("autoeq-index.md"));
    assert!(all.len() > 800);
    assert!(all.iter().all(|e| e.source != "crinacle"));
    let hd = all.iter().find(|e| e.name == "Sennheiser HD 600").unwrap();
    assert_eq!(hd.source_label(), "oratory1990");
    assert_eq!(hd.path, "oratory1990/over-ear/Sennheiser HD 600");
    let rig = parse_autoeq_index("- [A](./oratory1990/GRAS%2043AG-7/A) by oratory1990 on GRAS 43AG-7");
    assert_eq!(rig[0].source_label(), "oratory1990 \u{b7} GRAS 43AG-7");
}

#[test]
fn names_with_brackets_parse() {
    let e = parse_autoeq_index("- [Foo [Bar] (2)](./Rtings/over-ear/Foo%20%5BBar%5D%20(2)) by Rtings");
    assert_eq!(e[0].name, "Foo [Bar] (2)");
    assert_eq!(e[0].path, "Rtings/over-ear/Foo [Bar] (2)");
}

#[test]
fn search_ignores_punctuation_and_puts_starts_first() {
    let all = parse_autoeq_index(&fixture("autoeq-index.md"));
    assert!(
        search_autoeq(&all, "wh1000")
            .iter()
            .any(|e| e.name == "Sony WH-1000XM5")
    );
    let e = |n: &str| AutoEqEntry {
        name: n.into(),
        source: "s".into(),
        rig: None,
        path: n.into(),
    };
    let list = [e("Fake XHD600"), e("Sennheiser HD 600"), e("HD 600 Pro")];
    let hits = search_autoeq(&list, "hd600");
    assert_eq!(
        hits.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(),
        ["Sennheiser HD 600", "HD 600 Pro", "Fake XHD600"]
    );
    assert!(search_autoeq(&list, "  ").is_empty());
}

#[test]
fn percent_decode_keeps_plus() {
    assert_eq!(percent_decode("a%20b+c%26"), "a b+c&");
    assert_eq!(percent_decode("caf%C3%A9"), "caf\u{e9}");
    assert_eq!(percent_decode("100%"), "100%");
}

#[test]
fn csv_reads_the_three_columns() {
    let c = parse_autoeq_csv(&fixture("autoeq-hd600.csv")).unwrap();
    assert_eq!(c.hz.len(), 35);
    assert_eq!((c.hz[0], c.raw[0], c.target[0]), (20.0, -7.88, 3.43));
    assert!(matches!(
        parse_autoeq_csv("<html>nope</html>"),
        Err(SourceError::Parse(_))
    ));
}

#[tokio::test]
async fn the_list_is_saved_and_used_offline() {
    let s = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    Mock::given(path("/results/INDEX.md"))
        .respond_with(ResponseTemplate::new(200).set_body_string(L1))
        .expect(1)
        .mount(&s)
        .await;
    let base = format!("{}/results", s.uri());
    assert_eq!(
        source(dir.path(), &base, 1).index().await.unwrap()[0].name,
        "Sony WH-1000XM5"
    );
    // fresh: no second request (expect(1) checks on drop)
    assert_eq!(source(dir.path(), &base, 1).index().await.unwrap().len(), 1);
    // stale and offline: the saved list
    age(&dir.path().join("INDEX.md"));
    drop(s);
    let gone = "http://127.0.0.1:1/results";
    assert_eq!(source(dir.path(), gone, 1).index().await.unwrap().len(), 1);
}

#[tokio::test]
async fn offline_without_a_saved_list_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        source(dir.path(), "http://127.0.0.1:1/results", 1)
            .index()
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_stale_list_is_replaced_through_the_part_file() {
    let s = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("INDEX.md");
    std::fs::write(&file, L1).unwrap();
    age(&file);
    let both = format!("{L1}\n{L2}");
    Mock::given(path("/results/INDEX.md"))
        .respond_with(ResponseTemplate::new(200).set_body_string(both.clone()))
        .mount(&s)
        .await;
    assert_eq!(
        source(dir.path(), &format!("{}/results", s.uri()), 1)
            .index()
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), both);
    assert!(!dir.path().join("INDEX.md.part").exists());
}

#[tokio::test]
async fn a_damaged_list_is_refused_and_never_replaces_a_good_one() {
    let s = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    Mock::given(path("/results/INDEX.md"))
        .respond_with(ResponseTemplate::new(200).set_body_string(L1))
        .mount(&s)
        .await;
    let base = format!("{}/results", s.uri());
    match source(dir.path(), &base, 1000).index().await {
        Err(SourceError::Parse(m)) => assert_eq!(m, "The headphone list came back damaged"),
        other => panic!("{other:?}"),
    }
    let file = dir.path().join("INDEX.md");
    std::fs::write(&file, format!("{L1}\n{L2}")).unwrap();
    age(&file);
    assert_eq!(source(dir.path(), &base, 2).index().await.unwrap().len(), 2);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{L1}\n{L2}"));
}

#[tokio::test]
async fn a_curve_is_asked_for_by_its_encoded_path() {
    let s = MockServer::start().await;
    Mock::given(path(
        "/results/Rtings/Bruel%20&%20Kjaer%205128%20over-ear/Sony%20WH-1000XM5/Sony%20WH-1000XM5.csv",
    ))
    .respond_with(ResponseTemplate::new(200).set_body_string(fixture("autoeq-hd600.csv")))
    .expect(1)
    .mount(&s)
    .await;
    let dir = tempfile::tempdir().unwrap();
    let e = AutoEqEntry {
        name: "Sony WH-1000XM5".into(),
        source: "Rtings".into(),
        rig: None,
        path: "Rtings/Bruel & Kjaer 5128 over-ear/Sony WH-1000XM5".into(),
    };
    assert_eq!(
        source(dir.path(), &format!("{}/results", s.uri()), 1)
            .curve(&e)
            .await
            .unwrap()
            .hz
            .len(),
        35
    );
}

#[tokio::test]
async fn a_missing_or_huge_curve_is_a_parse_error() {
    let s = MockServer::start().await;
    Mock::given(path("/results/y/gone/gone.csv"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&s)
        .await;
    Mock::given(path("/results/y/big/big.csv"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b'a'; 4_000_001]))
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let src = source(dir.path(), &format!("{}/results", s.uri()), 1);
    match src.curve(&entry("y/gone")).await {
        Err(SourceError::Parse(m)) => assert!(m.starts_with("AutoEq has no file at ")),
        other => panic!("{other:?}"),
    }
    assert!(matches!(src.curve(&entry("y/big")).await, Err(SourceError::Parse(_))));
}
