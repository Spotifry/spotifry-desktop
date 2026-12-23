use super::pairing::copied;
use super::*;
use crate::testkit::{Harness, song, sync_options};
use crate::{DataMsg, FakeSync, Msg, NavMsg, PairProblem, Route, ShellMsg, SyncCmd, SyncStatus, SyncView};
use engine::{Key, Mods, id, sub};
use platform::sync::{KeyId, PORT, PairingState};
use std::time::{Duration, Instant};
use store::Loss;

const PIXEL: KeyId = [1; 32];
const TABLET: KeyId = [2; 32];
const CODE: &str = "spotifry-sync:1?h=192.168.1.20&p=47821&k=key&s=secret";
const LOSS: Loss = Loss {
    songs: 61,
    playlists: 4,
    notes: 21,
};

/// The window on Settings > Sync, over a sync that only writes down what it is told.
struct Desk {
    h: Harness,
    fake: FakeSync,
}

fn paired(phones: &[(KeyId, &str)]) -> SyncView {
    SyncView {
        status: SyncStatus::Listening,
        phones: phones.iter().map(|(id, name)| (*id, name.to_string(), None)).collect(),
        ..Default::default()
    }
}

fn showing(secs: u64) -> SyncView {
    SyncView {
        status: SyncStatus::Listening,
        pairing: PairingState::Showing {
            until: Instant::now() + Duration::from_secs(secs),
        },
        code: Some(CODE.into()),
        ..Default::default()
    }
}

fn confirm(phone: KeyId, name: &str) -> SyncView {
    SyncView {
        status: SyncStatus::Listening,
        pairing: PairingState::Confirm {
            phone,
            name: name.into(),
            digits: "482913".into(),
        },
        ..Default::default()
    }
}

fn pairing(pairing: PairingState) -> SyncView {
    SyncView {
        pairing,
        ..Default::default()
    }
}

fn problem(problem: PairProblem, status: SyncStatus) -> SyncView {
    SyncView {
        problem: Some(problem),
        status,
        ..Default::default()
    }
}

fn asking(phone: KeyId) -> SyncView {
    SyncView {
        asking: Some((phone, LOSS)),
        ..paired(&[(PIXEL, "Pixel 8"), (TABLET, "Tablet")])
    }
}

impl Desk {
    fn new(view: SyncView) -> Desk {
        Desk::sized(1280, 840, view)
    }

    fn sized(w: u32, h: u32, view: SyncView) -> Desk {
        let mut fake = None;
        let h = Harness::start_with(w, h, |s| {
            let (sync, f) = FakeSync::start(sync_options());
            s.sync = sync;
            s.store.settings.set_settings_group("Sync");
            fake = Some(f);
        });
        let mut d = Desk { h, fake: fake.unwrap() };
        d.h.post(Msg::Nav(NavMsg::Go(Route::Settings)));
        d.show(view);
        d.rest();
        d
    }

    /// `view` as the answer to the last `Pair`.
    fn show(&mut self, view: SyncView) {
        let attempt = self.fake.attempt();
        self.show_as_is(SyncView { attempt, ..view });
    }

    fn show_as_is(&mut self, view: SyncView) {
        self.fake.view.send_replace(view.clone());
        self.h.wait_until("the state", |h| h.state.data.sync == view);
        self.h.frame();
        self.h.frame();
    }

    /// Longer than a new question refuses answers, and than any fade.
    fn rest(&mut self) {
        for _ in 0..40 {
            self.h.frame();
        }
    }

    fn opened(view: SyncView) -> Desk {
        let mut d = Desk::new(SyncView::default());
        d.h.click(id("sync.pair"));
        d.sent_only(SyncCmd::Pair(d.fake.attempt()));
        d.show(view);
        d.rest();
        d
    }

    #[track_caller]
    fn sent_only(&mut self, c: SyncCmd) {
        assert_eq!(self.fake.sent(), [c]);
    }

    #[track_caller]
    fn says(&mut self, words: &[&str]) {
        for w in words {
            assert!(self.h.has_text(w), "no {w:?}");
        }
    }

