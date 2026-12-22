use app::window::skin::SkinError;
use app::window::skin_store::{add, list, load, migrate, remove};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

fn skin(shade: u8) -> Vec<u8> {
    let mut bmp = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(4, 4, image::Rgba([shade, 0, 0, 255]))
        .write_to(&mut bmp, image::ImageFormat::Bmp)
        .unwrap();
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    w.start_file("main.bmp", zip::write::SimpleFileOptions::default())
        .unwrap();
    w.write_all(&bmp.into_inner()).unwrap();
    w.finish().unwrap().into_inner()
}

fn file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn added_skins_are_kept_by_name_and_can_be_removed() {
    let (from, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (from, root) = (from.path(), root.path());
    assert!(list(root).is_empty());
    assert_eq!(add(root, &file(from, "Zed.wsz", &skin(1))).unwrap(), "Zed");
    assert_eq!(add(root, &file(from, "amber.zip", &skin(2))).unwrap(), "amber");
    assert_eq!(list(root), ["amber", "Zed"]);
    // the same file again is the same skin; other art under a taken name gets a number
    assert_eq!(add(root, &file(from, "Zed.wsz", &skin(1))).unwrap(), "Zed");
    assert_eq!(add(root, &file(from, "Zed.wsz", &skin(3))).unwrap(), "Zed 2");
    assert!(load(root, "Zed 2").is_ok());
    remove(root, "Zed");
    assert_eq!(list(root), ["amber", "Zed 2"]);
    assert!(from.join("Zed.wsz").exists(), "the listener's own file is left alone");
}

#[test]
fn what_is_not_a_skin_is_not_kept() {
    let (from, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let junk = file(from.path(), "junk.wsz", b"no");
    assert_eq!(add(root.path(), &junk).unwrap_err(), SkinError::NotASkin);
    assert!(list(root.path()).is_empty());
}

#[test]
fn the_one_skin_of_before_moves_into_the_list() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(migrate(root.path()), None);
    file(root.path(), "skin.wsz", &skin(1));
    assert_eq!(migrate(root.path()).as_deref(), Some("My skin"));
    assert_eq!(list(root.path()), ["My skin"]);
    assert!(!root.path().join("skin.wsz").exists());
}

#[test]
fn the_skins_page_wears_and_removes() {
    let mut h = app::testkit::Harness::start(1280, 800);
    let root = h.data_root();
    std::fs::create_dir_all(root.join("skins")).unwrap();
    std::fs::write(root.join("skins/Amber.wsz"), skin(1)).unwrap();
    h.send(app::Msg::Nav(app::NavMsg::Go(app::Route::Skins)));
    let (card, remove) = (engine::id("skins.card"), engine::id("skins.remove"));
    h.click(engine::sub(card, 1));
    assert_eq!(h.state.ui.skin_name.as_deref(), Some("Amber"));
    assert!(h.state.ui.mini && h.state.ui.mini_skin);
    // wearing one opens the mini player; back to the page to remove it
    h.send(app::Msg::Shell(app::ShellMsg::Mini(false)));
    h.click(engine::sub(remove, 1));
    assert!(list(&root).is_empty() && h.state.ui.skin.is_none());
}
