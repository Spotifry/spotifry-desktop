use app::RestoreView;
use app::pages::saved_filter::{SavedFilter, export_stem, filter_saved, queue_name, restore_card, with_tilde};
use app::testkit::song;
use model::{Song, SongId};
use std::collections::HashMap;
use store::RestoreStatus;

fn song_ta_len(title: &str, artist: &str, sec: u32) -> Song {
    Song {
        id: SongId(format!("yt-{title}")),
        title: title.into(),
        artist: artist.into(),
        duration_sec: sec,
        ..song("x")
    }
}

fn local(title: &str, artist: &str, sec: u32) -> Song {
    Song {
        id: SongId(format!("local:/m/{title}.mp3")),
        ..song_ta_len(title, artist, sec)
    }
}

fn saved() -> [Song; 2] {
    [song_ta_len("Nights", "Frank Ocean", 307), song_ta_len("Two", "B", 100)]
}

fn view(n: usize, status: Option<RestoreStatus>) -> RestoreView {
    RestoreView {
        ids: (0..n).map(|i| SongId(i.to_string())).collect(),
        status,
    }
}

#[test]
fn stems() {
    assert_eq!(export_stem("Nights", "Frank Ocean - Topic"), "Frank Ocean - Nights");
    assert_eq!(export_stem("a/b", ""), "a_b");
    assert_eq!(export_stem("Q?", "X"), "X - Q_");
}

#[test]
fn all_drops_folder_copies() {
    let saved = [song_ta_len("Nights", "Frank Ocean", 307)];
    let folder = [local("Frank Ocean - Nights", "", 309), local("Other", "B", 100)];
    assert_eq!(
        filter_saved(SavedFilter::All, &saved, &folder, &[], None)
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn same_name_close_length_is_a_copy() {
    let folder = [local("nights ", "FRANK OCEAN", 304)];
    assert_eq!(
        filter_saved(SavedFilter::All, &saved(), &folder, &[], None)
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn length_far_apart_is_not_a_copy() {
    let folder = [local("Nights", "Frank Ocean", 320)];
    assert_eq!(
        filter_saved(
            SavedFilter::All,
            &[song_ta_len("Nights", "Frank Ocean", 307)],
            &folder,
            &[],
            None
        )
        .unwrap()
        .len(),
        2
    );
}

#[test]
fn lately_keeps_known_only() {
    let (s, f) = (saved(), [local("Z", "Z", 10)]);
    let recent = [f[0].clone(), song("gone"), s[1].clone()];
    let ids: Vec<_> = filter_saved(SavedFilter::Lately, &s, &f, &recent, None)
        .unwrap()
        .into_iter()
        .map(|x| x.id.0)
        .collect();
    assert_eq!(ids, ["local:/m/Z.mp3", "yt-Two"]);
}

#[test]
fn not_copied_waits() {
    assert_eq!(filter_saved(SavedFilter::NotCopied, &saved(), &[], &[], None), None);
    let copied: HashMap<_, _> = [(SongId("yt-Nights".into()), true), (SongId("yt-Two".into()), false)].into();
    let got = filter_saved(SavedFilter::NotCopied, &saved(), &[], &[], Some(&copied)).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id.0, "yt-Two");
}

#[test]
fn names() {
    assert_eq!(queue_name(SavedFilter::All), "Your music");
    assert_eq!(queue_name(SavedFilter::NotCopied), "Not copied yet");
    assert_eq!(queue_name(SavedFilter::OnComputer), "On this computer");
}

#[test]
fn restore_lines() {
    let running = restore_card(&view(4, Some(RestoreStatus::Running))).unwrap();
    assert_eq!(running.0, "Downloading your saved songs");
    assert_eq!(running.1, "4 left. You can keep listening.");
    assert_eq!(running.2.len(), 1);
    assert_eq!(
        restore_card(&view(2, Some(RestoreStatus::Failed(1)))).unwrap().0,
        "1 song didn't download"
    );
    let idle = restore_card(&view(3, None)).unwrap();
    assert_eq!(idle.0, "3 songs are waiting to download");
    assert_eq!(
        idle.1,
        "Their music files aren't on this computer. Download them to play without internet."
    );
    let one = restore_card(&view(1, None)).unwrap();
    assert_eq!(one.0, "1 song is waiting to download");
    assert_eq!(
        one.1,
        "Its music file isn't on this computer. Download it to play without internet."
    );
    assert_eq!(idle.2.last().unwrap().label, "Download 3 songs");
    assert_eq!(restore_card(&view(0, None)), None);
}

#[test]
fn tilde() {
    let home = std::path::Path::new("/home/a");
    assert_eq!(with_tilde(std::path::Path::new("/home/a/Music"), Some(home)), "~/Music");
    assert_eq!(with_tilde(std::path::Path::new("/mnt/x"), Some(home)), "/mnt/x");
}

mod page {
    use super::*;
    use app::pages::library::{LibraryPage, Msg as Lib};
    use app::testkit::{fake_state, harness, with_state_cx};
    use app::{Effect, Msg, Page};
    use audio::Command;

    #[test]
    fn play_all_and_filter_names() {
        let mut h = harness();
        h.state.data.saved = vec![song("a"), song("b")];
        let e = h.send(Msg::Library(Lib::Play(1)));
        assert!(
            matches!(&e[0], Effect::Player(Command::PlayList { start: 1, from: Some(f), .. }) if f == "Your music")
        );
        h.send(Msg::Library(Lib::Filter(SavedFilter::Saved)));
        let e = h.send(Msg::Library(Lib::Shuffle));
        assert!(
            matches!(&e[0], Effect::Player(Command::ShuffleList { songs, from: Some(f) }) if songs.len() == 2 && f == "Saved")
        );
    }

    #[test]
    fn not_copied_waits_for_the_look() {
        let mut h = harness();
        h.state.data.saved = vec![song("a")];
        h.state.data.folder = Some("/m".into());
        h.state.pages.library.filter = SavedFilter::NotCopied;
        let e = h.send(Msg::Library(Lib::Check(1)));
        assert!(matches!(e, [Effect::CheckCopies(_)]));
        assert!(h.send(Msg::Library(Lib::PlayAll)).is_empty());
        h.send(Msg::Library(Lib::Copied([(SongId("a".into()), false)].into())));
        assert_eq!(h.send(Msg::Library(Lib::PlayAll)).len(), 1);
    }

    #[test]
    fn five_thousand_songs_build_only_the_rows_in_view() {
        let mut state = fake_state();
        state.data.saved = (0..5000).map(|i| song(&format!("s{i}"))).collect();
        let started = std::time::Instant::now();
        with_state_cx(&state, |cx| {
            let mut ui = engine::testing::ui_only();
            let mut page = LibraryPage::new(app::LibraryView::Songs);
            for _ in 0..3 {
                let _ = page.view(&mut ui, cx);
            }
        });
        assert!(started.elapsed().as_secs() < 20);
    }
}