    #[track_caller]
    fn silent(&mut self, words: &[&str]) {
        for w in words {
            assert!(!self.h.has_text(w), "{w:?} is there");
        }
    }

    /// Tab until the box has a visible focus, then Enter.
    fn by_keys(&mut self, on: engine::Id) {
        self.tab_to(on);
        self.h.key(Key::Enter, Mods::default());
    }

    fn tab_to(&mut self, on: engine::Id) {
        for _ in 0..60 {
            self.h.key(Key::Tab, Mods::default());
            if self.h.is_focused(on) {
                assert!(self.h.focus_ring_shown());
                return;
            }
        }
        panic!("Tab never reaches it");
    }

    fn escape(&mut self) {
        self.h.key(Key::Escape, Mods::default());
    }

    fn new_song(&mut self, id: &str) {
        let player = model::PlayerState {
            song: Some(song(id)),
            queue: vec![song(id)],
            ..Default::default()
        };
        self.h.post(Msg::Data(DataMsg::Player(player)));
        self.h.frame();
        self.h.frame();
    }
}

fn phone_row(i: u64) -> engine::Id {
    sub(id("sync.phone"), i)
}

#[test]
fn each_state_has_its_own_words() {
    let mut d = Desk::new(SyncView::default());
    d.says(&["No phone paired", "Sync with your phone", "Pair a phone"]);
    d.silent(&["Pair another phone", "Unpair", "Your phone starts each sync"]);

    let mut view = paired(&[(PIXEL, "Pixel 8")]);
    d.show(view.clone());
    d.says(&[
        "Pixel 8 · not synced yet",
        "Not synced yet",
        "Unpair",
        "Pair another phone",
        "Your phone starts each sync",
    ]);
    d.silent(&["Sync with your phone", "Try again"]);
    view.phones[0].2 = Some(1_766_500_000_000);
    d.show(view.clone());
    d.says(&["Pixel 8 · synced 2", "Last synced 2"]);
    view.status = SyncStatus::Syncing;
    d.show(view.clone());
    d.says(&["Pixel 8 · syncing", "Syncing…"]);
    view.status = SyncStatus::PortTaken;
    d.show(view.clone());
    d.says(&["Pixel 8 · can't sync", &format!("port {PORT}"), "Try again"]);
    d.h.click(id("sync.retry"));
    assert_eq!(d.fake.sent(), [SyncCmd::Retry]);
    view.status = SyncStatus::Failed("The last sync didn't finish.".into());
    d.show(view.clone());
    d.says(&[
        "Pixel 8 · sync problem",
        "The last sync didn't finish. If it keeps happening",
    ]);
    d.silent(&["Try again"]);
}

#[test]
fn several_phones_each_have_a_row() {
    let mut view = paired(&[(PIXEL, "Pixel 8"), (TABLET, "Tablet")]);
    view.phones[1].2 = Some(1_766_500_000_000);
    let mut d = Desk::new(view);
    d.says(&[
        "2 phones · synced 2",
        "Unpair Pixel 8",
        "Unpair Tablet",
        "Not synced yet",
        "Last synced 2",
        "Pair another phone",
    ]);
    d.h.click(phone_row(1));
    d.says(&["Unpair Tablet?"]);
    d.h.click(id("app.dlg.ok"));
    assert_eq!(d.fake.sent(), [SyncCmd::Unpair(TABLET)]);
    d.rest();
    d.h.click(id("sync.pair"));
    d.says(&["Scan this with your phone"]);
    d.sent_only(SyncCmd::Pair(d.fake.attempt()));
}

#[test]
fn unpair_asks_first() {
    let mut d = Desk::new(paired(&[(PIXEL, "Pixel 8")]));
    d.by_keys(phone_row(0));
    d.says(&[
        "Unpair Pixel 8?",
        "Everything already on your phone and this computer stays.",
    ]);
    assert_eq!(d.fake.sent(), []);
    d.escape();
    d.rest();
    d.silent(&["Unpair Pixel 8?"]);
    assert_eq!(d.fake.sent(), []);
    d.by_keys(phone_row(0));
    d.by_keys(id("app.dlg.ok"));
    assert_eq!(d.fake.sent(), [SyncCmd::Unpair(PIXEL)]);
}

