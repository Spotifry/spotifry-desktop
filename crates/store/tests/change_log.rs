use store::{ChangeLogEntry, load_change_log, log_date, parse_desktop_log, plain_notes, save_change_log};

#[test]
fn only_desktop_releases_are_listed_in_order() {
    let log = parse_desktop_log(include_str!("fixtures/github-releases.json"));
    let versions: Vec<_> = log.iter().map(|e| e.version.as_str()).collect();
    // 1.0.0 is the shared release: it carries an AppImage.
    assert_eq!(versions, ["0.9.0", "0.8.0", "1.0.0"]);
    assert_eq!(log[1].date, "2026-11-10T00:00:00Z");
    assert!(parse_desktop_log("not json").is_empty());
}

#[test]
fn the_shared_release_counts_and_phone_only_ones_dont() {
    let json = r#"[{"tag_name":"android-v1.0.1","assets":[{"name":"a.apk"}]},
        {"tag_name":"v1.0.0","assets":[{"name":"a.apk"},{"name":"S.AppImage"}]},
        {"tag_name":"v0.5.0","assets":[{"name":"S.msi"}]}]"#;
    let v: Vec<_> = parse_desktop_log(json).into_iter().map(|e| e.version).collect();
    assert_eq!(v, ["1.0.0", "0.5.0"]);
}

#[test]
fn notes_lose_their_markdown() {
    let md = "## What's new\n\n- **Settings** page\n* Fixed `Opus` export\n\n\n\nSee [the site](https://x.y/z).";
    assert_eq!(
        plain_notes(md),
        "What's new\n\n• Settings page\n• Fixed Opus export\n\nSee the site."
    );
    assert_eq!(plain_notes("  \n "), "");
}

#[test]
fn dates_read_like_the_mockup() {
    assert_eq!(log_date("2026-11-14T09:12:00Z").as_deref(), Some("14 Nov 2026"));
    assert_eq!(log_date("2026-11-04T09:12:00Z").as_deref(), Some("4 Nov 2026"));
    assert_eq!(log_date(""), None);
    assert_eq!(log_date("garbage-text"), None);
}

#[test]
fn change_log_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("change_log.json");
    assert!(load_change_log(&path).is_empty());
    let e = |v: &str, d: &str, n: &str| ChangeLogEntry {
        version: v.into(),
        date: d.into(),
        notes: n.into(),
    };
    let list = vec![
        e("0.9.0", "2026-11-14T09:00:00Z", "New settings"),
        e("0.8.0", "", "Update"),
    ];
    save_change_log(&path, &list).unwrap();
    assert_eq!(load_change_log(&path), list);
    assert!(std::fs::read_to_string(&path).unwrap().contains(r#""v":"0.9.0""#));
    assert!(!dir.path().join("change_log.json.tmp").exists());
}
