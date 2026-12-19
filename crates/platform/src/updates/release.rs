use super::{Release, is_newer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    Linux,
    Windows,
    Mac,
}

impl System {
    pub fn current() -> System {
        if cfg!(windows) {
            System::Windows
        } else if cfg!(target_os = "macos") {
            System::Mac
        } else {
            System::Linux
        }
    }
}

/// The text around the version in this system's release file name.
fn affixes(sys: System, arch: &str) -> (&'static str, &'static str) {
    match sys {
        System::Linux if arch == "aarch64" => ("Spotifry-", "-aarch64.AppImage"),
        System::Linux => ("Spotifry-", "-x86_64.AppImage"),
        System::Windows if arch == "x86" => ("Spotifry-", "-windows-x86.msi"),
        System::Windows => ("Spotifry-", "-windows-x64.msi"),
        System::Mac => ("Spotifry-", "-macos-arm64.dmg"),
    }
}

/// The file name a release of `version` carries for this system.
pub fn asset_name(version: &str, sys: System, arch: &str) -> String {
    let (a, b) = affixes(sys, arch);
    format!("{a}{version}{b}")
}

/// The newest desktop release in GitHub's list for this machine.
pub fn newest_release(json: &str, sys: System) -> Option<Release> {
    newest_release_for(json, sys, std::env::consts::ARCH)
}

/// As [`newest_release`], for a given CPU (`"x86"` or `"x86_64"` matters on Windows).
pub fn newest_release_for(json: &str, sys: System, arch: &str) -> Option<Release> {
    let (pre, post) = affixes(sys, arch);
    let list: serde_json::Value = serde_json::from_str(json).ok()?;
    let flag = |r: &serde_json::Value, k: &str| r[k].as_bool().unwrap_or(false);
    list.as_array()?
        .iter()
        .filter(|r| !flag(r, "draft") && !flag(r, "prerelease"))
        .filter_map(|r| {
            // the phone's releases share the repository; only a release with this system's file counts
            let (asset, version) = r["assets"].as_array()?.iter().find_map(|a| {
                let name = a["name"].as_str()?;
                let v = name.strip_prefix(pre)?.strip_suffix(post)?;
                (!v.is_empty()).then_some((a, v.to_string()))
            })?;
            let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
            Some(Release {
                version,
                page: text(&r["html_url"]),
                file: text(&asset["browser_download_url"]),
                size: asset["size"].as_u64().unwrap_or(0),
                sha256: asset["digest"]
                    .as_str()
                    .map(|d| d.strip_prefix("sha256:").unwrap_or(d))
                    .filter(|d| d.len() == 64)
                    .map(String::from),
            })
        })
        .reduce(|a, b| if is_newer(&b.version, &a.version) { b } else { a })
}