#[test]
fn the_code_goes_once_it_is_used_or_over() {
    let shown = id("sync.qr");
    let mut d = Desk::opened(showing(108));
    d.says(&[
        "Scan this with your phone",
        "tap Scan the code",
        "1:4",
        " left",
        "No camera?",
        "Copy code",
    ]);
    assert!(d.h.shows(shown));
    d.show(confirm(PIXEL, "Pixel 8"));
    assert!(!d.h.shows(shown), "a phone has scanned it");

    let mut d = Desk::opened(showing(108));
    d.show(pairing(PairingState::Expired));
    assert!(!d.h.shows(shown));
    d.says(&["This code no longer works"]);

    // its time is up although nothing has said so yet
    let mut d = Desk::opened(showing(100));
    d.show(showing(2));
    assert!(d.h.shows(shown));
    d.h.wait_until("the code to go", |h| !h.shows(shown));
    d.says(&["This code no longer works"]);
    d.silent(&[" left"]);
}

#[test]
fn the_code_shows_only_once_there_is_one() {
    let mut d = Desk::opened(SyncView::default());
    d.says(&["Scan this with your phone", "Making the code…"]);
    d.silent(&[" left", "Copy code"]);
    assert!(!d.h.shows(id("sync.qr")));
}

#[test]
fn copy_gives_exactly_the_code() {
    let mut got = String::new();
    let said = copied(CODE, |t| {
        got = t.into();
        true
    });
    assert_eq!((got.as_str(), said), (CODE, "Copied. Paste it on your phone."));
    assert_eq!(copied(CODE, |_| false), "Couldn't copy the code. Try again.");
    // not pressed: that would replace what the person at this computer has copied
    Desk::opened(showing(100)).tab_to(id("sync.copy"));
}

#[test]
fn an_expired_code_leads_to_help_and_a_new_code() {
    let mut d = Desk::opened(pairing(PairingState::Expired));
    d.says(&[
        "Make a new one and scan it with your phone.",
        "Wi-Fi or a firewall may block it.",
    ]);
    d.silent(&["2 minutes"]);
    d.by_keys(id("sync.help"));
    d.says(&[
        "If your phone can't connect",
        &format!("allow port {PORT} for both TCP and UDP"),
    ]);
    d.by_keys(id("sync.again"));
    d.sent_only(SyncCmd::Pair(d.fake.attempt()));
    d.show(showing(120));
    d.says(&["Scan this with your phone"]);
    d.by_keys(id("sync.cancel"));
    d.rest();
    d.silent(&["Scan this with your phone"]);
    d.sent_only(SyncCmd::CancelPairing(d.fake.attempt()));
}

#[test]
fn digits_are_answered_for_the_phone_on_screen() {
    for (button, yes) in [("sync.match", true), ("sync.differ", false)] {
        let mut d = Desk::opened(confirm(PIXEL, "Pixel 8"));
        d.says(&[
            "Do the digits match?",
            "Pixel 8 should show the same 6 digits.",
            "482 913",
        ]);
        d.h.key(Key::Enter, Mods::default());
        assert_eq!(d.fake.sent(), [], "Enter alone is no answer");
        d.by_keys(id(button));
        let sent = d.fake.sent();
        assert_eq!(sent[0], SyncCmd::AnswerPairing(PIXEL, yes));
        assert_eq!(sent.len(), if yes { 1 } else { 2 });
    }
}

#[test]
fn a_click_meant_for_what_was_there_before_is_no_yes() {
    let mut d = Desk::opened(showing(100));
    d.show(confirm(PIXEL, "Pixel 8"));
    d.h.click(id("sync.match"));
    assert_eq!(d.fake.sent(), []);
    d.rest();
    d.h.click(id("sync.match"));
    // the second half of a double click, now over Cancel
    d.h.click(id("sync.cancel"));
    assert_eq!(d.fake.sent(), [SyncCmd::AnswerPairing(PIXEL, true)]);
}

