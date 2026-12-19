use chrono::TimeZone;
use platform::BoxFut;
use platform::updates::*;
use std::path::Path;
use std::sync::{Arc, Mutex};
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn release(tag: &str, assets: &[&str], draft: bool) -> String {
    let assets: Vec<_> = assets.iter().map(|n| format!("{{\"name\":\"{n}\"}}")).collect();
    format!(
        r#"{{"tag_name":"{tag}","html_url":"https://github.com/x/releases/tag/{tag}","draft":{draft},"prerelease":false,"assets":[{}]}}"#,
        assets.join(",")
    )
}

fn list(rs: &[String]) -> String {
    format!("[{}]", rs.join(","))
}

#[test]
fn phone_releases_are_skipped() {
    let json = list(&[
        release("v0.14.0", &["spotifry-0.14.0.apk"], false),
        release("desktop-v0.3.0", &["Spotifry-0.3.0-x86_64.AppImage"], false),
        release("desktop-v0.2.0", &["Spotifry-0.2.0-x86_64.AppImage"], false),
    ]);
    let r = newest_release_for(&json, System::Linux, "x86_64").unwrap();
    assert_eq!(
        r,
        Release {
            version: "0.3.0".into(),
            page: "https://github.com/x/releases/tag/desktop-v0.3.0".into(),
            file: String::new(),
            size: 0,
            sha256: None
        }
    );
}

#[test]
fn drafts_dont_count_and_no_appimage_is_nothing() {
    let json = list(&[
        release("desktop-v0.4.0", &["Spotifry-0.4.0-x86_64.AppImage"], true),
        release("v0.14.0", &["a.apk"], false),
    ]);
    assert_eq!(newest_release_for(&json, System::Linux, "x86_64"), None);
}

#[test]
fn each_system_looks_for_its_own_file() {
    let json = list(&[
        release("a", &["Spotifry-0.7.0-windows-x64.msi"], false),
        release("b", &["Spotifry-0.6.0-x86_64.AppImage"], false),
        release("c", &["Spotifry-0.5.0-macos-arm64.dmg"], false),
    ]);
    assert_eq!(newest_release(&json, System::Windows).unwrap().version, "0.7.0");
    assert_eq!(newest_release(&json, System::Mac).unwrap().version, "0.5.0");
    assert_eq!(
        newest_release_for(&json, System::Linux, "x86_64").unwrap().version,
        "0.6.0"
    );
}

#[test]
fn the_newest_wins_whatever_the_order() {
    let json = list(&[
        release("d2", &["Spotifry-0.2.0-x86_64.AppImage"], false),
        release("d10", &["Spotifry-0.10.0-x86_64.AppImage"], false),
    ]);
    assert_eq!(
        newest_release_for(&json, System::Linux, "x86_64").unwrap().version,
        "0.10.0"
    );
}

#[test]
fn the_release_keeps_its_download_address_size_and_checksum() {
    let sum = "a".repeat(64);
    let json = format!(
        r#"[{{"html_url":"page","draft":false,"prerelease":false,"assets":[{{"name":"Spotifry-0.8.0-x86_64.AppImage","browser_download_url":"https://github.com/x/f","size":42,"digest":"sha256:{sum}"}}]}}]"#
    );
    assert_eq!(
        newest_release_for(&json, System::Linux, "x86_64"),
        Some(Release {
            version: "0.8.0".into(),
            page: "page".into(),
            file: "https://github.com/x/f".into(),
            size: 42,
            sha256: Some(sum)
        })
    );
    let short = json.replace(&"a".repeat(64), "abc");
    assert_eq!(
        newest_release_for(&short, System::Linux, "x86_64").unwrap().sha256,
        None
    );
}

#[test]
fn version_order() {
    assert!(is_newer("1.10.0", "1.9.9"));
    assert!(is_newer("v2.0.0", "1.10.1"));
    assert!(!is_newer("1.0.0", "1.10.1"));
    assert!(!is_newer("1.2", "1.2.0"));
    assert!(is_newer("1.2.0-1", "1.2.0"));
    assert!(!is_newer("x", "0"));
}

#[test]
fn windows_x86_later() {
    let json = list(&[
        release("a", &["Spotifry-0.7.0-windows-x64.msi"], false),
        release("b", &["Spotifry-0.9.0-windows-x86.msi"], false),
    ]);
    assert_eq!(
        newest_release_for(&json, System::Windows, "x86").unwrap().version,
        "0.9.0"
    );
    assert_eq!(
        newest_release_for(&json, System::Windows, "x86_64").unwrap().version,
        "0.7.0"
    );
}

#[test]
fn install_kinds() {
    let dir = tempfile::tempdir().unwrap();
    let img = dir.path().join("S.AppImage");
    std::fs::write(&img, "x").unwrap();
    let p = img.to_str().unwrap();
    assert_eq!(
        install_kind(System::Linux, Some(p), dir.path()),
        InstallKind::AppImage(img.clone())
    );
    assert_eq!(install_kind(System::Linux, None, dir.path()), InstallKind::OpenPage);
    assert_eq!(
        install_kind(System::Linux, Some("/nope"), dir.path()),
        InstallKind::OpenPage
    );
    assert_eq!(install_kind(System::Windows, None, dir.path()), InstallKind::Msi);
    std::fs::write(dir.path().join("portable"), "").unwrap();
    assert_eq!(install_kind(System::Windows, None, dir.path()), InstallKind::OpenPage);
    assert_eq!(install_kind(System::Mac, Some(p), dir.path()), InstallKind::OpenPage);
}

