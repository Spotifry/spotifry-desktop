use crate::pages::toast::ToastAction;
use crate::{AppCx, HomeArtists, Msg, Services};
use model::{PlaylistId, Song, SongId};
use std::collections::HashSet;

/// What `update` asks for; `run_effect` (or the host, for windows, dialogs and toasts) carries it out.
/// Play a list: `Effect::Player(Command::PlayList { songs: songs.into_iter().map(model::QueueSong::from).collect(), start, from })`.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Player(audio::Command),
    Save(Song),
    Unsave(SongId),
    SaveMany {
        songs: Vec<Song>,
        export: bool,
        then: Option<Box<Msg>>,
    },
    NotSuggested(SongId),
    Pref(Pref),
    Playlist(PlaylistOp),
    /// The answer comes back as `Msg::Loaded(key, ..)`.
    Load(LoadKey),
    PickMusicFolder,
    RefreshMusicFolder,
    Restore(RestoreOp),
    /// Looks in the Music folder for each saved song's copy; the answer is `library::Msg::Copied`.
    CheckCopies(crate::pages::library::CopyCheck),
    /// Opened as one of 07's overlays by 06.9's `open_dialog`.
    Dialog(Dialog),
    /// Shown through 07.3's `Toasts::show`.
    Toast {
        text: String,
        action: Option<(String, Box<Msg>)>,
    },
    Window(WindowOp),
    After(std::time::Duration, Box<Msg>),
    Restart,
    Quit,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pref {
    SidePanel(bool),
    PlaylistGrid(bool),
    MiniWide(bool),
    MiniSkin(bool),
    SkinName(Option<String>),
    MiniEq(bool),
    MiniPl(bool),
    /// The grid tile width in px.
    GridTile(i32),
    SpaceTipShown,
    LyricsShift(SongId, i32),
    LyricsPick(SongId, Option<String>),
    PlaylistOrder(PlaylistId, store::PlaylistOrder),
    /// Only what changed between the two lists is written.
    Artists {
        before: Vec<store::PickedArtist>,
        after: Vec<store::PickedArtist>,
    },
    RecentSearchAdd(String),
    RecentSearchRemove(String),
    RecentSearchClear,
    /// 0..=100
    Volume(i32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlaylistOp {
    Create {
        name: String,
        open: bool,
    },
    Rename(PlaylistId, String),
    Delete(PlaylistId),
    SetOrder(PlaylistId, Vec<SongId>),
    MixUp(PlaylistId),
    RemoveSong(PlaylistId, SongId),
    SaveAs {
        name: String,
        songs: Vec<Song>,
    },
    SetCover {
        id: PlaylistId,
        file: Option<String>,
        undo_of: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum RestoreOp {
    Run,
    Stop,
    Forget,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LoadKey {
    Search {
        q: String,
        kind: sources::SearchType,
        run: u32,
    },
    Suggest(String),
    /// The `u32` is the retry count.
    Page(sources::PageLink, u32),
    Artist(sources::PageLink, u32),
    Mood(&'static str, u32),
    Lyrics {
        song: SongId,
        pick: Option<String>,
    },
    LyricsFrom {
        song: SongId,
        source: String,
    },
    ArtistLookup(String),
    ArtistSearch(String),
    HomeArtists(Vec<store::PickedArtist>),
    /// The hour.
    Mixes(u8),
    /// Songs like this one (YouTube Music's mix for it).
    Related(Box<model::Song>),
    /// A Home discovery shelf's data; the `u32` is the retry count.
    Discover(Feed, u32),
}

/// What a Home discovery shelf fetches.
#[derive(Clone, Debug, PartialEq)]
pub enum Feed {
    /// The charts page of this country code ("ZZ" is the world).
    Charts(&'static str),
    /// The songs of a chart playlist.
    Songs(sources::PageLink),
    /// New albums, singles and videos.
    Fresh,
    /// Song mixes and the themed shelf.
    Mixes,
    /// The newest release of each artist.
    Releases(Vec<store::PickedArtist>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum LoadValue {
    Songs(Vec<Song>),
    Tracks(Vec<sources::Track>),
    Pages(Vec<sources::PageLink>),
    Page(sources::PageContent),
    Artist(sources::ArtistPage),
    Suggestions(sources::Suggestions),
    Lyrics(Option<sources::Lyrics>),
    Link(Option<sources::PageLink>),
    HomeArtists(HomeArtists),
    Mixes(Vec<store::TimeMix>),
    Charts(sources::Charts),
    Fresh(sources::Fresh),
    HomeMixes(sources::HomeMixes),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    NewPlaylist {
        open_after: bool,
        then_add: Option<Song>,
    },
    RenamePlaylist(PlaylistId, String),
    DeletePlaylist(PlaylistId),
    ChangeCover(PlaylistId),
    Import,
    Share(crate::pages::ShareTarget),
    Note(Song),
    SongMenu {
        song: Song,
        extra: Vec<SongMenuExtra>,
        at: (f32, f32),
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum SongMenuExtra {
    RemoveFromPlaylist(PlaylistId),
    NotThisSong,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowOp {
    Minimize,
    ToggleMaximize,
    ToggleFullscreen,
    LeaveFullscreen,
    Close,
    Raise,
    /// The mini player in one of its looks; `None` brings the full window back.
    Mini(Option<crate::window::mini::MiniLook>),
}

/// What saving `songs` would do: the songs to save (local files and saved ones left out) and how many were saved already.
pub fn save_many_plan(songs: &[Song], saved: &HashSet<SongId>) -> (Vec<Song>, usize) {
    let ids = saved.iter().map(|i| i.0.clone()).collect();
    let p = audio::saving::bulk::plan(songs, &ids);
    (p.to_save, p.already_saved)
}

/// The effects that need the window's context: toasts and saving many songs (07 asks about Lossless and shows its own toast).
pub fn run_ui_effect(cx: &mut AppCx, e: Effect) {
    match e {
        Effect::Toast { text, action } => {
            let action = action.map(|(label, m)| ToastAction {
                label,
                run: Box::new(move |cx: &mut AppCx| cx.msg(*m)),
            });
            cx.toasts.show(text, action);
        }
        Effect::SaveMany { songs, export, then } => {
            crate::pages::save_many(cx, songs, export);
            if let Some(m) = then {
                cx.msg(*m);
            }
        }
        _ => {}
    }
}

/// Never blocks the UI thread. `Dialog`, `Toast`, `SaveMany`, `Window`, `Quit` and `Restart` are the host's, not handled here.
pub fn run_effect(s: &Services, e: Effect) {
    match e {
        Effect::Player(c) => s.player.send(c),
        Effect::After(wait, m) => {
            let post = s.post.clone();
            s.rt.spawn(async move {
                tokio::time::sleep(wait).await;
                post.send(*m);
            });
        }
        Effect::Pref(Pref::Volume(v)) => s.store.settings.set_volume(v),
        Effect::Pref(Pref::SidePanel(on)) => s.store.settings.set_side_panel(on),
        Effect::Pref(Pref::PlaylistGrid(on)) => s.store.settings.set_playlist_grid(on),
        Effect::Pref(Pref::MiniWide(on)) => s.store.settings.set_mini_wide(on),
        Effect::Pref(Pref::MiniSkin(on)) => s.store.settings.set_mini_skin(on),
        Effect::Pref(Pref::SkinName(name)) => s.store.settings.set_mini_skin_name(name.as_deref()),
        Effect::Pref(Pref::MiniEq(on)) => s.store.settings.set_mini_eq(on),
        Effect::Pref(Pref::MiniPl(on)) => s.store.settings.set_mini_pl(on),
        Effect::Pref(Pref::GridTile(w)) => s.store.settings.set_grid_tile(w),
        Effect::Pref(Pref::Artists { before, after }) => s.store.settings.change_picked_artists(&before, &after),
        Effect::Load(key @ LoadKey::ArtistSearch(_)) => crate::pages::artists::run_load(s, key),
        Effect::Pref(Pref::SpaceTipShown) => s.store.settings.set_space_tip_shown(),
        Effect::Pref(Pref::LyricsShift(song, ms)) => s.store.settings.set_lyrics_shift(&song.0, ms),
        Effect::Pref(Pref::LyricsPick(song, pick)) => s.store.settings.set_lyrics_pick(&song.0, pick.as_deref()),
        Effect::Load(key @ (LoadKey::Lyrics { .. } | LoadKey::LyricsFrom { .. })) => {
            crate::pages::lyrics::run_load(s, key)
        }
        Effect::Load(key @ LoadKey::Mood(..)) => crate::pages::mood::run_load(s, key),
        Effect::Load(key @ LoadKey::HomeArtists(_)) => crate::pages::library::run_load(s, key),
        Effect::PickMusicFolder => crate::pages::library::run_pick_folder(s),
        Effect::Load(key @ LoadKey::Mixes(_)) => crate::pages::home::run_load(s, key),
        Effect::Load(key @ LoadKey::Discover(..)) => crate::pages::home_discover::run_load(s, key),
        Effect::Load(key @ LoadKey::Related(_)) => crate::pages::no_lyrics::run_load(s, key),
        Effect::Load(key @ (LoadKey::Search { .. } | LoadKey::Suggest(_))) => crate::pages::search::run_load(s, key),
        Effect::Load(key @ (LoadKey::Page(..) | LoadKey::Artist(..) | LoadKey::ArtistLookup(_))) => {
            crate::pages::song_list::run_found_load(s, key)
        }
        Effect::Playlist(op) => crate::pages::song_list::run_playlist(s, op),
        Effect::Pref(Pref::PlaylistOrder(id, o)) => s.store.orders.set(id, o),
        Effect::Pref(Pref::RecentSearchAdd(q)) => s.store.recent_searches.add(&q),
        Effect::Pref(Pref::RecentSearchRemove(q)) => s.store.recent_searches.remove(&q),
        Effect::Pref(Pref::RecentSearchClear) => s.store.recent_searches.clear(),
        Effect::CheckCopies(c) => crate::pages::library::run_check(s, c),
        Effect::Restore(RestoreOp::Forget) => s.store.restore.forget(),
        Effect::Restore(op) => run_restore(s, op),
        Effect::NotSuggested(id) => s.for_you.dont_suggest(&id.0),
        // same calls as the song menu's Save / Remove from saved
        Effect::Save(song) => {
            let dl = s.downloads.clone();
            s.rt.spawn(async move { dl.save(song, false, false).await });
        }
        Effect::Unsave(id) => {
            let dl = s.downloads.clone();
            s.rt.spawn(async move { dl.remove(&id.0).await });
        }
        // the host's (see run_ui_effect and the doc above) or handled elsewhere
        Effect::SaveMany { .. }
        | Effect::Toast { .. }
        | Effect::Dialog(_)
        | Effect::Window(_)
        | Effect::Restart
        | Effect::Quit
        | Effect::RefreshMusicFolder => {}
    }
}

static RESTORE_RUN: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>> = std::sync::Mutex::new(None);

/// Download N songs / Stop on the restore card. Not wifi-only: the brief says `wifi_only: false`.
fn run_restore(s: &Services, op: RestoreOp) {
    use crate::{DataMsg, Msg};
    let mut slot = RESTORE_RUN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(stop) = slot.take() {
        let _ = stop.send(());
    }
    let (restore, post) = (s.store.restore.clone(), s.post.clone());
    let view = move |status| {
        Msg::Data(DataMsg::Restore(crate::RestoreView {
            ids: restore.ids(),
            status: Some(status),
        }))
    };
    if op != RestoreOp::Run {
        post.send(view(store::RestoreStatus::Idle));
        return;
    }
    post.send(view(store::RestoreStatus::Running));
    let (restore, db, downloads, rt) = (
        s.store.restore.clone(),
        s.store.db.clone(),
        s.downloads.clone(),
        s.rt.clone(),
    );
    let (tx, mut stop) = tokio::sync::oneshot::channel();
    *slot = Some(tx);
    // `RestoreQueue::run` is not Send (async closure), so it gets its own thread; Stop drops the walk at the next await
    std::thread::spawn(move || {
        let save = async |song| downloads.save(song, true, true).await;
        let status = rt.block_on(async {
            tokio::select! {
                st = restore.run(&db, save, false, || false) => Some(st),
                _ = &mut stop => None, // the stopper already posted
            }
        });
        if let Some(status) = status {
            post.send(view(status));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{song, with_fake_cx};

    #[test]
    fn plan_skips_local_and_saved() {
        let saved: HashSet<SongId> = [SongId("b".into())].into();
        let songs = [song("a"), song("b"), song("local:/x.mp3"), song("c")];
        let (fresh, already) = save_many_plan(&songs, &saved);
        assert_eq!(fresh.iter().map(|s| s.id.0.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        assert_eq!(already, 1);
    }

    #[test]
    fn toast_effect_reaches_toasts() {
        with_fake_cx(|cx| {
            run_ui_effect(
                cx,
                Effect::Toast {
                    text: "Saved".into(),
                    action: None,
                },
            );
            assert_eq!(cx.toasts.current(), Some("Saved"));
        });
    }

    #[test]
    fn toast_action_sends_its_msg() {
        with_fake_cx(|cx| {
            let m = Msg::Tick(1.0);
            run_ui_effect(
                cx,
                Effect::Toast {
                    text: "Gone".into(),
                    action: Some(("Undo".into(), Box::new(m.clone()))),
                },
            );
            let mut t = std::mem::take(&mut *cx.toasts);
            t.press(cx);
            assert_eq!(cx.take_queued_for_test(), vec![m]);
        });
    }

    #[test]
    fn save_many_hands_to_07() {
        with_fake_cx(|cx| {
            let then = Msg::Tick(2.0);
            run_ui_effect(
                cx,
                Effect::SaveMany {
                    songs: vec![song("a")],
                    export: true,
                    then: Some(Box::new(then.clone())),
                },
            );
            assert_eq!(cx.take_queued_for_test(), vec![then]);
            assert!(cx.toasts.current().is_some(), "save_many shows what it saves");
        });
    }

    #[test]
    fn notice_shows_without_a_toast() {
        let mut h = crate::testkit::Harness::start(1280, 800);
        h.wait_until("the player's notice as the toast", |h| {
            h.state.detail.notice = Some("Connection is slow".into());
            h.toast().as_deref() == Some("Connection is slow")
        });
    }
}