fn answered(known: bool) -> Desk {
    let mut d = Desk::opened(showing(100));
    let mut view = confirm(PIXEL, "Pixel 8");
    if known {
        view.phones = paired(&[(PIXEL, "Pixel 8")]).phones;
    }
    d.show(view);
    d.rest();
    d.h.click(id("sync.match"));
    d.rest();
    assert_eq!(d.fake.sent(), [SyncCmd::AnswerPairing(PIXEL, true)]);
    d.says(&["Saving a backup"]);
    d.silent(&["482 913", "They match", "They don't"]);
    d
}

#[test]
fn a_yes_saves_a_backup_and_then_closes() {
    let mut d = answered(false);
    d.show(paired(&[(PIXEL, "Pixel 8")]));
    d.rest();
    d.silent(&["Saving a backup", "Scan this"]);
    d.says(&["Not synced yet"]);
}

#[test]
fn a_cancel_during_the_backup_tells_which_it_was() {
    let mut d = answered(false);
    d.h.click(id("sync.cancel"));
    d.sent_only(SyncCmd::CancelPairing(d.fake.attempt()));
    d.says(&["Cancelling…"]);
    d.show(SyncView::default());
    d.rest();
    d.silent(&["Cancelling…", "is paired"]);
    d.says(&["No phone paired"]);

    let mut d = answered(false);
    d.h.click(id("sync.cancel"));
    d.show(paired(&[(PIXEL, "Pixel 8")]));
    d.says(&["Pixel 8 is paired", "It was saved before you cancelled."]);
    d.by_keys(id("sync.ok"));
    d.rest();
    d.silent(&["Pixel 8 is paired"]);

    // it was paired all along
    let mut d = answered(true);
    d.h.click(id("sync.cancel"));
    d.show(paired(&[(PIXEL, "Pixel 8")]));
    d.rest();
    d.silent(&["Pixel 8 is paired", "Cancelling…"]);
}

#[test]
fn a_pairing_that_failed_says_why() {
    let taken = format!("port {PORT}");
    for (problem_, status, words) in [
        (
            PairProblem::NoPort,
            SyncStatus::PortTaken,
            ["Couldn't start pairing", &taken],
        ),
        (
            PairProblem::NoPort,
            SyncStatus::Failed("Sync couldn't start: no such device".into()),
            [
                "Couldn't start pairing",
                "Sync couldn't start: no such device. Try again.",
            ],
        ),
        (
            PairProblem::NoAddress,
            SyncStatus::Off,
            ["This computer isn't on a local network", "then try again"],
        ),
        (
            PairProblem::NoBackup,
            SyncStatus::Listening,
            ["Couldn't save a backup", "Nothing changed."],
        ),
        (
            PairProblem::NotSaved,
            SyncStatus::Listening,
            ["Couldn't save the phone", "make a new code"],
        ),
    ] {
        let mut d = if matches!(problem_, PairProblem::NoBackup | PairProblem::NotSaved) {
            let mut d = answered(false);
            d.show(problem(problem_, status));
            d
        } else {
            Desk::opened(problem(problem_, status))
        };
        d.says(&words);
        d.by_keys(id("sync.again"));
        d.sent_only(SyncCmd::Pair(d.fake.attempt()));
        d.show(SyncView::default());
        d.says(&["Making the code…"]);
        d.escape();
        d.sent_only(SyncCmd::CancelPairing(d.fake.attempt()));
    }
}

#[test]
fn leaving_the_page_cancels() {
    let mut d = Desk::opened(showing(100));
    d.h.post(Msg::Nav(NavMsg::Go(Route::Radio)));
    d.rest();
    d.sent_only(SyncCmd::CancelPairing(d.fake.attempt()));
    d.silent(&["Scan this with your phone"]);

    let mut d = Desk::opened(showing(100));
    d.h.post(Msg::Shell(ShellMsg::Mini(true)));
    d.h.frame();
    d.h.frame();
    d.sent_only(SyncCmd::CancelPairing(d.fake.attempt()));
}

#[test]
fn a_new_song_leaves_the_pairing_open() {
    let mut d = Desk::opened(showing(100));
    for (view, words) in [
        (showing(100), "Scan this with your phone"),
        (confirm(PIXEL, "Pixel 8"), "Do the digits match?"),
        (pairing(PairingState::Expired), "This code no longer works"),
    ] {
        d.show(view);
        d.new_song("first");
        d.new_song("second");
        d.says(&[words]);
    }
    assert_eq!(d.fake.sent(), []);
}