fn ms_local(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> i64 {
    chrono::Local
        .with_ymd_and_hms(y, mo, d, h, mi, 0)
        .unwrap()
        .timestamp_millis()
}

fn answering(res: Result<String, String>) -> ReleaseList {
    Arc::new(move || -> BoxFut<Result<String, String>> {
        let res = res.clone();
        Box::pin(async move { res })
    })
}

fn updates(last: i64, res: Result<String, String>) -> Updates {
    Updates::new(
        tokio::runtime::Handle::current(),
        reqwest::Client::new(),
        "2.4.0",
        last,
        answering(res),
    )
    // tests never start a browser
    .with_opener(Arc::new(|_: &str| {}))
}

fn env(sys: System, appimage: Option<&Path>, dir: &Path) -> Env {
    Env {
        sys,
        appimage: appimage.map(|p| p.to_str().unwrap().to_string()),
        exe_dir: dir.to_path_buf(),
        temp_dir: dir.to_path_buf(),
    }
}

fn opened() -> (Opener, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    (Arc::new(move |u: &str| s.lock().unwrap().push(u.to_string())), seen)
}

#[test]
fn checked_words() {
    assert_eq!(checked_text(0), "Not checked yet");
    assert_eq!(checked_text(ms_local(2026, 12, 17, 9, 12)), "Checked 17 Dec, 09:12");
    assert_eq!(checked_text(ms_local(2026, 3, 5, 18, 0)), "Checked 5 Mar, 18:00");
}

#[tokio::test]
async fn view_words() {
    let json = list(&[release(
        "d",
        &[&asset_name("2.5.0", System::current(), std::env::consts::ARCH)],
        false,
    )]);
    let u = updates(0, Ok(json));
    let v = u.view();
    assert_eq!(
        (v.line.as_str(), v.action),
        ("Version 2.4.0 · Not checked yet", UpdateAction::CheckNow)
    );
    u.check_now().await;
    let v = u.view();
    assert_eq!(
        (v.line.as_str(), v.action),
        ("Version 2.4.0 · 2.5.0 is out", UpdateAction::Update)
    );
}

#[tokio::test]
async fn view_while_checking_working_and_done() {
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let rx = Arc::new(Mutex::new(Some(rx)));
    let slow: ReleaseList = Arc::new(move || -> BoxFut<Result<String, String>> {
        let rx = rx.lock().unwrap().take();
        Box::pin(async move {
            if let Some(rx) = rx {
                let _ = rx.await;
            }
            Ok("[]".into())
        })
    });
    let u = Arc::new(Updates::new(
        tokio::runtime::Handle::current(),
        reqwest::Client::new(),
        "2.4.0",
        0,
        slow,
    ));
    u.check();
    u.checking().wait_for(|c| *c).await.unwrap();
    let v = u.view();
    assert_eq!(
        (v.line.as_str(), v.action),
        ("Version 2.4.0 · Checking…", UpdateAction::Nothing)
    );
    tx.send(()).unwrap();
    u.checking().wait_for(|c| !*c).await.unwrap();
    assert_eq!(u.view().action, UpdateAction::CheckNow);
}

#[tokio::test]
async fn working_and_done_lines() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    let bytes = vec![7u8; 1000];
    Mock::given(path("/f"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
        .mount(&server)
        .await;
    let base = format!("{}/", server.uri());
    let r = Release {
        version: "9.9.9".into(),
        page: "page".into(),
        file: format!("{base}f"),
        size: 1000,
        sha256: None,
    };
    let img = dir.path().join("S.AppImage");
    std::fs::write(&img, "old").unwrap();
    let u = updates(0, Ok("[]".into()))
        .with_trusted(&base)
        .with_env(env(System::Linux, Some(&img), dir.path()));
    u.install_now(&r).await;
    let v = u.view();
    assert_eq!(v.line, "Version 2.4.0 · Updated to 9.9.9");
    assert_eq!(v.action, UpdateAction::Restart);

    let w = updates(0, Ok("[]".into()))
        .with_trusted(&base)
        .with_env(env(System::Windows, None, dir.path()));
    w.install_now(&r).await;
    assert_eq!(w.view().line, "Version 2.4.0 · Ready to install");
    assert_eq!(w.view().action, UpdateAction::Install);
    assert_eq!(
        std::fs::read(dir.path().join("Spotifry-9.9.9-windows-x64.msi")).unwrap(),
        bytes
    );
}

#[tokio::test]
async fn list_error_keeps_old_answer() {
    let json = list(&[release(
        "d",
        &[&asset_name("2.5.0", System::current(), std::env::consts::ARCH)],
        false,
    )]);
    let ok = updates(0, Ok(json));
    ok.check_now().await;
    let (before, at) = (ok.available().borrow().clone(), *ok.last_checked().borrow());
    assert!(before.is_some() && at > 0);

    let bad = Updates::new(
        tokio::runtime::Handle::current(),
        reqwest::Client::new(),
        "2.4.0",
        123,
        answering(Err("GitHub said 503".into())),
    );
    bad.check_now().await;
    assert_eq!(*bad.available().borrow(), None);
    assert_eq!(*bad.last_checked().borrow(), 123);
    assert!(!*bad.checking().borrow());
}

#[tokio::test]
async fn daily() {
    let asked = Arc::new(Mutex::new(0));
    let a = asked.clone();
    let counting: ReleaseList = Arc::new(move || -> BoxFut<Result<String, String>> {
        *a.lock().unwrap() += 1;
        Box::pin(async { Err("no".into()) })
    });
    let u = Updates::new(
        tokio::runtime::Handle::current(),
        reqwest::Client::new(),
        "2.4.0",
        1_000,
        counting,
    );
    u.check_daily(1_000 + 86_400_000);
    tokio::task::yield_now().await;
    assert_eq!(*asked.lock().unwrap(), 0);
    u.check_daily(1_000 + 86_400_001);
    u.checking().wait_for(|c| !*c).await.unwrap();
    tokio::task::yield_now().await;
    assert_eq!(*asked.lock().unwrap(), 1);
}

async fn served(bytes: &[u8]) -> (MockServer, String) {
    let server = MockServer::start().await;
    Mock::given(path("/f"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.to_vec()))
        .mount(&server)
        .await;
    let base = format!("{}/", server.uri());
    (server, base)
}

#[cfg(unix)]
#[tokio::test]
async fn install_downloads_checks_and_replaces_the_running_file() {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::PermissionsExt;
    let bytes: Vec<u8> = (0..300_000).map(|i| (i % 251) as u8).collect();
    let sum: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    let (_server, base) = served(&bytes).await;
    let dir = tempfile::tempdir().unwrap();
    let running = dir.path().join("Spotifry.AppImage");
    std::fs::write(&running, "old").unwrap();
    let (op, seen) = opened();
    let u = updates(0, Ok("[]".into()))
        .with_trusted(&base)
        .with_env(env(System::Linux, Some(&running), dir.path()))
        .with_opener(op);
    let r = Release {
        version: "9.9.9".into(),
        page: "page".into(),
        file: format!("{base}f"),
        size: bytes.len() as u64,
        sha256: Some(sum),
    };
    u.install_now(&r).await;
    let p = u.progress().borrow().clone().unwrap();
    assert_eq!((p.step, p.text.as_str()), (Step::Done, "Updated to 9.9.9"));
    assert_eq!(std::fs::read(&running).unwrap(), bytes);
    assert_eq!(std::fs::metadata(&running).unwrap().permissions().mode() & 0o777, 0o755);
    let mut left: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    left.sort();
    assert_eq!(left, ["Spotifry.AppImage"]);
    assert!(seen.lock().unwrap().is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn bad_checksum_leaves_nothing() {
    let (_server, base) = served(b"hello").await;
    let dir = tempfile::tempdir().unwrap();
    let running = dir.path().join("Spotifry.AppImage");
    std::fs::write(&running, "old").unwrap();
    let (op, seen) = opened();
    let u = updates(0, Ok("[]".into()))
        .with_trusted(&base)
        .with_env(env(System::Linux, Some(&running), dir.path()))
        .with_opener(op);
    let r = Release {
        version: "9.9.9".into(),
        page: "page".into(),
        file: format!("{base}f"),
        size: 5,
        sha256: Some("0".repeat(64)),
    };
    u.install_now(&r).await;
    let p = u.progress().borrow().clone().unwrap();
    assert_eq!(
        (p.step, p.text.as_str()),
        (Step::Failed, "Couldn't update here: not the file GitHub lists")
    );
    assert!(!dir.path().join("Spotifry.AppImage.new").exists());
    assert_eq!(std::fs::read_to_string(&running).unwrap(), "old");
    assert_eq!(*seen.lock().unwrap(), ["page"]);
}

#[tokio::test]
async fn untrusted_address_opens_page() {
    let (_server, _base) = served(b"hello").await;
    let dir = tempfile::tempdir().unwrap();
    let (op, seen) = opened();
    let u = updates(0, Ok("[]".into()))
        .with_env(env(System::Windows, None, dir.path()))
        .with_opener(op);
    let r = Release {
        version: "9.9.9".into(),
        page: "page".into(),
        file: "http://127.0.0.1:1/f".into(),
        size: 0,
        sha256: None,
    };
    u.install_now(&r).await;
    assert_eq!(*seen.lock().unwrap(), ["page"]);
    assert_eq!(*u.progress().borrow(), None);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn arm_linux_picks_its_own_appimage() {
    assert_eq!(
        asset_name("1.0.0", System::Linux, "aarch64"),
        "Spotifry-1.0.0-aarch64.AppImage"
    );
    assert_eq!(
        asset_name("1.0.0", System::Linux, "x86_64"),
        "Spotifry-1.0.0-x86_64.AppImage"
    );
}
