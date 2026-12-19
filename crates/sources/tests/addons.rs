use model::AddOn;
use sources::lossless::*;
use sources::{Http, SourceSettings};
use std::sync::Arc;
use tokio::sync::watch;

fn add_on(key: &str, name: &str) -> AddOn {
    AddOn {
        key: key.into(),
        base: format!("https://{key}.example"),
        name: name.into(),
        version: String::new(),
        on: true,
        wifi_only: false,
    }
}

fn setup() -> (watch::Sender<SourceSettings>, AddOns) {
    let a = add_on("a", "Box A");
    let mut b = add_on("b", "Box B");
    b.wifi_only = true;
    let st = SourceSettings {
        monochrome: true,
        add_on_names: [("a", "Box A"), ("b", "Box B")]
            .map(|(k, v)| (k.into(), v.into()))
            .into(),
        lossless_order: full_order(&[], &[a.clone(), b.clone()]),
        add_ons: vec![a, b],
        ..Default::default()
    };
    let (tx, rx) = watch::channel(st);
    let http = Http::new("9.9");
    let log: Log = Arc::new(|_| {});
    let m = Arc::new(Monochrome::new(http.clone(), "https://m.example", log.clone()));
    (tx, AddOns::new(http, rx, m, log))
}

fn order(a: &AddOns) -> Vec<String> {
    a.in_order(0).into_iter().map(|l| l.origin).collect()
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn order_follows_settings() {
    let (tx, a) = setup();
    assert_eq!(order(&a), strs(&["monochrome", "addon-a", "addon-b"]));
    tx.send_modify(|s| s.lossless_order = move_lossless(&s.lossless_order, "addon-b", 0));
    assert_eq!(order(&a), strs(&["addon-b", "monochrome", "addon-a"]));
}

#[test]
fn only_what_may_be_asked_now() {
    let (tx, a) = setup();
    tx.send_modify(|s| s.monochrome = false);
    assert_eq!(order(&a), strs(&["addon-a", "addon-b"]));
    tx.send_modify(|s| s.metered = true);
    assert_eq!(order(&a), strs(&["addon-a"]));
    tx.send_modify(|s| s.add_ons[0].on = false);
    assert!(order(&a).is_empty());
    tx.send_modify(|s| s.metered = false);
    assert_eq!(order(&a), strs(&["addon-b"]));
}

#[test]
fn a_removed_add_on_keeps_its_name() {
    let (tx, a) = setup();
    tx.send_modify(|s| drop(s.add_ons.remove(0)));
    assert_eq!(a.label("a").as_deref(), Some("Box A · removed add-on"));
    assert_eq!(a.label("b").as_deref(), Some("Box B · add-on"));
    assert_eq!(a.label("zzz"), None);
    assert_eq!(a.name("a").as_deref(), Some("Box A"));
}

#[test]
fn a_changed_link_makes_a_new_source() {
    let (tx, a) = setup();
    let first = a.status("a");
    tx.send_modify(|s| s.add_ons[0].base = "https://other.example".into());
    a.in_order(0);
    assert!(!first.same_channel(&a.status("a")));
    assert_eq!(*a.status("nobody").borrow(), AddOnStatus::Unknown);
}

#[test]
fn status_texts() {
    let a = add_on("a", "A");
    let st = |a: &AddOn, s, metered, now| add_on_status_text(a, &s, metered, now).0;
    let off = AddOn { on: false, ..a.clone() };
    assert_eq!(st(&off, AddOnStatus::Working, false, 0), "Off");
    let wifi = AddOn {
        wifi_only: true,
        ..a.clone()
    };
    assert_eq!(st(&wifi, AddOnStatus::Working, true, 0), "Waiting for Wi-Fi");
    let retry = AddOnStatus::NotAnswering { retry_at_ms: 121_000 };
    assert_eq!(st(&a, retry, false, 0), "Not answering · tries again in 3 min");
    assert_eq!(st(&a, AddOnStatus::Working, false, 0), "Working");
    assert_eq!(st(&a, AddOnStatus::NoMatch, false, 0), "No match for the last song");
    assert_eq!(st(&a, AddOnStatus::Unknown, false, 0), "Not asked yet");
    assert_eq!(
        add_on_status_text(&a, &AddOnStatus::Working, false, 0).1,
        StatusTone::Ok
    );
}

#[test]
fn summary() {
    let (a, b, c) = (add_on("a", "A"), add_on("b", "B"), add_on("c", "C"));
    assert_eq!(lossless_summary(true, &[]), "FLAC from Monochrome · On");
    assert_eq!(lossless_summary(false, &[]), "FLAC from Monochrome · Off");
    assert_eq!(
        lossless_summary(true, std::slice::from_ref(&a)),
        "FLAC from Monochrome and 1 add-on · 2 on"
    );
    assert_eq!(
        lossless_summary(false, &[a, b, c]),
        "FLAC from Monochrome and 3 add-ons · 3 on"
    );
}

#[test]
fn host() {
    assert_eq!(add_on_host("https://hifi.example.net"), "hifi.example.net");
    assert_eq!(add_on_host("http://192.168.1.20:8080"), "192.168.1.20:8080");
}

#[test]
fn ordinals() {
    let got: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 101, 111].map(ordinal).into();
    assert_eq!(
        got,
        strs(&[
            "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "101st", "111th"
        ])
    );
}

#[test]
fn lossless_on_rule() {
    let mut a = add_on("a", "A");
    assert!(!lossless_on(false, &[]));
    assert!(lossless_on(true, &[]));
    a.on = false;
    assert!(!lossless_on(false, std::slice::from_ref(&a)));
    a.on = true;
    assert!(lossless_on(false, &[a]));
}

#[test]
fn full_order_drops_removed_and_appends_missing() {
    let a = add_on("a", "A");
    assert_eq!(
        full_order(&strs(&["addon-x", "monochrome"]), std::slice::from_ref(&a)),
        strs(&["monochrome", "addon-a"])
    );
    assert_eq!(full_order(&[], &[a]), strs(&["monochrome", "addon-a"]));
}

#[test]
fn move_lossless_clamps() {
    let o = strs(&["monochrome", "addon-a", "addon-b"]);
    assert_eq!(
        move_lossless(&o, "addon-b", 0),
        strs(&["addon-b", "monochrome", "addon-a"])
    );
    assert_eq!(
        move_lossless(&o, "monochrome", 99),
        strs(&["addon-a", "addon-b", "monochrome"])
    );
    assert_eq!(move_lossless(&o, "nope", 1), o);
}