#[test]
fn the_removal_question_stays_until_it_is_answered() {
    let mut d = Desk::new(SyncView::default());
    d.h.post(Msg::Nav(NavMsg::Go(Route::Radio)));
    d.rest();
    let words = ["Remove these from this computer?", "They are no longer on Pixel 8."];
    d.show(asking(PIXEL));
    d.says(&words);
    d.says(&["61", "songs in playlists", "notes, trims, artists and stations"]);
    d.rest();
    d.escape();
    d.h.key(Key::Enter, Mods::default());
    d.h.click_at(20.0, 400.0);
    d.h.key(
        Key::Char('1'),
        Mods {
            ctrl: true,
            ..Default::default()
        },
    );
    assert_eq!(*d.h.state.nav.current(), Route::Radio);
    d.new_song("first");
    d.new_song("second");
    d.h.post(Msg::Nav(NavMsg::Go(Route::Settings)));
    d.rest();
    d.says(&words);
    assert_eq!(d.fake.sent(), []);

    // away in the mini player, where it doesn't fit, and back after it
    d.h.post(Msg::Shell(ShellMsg::Mini(true)));
    d.rest();
    d.h.post(Msg::Shell(ShellMsg::Mini(false)));
    d.rest();
    d.says(&words);
    d.by_keys(id("sync.keep"));
    assert_eq!(d.fake.sent(), [SyncCmd::Remove(PIXEL, false)]);
}

#[test]
fn a_double_click_does_not_answer_the_next_question() {
    let mut d = Desk::new(asking(PIXEL));
    d.says(&["waiting for your answer"]);
    d.h.click(id("sync.remove"));
    d.h.click(id("sync.remove"));
    assert_eq!(d.fake.sent(), [SyncCmd::Remove(PIXEL, true)]);
    d.show(asking(TABLET));
    d.says(&["They are no longer on Tablet."]);
    d.h.click(id("sync.remove"));
    assert_eq!(d.fake.sent(), []);
    d.rest();
    d.h.click(id("sync.remove"));
    assert_eq!(d.fake.sent(), [SyncCmd::Remove(TABLET, true)]);
    d.show(paired(&[(PIXEL, "Pixel 8")]));
    d.rest();
    d.silent(&["Remove these"]);
}

#[test]
fn the_question_waits_over_an_open_pairing() {
    let mut d = Desk::opened(showing(100));
    let mut view = showing(100);
    view.phones = paired(&[(TABLET, "Tablet")]).phones;
    d.show(SyncView {
        asking: Some((TABLET, LOSS)),
        ..view.clone()
    });
    d.rest();
    d.says(&["Remove these from this computer?"]);
    d.silent(&["Scan this with your phone"]);
    d.show(view);
    d.says(&["Scan this with your phone"]);
    assert_eq!(d.fake.sent(), []);
}

/// A second click after the answer, at the same place on the screen, is for the question and not for what was under it.
#[test]
fn an_answer_does_not_reach_what_the_question_covered() {
    let covered = |mut view: SyncView| {
        view.phones = paired(&[(TABLET, "Tablet")]).phones;
        let asks = SyncView {
            asking: Some((TABLET, LOSS)),
            ..view.clone()
        };
        (view, asks)
    };
    let (view, asks) = covered(confirm(PIXEL, "Pixel 8"));
    let mut d = Desk::opened(view.clone());
    d.show(asks);
    // the other way round: a click meant for "They match"
    d.h.click(id("sync.remove"));
    assert_eq!(d.fake.sent(), []);
    d.rest();
    d.h.click(id("sync.remove"));
    d.show(view.clone());
    d.h.click(id("sync.match"));
    d.h.key(Key::Enter, Mods::default());
    assert_eq!(d.fake.sent(), [SyncCmd::Remove(TABLET, true)]);
    d.rest();
    d.h.click(id("sync.match"));
    d.sent_only(SyncCmd::AnswerPairing(PIXEL, true));

    let (view, asks) = covered(SyncView::default());
    for enter in [false, true] {
        let mut d = Desk::new(view.clone());
        d.h.click(phone_row(0));
        d.rest();
        d.show(asks.clone());
        d.rest();
        d.h.click(id("sync.keep"));
        d.show(view.clone());
        if enter {
            d.h.key(Key::Enter, Mods::default());
        } else {
            d.h.click(id("app.dlg.ok"));
        }
        d.sent_only(SyncCmd::Remove(TABLET, false));
        d.says(&["Unpair Tablet?"]);
        d.rest();
        d.h.click(id("app.dlg.ok"));
        d.sent_only(SyncCmd::Unpair(TABLET));
    }
}

