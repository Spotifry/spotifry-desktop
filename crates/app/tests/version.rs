#[test]
fn prints_version() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_spotifry"))
        .arg("--version")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        format!("spotifry {}", env!("CARGO_PKG_VERSION"))
    );
}
