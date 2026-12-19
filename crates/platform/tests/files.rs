use platform::files::{Pick, Tool, command};

fn cmd(kind: Pick, title: &str, start: &str, tool: Tool) -> Vec<String> {
    command(tool, kind, title, start)
}

#[test]
fn kdialog_commands() {
    assert_eq!(
        cmd(Pick::SaveBackup, "Save backup", "/h/spotifry-backup.zip", Tool::Kdialog),
        [
            "kdialog",
            "--title",
            "Save backup",
            "--getsavefilename",
            "/h/spotifry-backup.zip",
            "*.zip|Spotifry backup (*.zip)"
        ]
    );
    assert_eq!(
        cmd(Pick::Folder, "Pick your music folder", "/m", Tool::Kdialog),
        [
            "kdialog",
            "--title",
            "Pick your music folder",
            "--getexistingdirectory",
            "/m"
        ]
    );
    assert_eq!(
        cmd(Pick::Picture, "Pick", "/p/", Tool::Kdialog)[4..],
        ["/p/", "*.jpg *.jpeg *.png *.webp|Pictures"]
    );
}

#[test]
fn zenity_commands() {
    assert_eq!(
        cmd(Pick::OpenBackup, "Restore backup", "/h/", Tool::Zenity),
        [
            "zenity",
            "--file-selection",
            "--title=Restore backup",
            "--filename=/h/",
            "--file-filter=*.zip"
        ]
    );
    assert_eq!(
        cmd(Pick::Folder, "Pick your music folder", "/m", Tool::Zenity),
        [
            "zenity",
            "--file-selection",
            "--directory",
            "--title=Pick your music folder",
            "--filename=/m/"
        ]
    );
    assert_eq!(
        cmd(Pick::Picture, "Pick", "/p/", Tool::Zenity)[4],
        "--file-filter=Pictures | *.jpg *.jpeg *.png *.webp"
    );
    assert_eq!(
        cmd(Pick::SaveBackup, "Save", "/h/b.zip", Tool::Zenity),
        [
            "zenity",
            "--file-selection",
            "--save",
            "--confirm-overwrite",
            "--title=Save",
            "--filename=/h/b.zip"
        ]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn user_folder_reads_user_dirs() {
    use platform::files::{UserFolder, user_folder};
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("user-dirs.dirs"), "XDG_MUSIC_DIR=\"$HOME/Muziek\"\n").unwrap();
    // SAFETY: this is the only test in this binary that touches the environment.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", d.path());
        std::env::set_var("HOME", "/home/u");
    }
    assert_eq!(
        user_folder(UserFolder::Music),
        std::path::PathBuf::from("/home/u/Muziek")
    );
    assert_eq!(
        user_folder(UserFolder::Pictures),
        std::path::PathBuf::from("/home/u/Pictures")
    );
}