#[test]
fn a_new_pairing_ignores_what_is_left_of_the_old_one() {
    let mut d = answered(false);
    let old = d.h.state.data.sync.clone();
    d.h.post(Msg::Nav(NavMsg::Go(Route::Radio)));
    d.rest();
    d.sent_only(SyncCmd::CancelPairing(1));
    d.h.post(Msg::Nav(NavMsg::Go(Route::Settings)));
    d.rest();
    d.h.click(id("sync.pair"));
    d.sent_only(SyncCmd::Pair(2));
    let closed = SyncView {
        attempt: 1,
        ..SyncView::default()
    };
    let saved = SyncView {
        attempt: 1,
        ..paired(&[(PIXEL, "Pixel 8")])
    };
    let failed = SyncView {
        attempt: 1,
        ..problem(PairProblem::NoBackup, SyncStatus::Listening)
    };
    for left in [old, closed, saved, failed] {
        d.show_as_is(left);
        d.rest();
        d.says(&["Making the code…"]);
        d.silent(&["Do the digits match?", "Couldn't save a backup"]);
    }
    assert_eq!(d.fake.sent(), []);
    d.show(showing(100));
    assert!(d.h.shows(id("sync.qr")));
    d.escape();
    d.sent_only(SyncCmd::CancelPairing(2));
}

#[test]
fn trying_the_port_again_is_seen() {
    let taken = SyncView {
        status: SyncStatus::PortTaken,
        ..paired(&[(PIXEL, "Pixel 8")])
    };
    let mut d = Desk::new(taken);
    d.silent(&["Trying…"]);
    d.h.click(id("sync.retry"));
    d.says(&["Trying…"]);
    d.h.click(id("sync.retry"));
    d.sent_only(SyncCmd::Retry);
    d.rest();
    d.rest();
    d.silent(&["Trying…"]);
    d.h.click(id("sync.retry"));
    d.sent_only(SyncCmd::Retry);
}

#[test]
fn losses_are_counted_in_words() {
    let lines = |songs, playlists, notes| {
        question::losses(&Loss {
            songs,
            playlists,
            notes,
        })
    };
    assert_eq!(lines(1204, 0, 0), [("1,204".into(), "songs in playlists")]);
    assert_eq!(
        lines(1, 1, 1),
        [
            ("1".into(), "song in a playlist"),
            ("1".into(), "playlist"),
            ("1".into(), "note, trim, artist or station"),
        ]
    );
}

#[test]
fn a_lost_count_is_never_cut() {
    let style = engine::TextStyle::albert(15.0, 700).tabular().lines(1);
    let needs = |n: &str| engine::testing::ui_only().measure_text(n, &style).0;
    for (songs, shown) in [(1, "1"), (334, "334"), (1204, "1,204"), (12_345, "12,345")] {
        let loss = Loss {
            songs,
            playlists: 2,
            notes: 0,
        };
        let mut d = Desk::new(SyncView {
            asking: Some((PIXEL, loss)),
            ..paired(&[(PIXEL, "Pixel 8")])
        });
        d.says(&[shown]);
        let [big, small] = [0, 1].map(|i| d.h.rect(sub(id("sync.loss"), i)));
        assert!(
            big.w >= needs(shown),
            "{shown} needs {} and has {}",
            needs(shown),
            big.w
        );
        assert_eq!(big.x + big.w, small.x + small.w, "{shown}");
    }
}

