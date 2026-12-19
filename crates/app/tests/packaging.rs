use std::fs::read_to_string;

#[test]
fn desktop_entry() {
    let d = read_to_string("../../packaging/linux/spotifry.desktop").unwrap();
    for l in [
        "Name=Spotifry",
        "Exec=spotifry %F",
        "Icon=spotifry",
        "StartupWMClass=spotifry",
        "Categories=AudioVideo;Audio;Player;",
        "Terminal=false",
        "Comment=Music from YouTube, with no ads and no skip limit",
        "MimeType=audio/mpeg;audio/flac;audio/ogg;audio/opus;audio/x-wav;audio/wav;audio/mp4;audio/aac;audio/webm;",
    ] {
        assert!(d.contains(l), "{l}");
    }
}

#[test]
fn plist_fields() {
    let p = read_to_string("../../packaging/macos/Info.plist.in").unwrap();
    for k in [
        ("CFBundleIdentifier", "com.spotifry.desktop"),
        ("CFBundleExecutable", "spotifry"),
        ("CFBundleName", "Spotifry"),
        ("LSMinimumSystemVersion", "11.0"),
        ("LSApplicationCategoryType", "public.app-category.music"),
        ("CFBundleShortVersionString", "@VERSION@"),
        ("CFBundleTypeRole", "Viewer"),
        ("LSItemContentTypes", ""),
    ] {
        let at = p
            .find(&format!("<key>{}</key>", k.0))
            .unwrap_or_else(|| panic!("{}", k.0));
        assert!(p[at..].contains(k.1), "{}", k.0);
    }
    assert!(p.contains("<key>NSHighResolutionCapable</key><true/>"));
    assert!(p.contains("<string>public.audio</string>"));
}

#[test]
fn version_script() {
    let out = std::process::Command::new("sh")
        .arg("../../packaging/version.sh")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), env!("CARGO_PKG_VERSION"));
}

#[test]
fn icons_exist() {
    for f in ["spotifry.ico", "spotifry.icns"] {
        assert!(std::path::Path::new("../../assets/app-icons").join(f).exists(), "{f}");
    }
}