/// Puts these in the stored list, as a sync would.
fn with_add_ons(d: &mut Desk, list: serde_json::Value) {
    let list = list.as_array().unwrap().clone();
    d.h.settings().change_add_ons(|l| *l = list);
    d.rest();
}

#[test]
fn an_add_on_from_the_phone_is_shown_until_it_is_opened() {
    let entry = |key: &str, name: &str, on: bool, from: Option<&str>| serde_json::json!({"key": key, "base": format!("https://{key}.example"), "name": name, "on": on, "from": from});
    let mut d = Desk::new(paired(&[(PIXEL, "Pixel 8")]));
    with_add_ons(
        &mut d,
        serde_json::json!([
            entry("mine", "Mine", false, None),
            entry("used", "Used", true, Some("Pixel 8")),
            entry(
                "new",
                &format!("New\u{202E}one{}", "x".repeat(100)),
                false,
                Some("Pixel\u{202E} 8")
            ),
        ]),
    );
    let name = format!("Newone{}…", "x".repeat(18));
    d.says(&[
        &format!("New add-on: {name}"),
        "It came from Pixel 8 and is off on this computer.",
        "Open add-ons",
    ]);
    d.silent(&["New add-on: Mine", "New add-on: Used"]);
    d.by_keys(sub(id("sync.add-on"), 0));
    d.rest();
    d.says(&["Lossless", "Add an add-on"]);
    let stored = d.h.settings().add_ons_raw().unwrap();
    assert!(!stored.contains("from") && stored.contains("new.example"), "{stored}");
    d.h.post(Msg::Nav(NavMsg::Go(Route::Radio)));
    d.rest();
    d.h.settings().set_settings_group("Sync");
    d.h.post(Msg::Nav(NavMsg::Go(Route::Settings)));
    d.rest();
    d.says(&["Pixel 8 · not synced yet"]);
    d.silent(&["New add-on"]);
}

#[test]
fn names_from_outside_stay_short_and_in_their_place() {
    assert_eq!(phone_name("Pixel 8"), "Pixel 8");
    let long = phone_name(&"x".repeat(200));
    assert_eq!(long, format!("{}…", "x".repeat(24)));
    // turned around by a hidden mark, and nothing but hidden marks
    assert_eq!(phone_name("Pixel\u{202E}8"), "Pixel8");
    assert_eq!(phone_name("\u{200B}"), "Unnamed phone");
    // accents stacked on one letter, 200 bytes; those of real words stay
    assert_eq!(
        phone_name(&format!("Z{}", "\u{0301}".repeat(100)))
            .matches('\u{0301}')
            .count(),
        3
    );
    for real in ["Ti\u{0302}\u{0301}ng", "ที่นี่", "हिन्दी", "👩‍👩‍👧"] {
        assert!(phone_name(real).contains(real), "{real}");
    }
    let arabic = phone_name("هاتف آنا");
    assert_eq!(arabic, "\u{200E}\u{2068}هاتف آنا\u{2069}");

    let normal = {
        let mut d = Desk::new(paired(&[(PIXEL, "Pixel 8")]));
        d.h.rect(phone_row(0))
    };
    for name in [
        "x".repeat(200),
        format!("Z{}", "\u{0301}".repeat(100)),
        "هاتف آنا الجديد ".repeat(6),
    ] {
        let mut d = Desk::new(paired(&[(PIXEL, &name)]));
        assert_eq!(d.h.rect(phone_row(0)), normal, "{name}");
    }
}

#[test]
fn everything_fits_the_smallest_window() {
    for view in [
        showing(100),
        confirm(PIXEL, &"x".repeat(200)),
        pairing(PairingState::Expired),
        asking(PIXEL),
    ] {
        let mut d = Desk::sized(720, 480, SyncView::default());
        d.h.click(id("sync.pair"));
        d.show(view);
        d.rest();
        for button in ["sync.cancel", "sync.differ", "sync.keep"] {
            if d.h.shows(id(button)) {
                let r = d.h.rect(id(button));
                assert!(r.y > 300.0 && r.y + r.h <= 480.0 - 16.0, "{button} at {r:?}");
            }
        }
    }
}
