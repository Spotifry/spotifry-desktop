use rand::{RngExt, SeedableRng, rngs::StdRng, seq::SliceRandom};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use store::*;

const U1: &str = "11111111111111111111111111111111";
const U2: &str = "22222222222222222222222222222222";
const U3: &str = "33333333333333333333333333333333";

type Key = (String, String);

fn id(kind: &str, key: &str) -> Key {
    (kind.into(), key.into())
}

fn marker() -> Key {
    id("cleared", "listening")
}

fn is_playlist_kind(kind: &str) -> bool {
    matches!(kind, "playlist" | "member" | "order")
}

/// The playlist an item belongs to.
fn uid_of((kind, key): &Key) -> Option<&str> {
    is_playlist_kind(kind).then(|| key.split('/').next().unwrap())
}

fn number(v: Option<&Value>, field: &str) -> i64 {
    v.and_then(|v| v[field].as_i64()).unwrap_or(0)
}

/// A side's items by the rule in the format: the copy, with its `set`, without its `gone`.
fn now_of(copy: &Items, c: &Changes) -> Items {
    let cleared = c.set.contains_key(&marker());
    let mut now = copy.clone();
    now.retain(|k, _| !c.gone.contains(k) && !(cleared && matches!(k.0.as_str(), "play" | "listen" | "history")));
    now.extend(c.set.clone());
    now
}

fn renamed(items: &Items, assign: &BTreeMap<String, String>) -> Items {
    let rename = |k: &Key| match uid_of(k).and_then(|uid| Some((uid, assign.get(uid)?))) {
        Some((old, new)) => id(&k.0, &k.1.replacen(old, new, 1)),
        None => k.clone(),
    };
    items.iter().map(|(k, v)| (rename(k), v.clone())).collect()
}

fn of_kind<'a>(items: &'a Items, kind: &'a str) -> impl Iterator<Item = (&'a Key, &'a Value)> {
    items.range(id(kind, "")..).take_while(move |(k, _)| k.0 == kind)
}

/// Markers are compared by `id` only.
fn same(kind: &str, a: Option<&Value>, b: Option<&Value>) -> bool {
    match kind {
        "cleared" => a.map(|v| &v["id"]) == b.map(|v| &v["id"]),
        _ => a == b,
    }
}

fn trim_history(items: &mut Items) {
    let mut rows: Vec<(i64, Key)> = of_kind(items, "history")
        .map(|(k, v)| (number(Some(v), "playedAt"), k.clone()))
        .collect();
    rows.sort();
    for (_, k) in rows.iter().rev().skip(20) {
        items.remove(k);
    }
}

/// The receiving side, checking that every `old` is what it has. Rows that `cleared` removes count as not there.
fn apply(now: &Items, ops: &[Op]) -> Items {
    let clear = ops.iter().find(|op| op.kind == "cleared");
    let at = clear.map_or(i64::MIN, |op| number(op.new.as_ref(), "at"));
    let mut after = now.clone();
    after.retain(|(kind, key), v| match kind.as_str() {
        "history" => number(Some(v), "playedAt") > at,
        "listen" => key.parse::<i64>().unwrap() > at,
        _ => true,
    });
    let left = after.clone();
    for op in ops {
        let k = id(&op.kind, &op.key);
        if op.kind == "history" {
            // the row may have been trimmed here, so `old` can't be checked
            if number(op.new.as_ref(), "playedAt") > number(left.get(&k), "playedAt") {
                after.insert(k, op.new.clone().unwrap());
            }
            continue;
        }
        assert!(same(&op.kind, now.get(&k), op.old.as_ref()), "{k:?}");
        assert!(!same(&op.kind, left.get(&k), op.new.as_ref()), "{k:?}");
        match &op.new {
            Some(v) => _ = after.insert(k, v.clone()),
            None => _ = after.remove(&k),
        }
    }
    trim_history(&mut after);
    after
}

fn apply_copy(copy: &Items, c: &Changes) -> Items {
    let mut after = copy.clone();
    after.retain(|k, _| !c.gone.contains(k));
    after.extend(c.set.clone());
    after
}

/// Uids that count up from 1.
fn uids() -> impl FnMut() -> String {
    let mut n = 0;
    move || {
        n += 1;
        format!("{n:032x}")
    }
}

fn uid(n: u32) -> String {
    format!("{n:032x}")
}

fn key_of(v: &Value) -> Key {
    id(v["kind"].as_str().unwrap(), v["key"].as_str().unwrap())
}

fn items_of(v: &Value) -> Items {
    v.as_array()
        .unwrap()
        .iter()
        .map(|i| (key_of(i), i["value"].clone()))
        .collect()
}

fn changes_of(v: &Value) -> Changes {
    Changes {
        set: items_of(&v["set"]),
        gone: v["gone"].as_array().unwrap().iter().map(key_of).collect(),
        keep: serde_json::from_value(v["keep"].clone()).unwrap(),
        songs: Vec::new(),
    }
}

fn result_json(m: &Merged) -> Value {
    let ops = |ops: &[Op]| -> Value {
        ops.iter()
            .map(|o| json!({"kind": o.kind, "key": o.key, "old": o.old, "new": o.new}))
            .collect()
    };
    let set: Vec<_> = m
        .copy
        .set
        .iter()
        .map(|((kind, key), v)| json!({"kind": kind, "key": key, "value": v}))
        .collect();
    let gone: Vec<_> = m
        .copy
        .gone
        .iter()
        .map(|(kind, key)| json!({"kind": kind, "key": key}))
        .collect();
    json!({"phone": ops(&m.phone), "desktop": ops(&m.desktop), "copy": {"set": set, "gone": gone},
        "assignPhone": m.assign_phone, "assignDesktop": m.assign_desktop})
}

struct Case {
    merged: Merged,
    desktop_before: Items,
    phone: Items,
    desktop: Items,
}

impl Case {
    /// The value both sides end with.
    fn both(&self, kind: &str, key: &str) -> Value {
        let k = id(kind, key);
        assert_eq!(self.phone.get(&k), self.desktop.get(&k), "{k:?}");
        self.phone.get(&k).cloned().unwrap_or(Value::Null)
    }

    fn count(&self, song: &str) -> Value {
        self.both("play", song)["count"].clone()
    }
}

/// Merges a sample, checks it against its stored result, and checks that a second sync finds nothing.
fn case(name: &str) -> Case {
    let path = format!("tests/fixtures/sync/merge_{name}.json");
    let f: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let copy = items_of(&f["copy"]);
    let (phone, desktop) = (changes_of(&f["phone"]), changes_of(&f["desktop"]));
    let refused = f["ignoreRemovals"].as_array().unwrap().iter();
    let ignore: Vec<Side> = refused
        .map(|side| match side.as_str() {
            Some("phone") => Side::Phone,
            Some("desktop") => Side::Desktop,
            _ => panic!("{side}"),
        })
        .collect();
    let merged = merge(&copy, &phone, &desktop, f["first"] == true, &ignore, &mut uids());
    assert_eq!(result_json(&merged), f["result"], "{name}");
    let phone = apply(&renamed(&now_of(&copy, &phone), &merged.assign_phone), &merged.phone);
    let desktop_before = renamed(&now_of(&copy, &desktop), &merged.assign_desktop);
    let desktop = apply(&desktop_before, &merged.desktop);
    assert_settled(&apply_copy(&copy, &merged.copy), &phone, &desktop);
    Case {
        merged,
        desktop_before,
        phone,
        desktop,
    }
}

fn library(items: &Items) -> Library {
    Library {
        items: items.clone(),
        ..Library::default()
    }
}

fn assert_settled(copy: &Items, phone: &Items, desktop: &Items) {
    let changes = |now| differences(copy, &library(now), &BTreeMap::new());
    let again = merge(copy, &changes(phone), &changes(desktop), false, &[], &mut || {
        panic!("a playlist without a uid")
    });
    assert_eq!(again, Merged::default());
}

#[test]
fn add_edit_remove_travel_both_ways() {
    let c = case("add_edit_remove_travel_both_ways");
    let kinds = [
        "note",
        "trim",
        "artist",
        "artistName",
        "notSuggested",
        "addOn",
        "station",
        "lyricsShift",
        "lyricsPick",
    ];
    for kind in kinds {
        for side in ["phone", "desktop"] {
            assert_eq!(c.both(kind, &format!("{side}-removed")), Value::Null, "{kind}");
            assert_ne!(c.both(kind, &format!("{side}-added")), Value::Null, "{kind}");
        }
    }
    assert_eq!(c.both("lyricsShift", "phone-edited"), 2);
    assert_eq!(c.both("lyricsShift", "desktop-edited"), 2);
    assert_eq!(c.both("profile", "user_name"), "phone 2");
    assert_eq!(c.both("profile", "user_bio"), Value::Null);
    assert_eq!(c.both("profile", "user_frame"), "desktop 3");

    assert_eq!(c.both("playlist", U1)["name"], "Renamed on the phone");
    assert_eq!(c.both("order", U1), json!(["b", "d", "e"]));
    for gone in ["a", "c"] {
        assert_eq!(c.both("member", &format!("{U1}/{gone}")), Value::Null);
    }
    for gone in [U2, U3] {
        assert_eq!(c.both("playlist", gone), Value::Null);
        assert_eq!(c.both("order", gone), Value::Null);
    }
    // both sent `new:12`, for different playlists
    assert_eq!(c.both("playlist", &uid(1))["name"], "Made on the phone");
    assert_eq!(c.both("playlist", &uid(2))["name"], "Made on the desktop");
    assert_eq!(c.merged.assign_phone, BTreeMap::from([("new:12".to_string(), uid(1))]));
    assert_eq!(
        c.merged.assign_desktop,
        BTreeMap::from([("new:12".to_string(), uid(2))])
    );

    for song in ["p", "d"] {
        assert_ne!(c.both("saved", song), Value::Null);
        assert_ne!(c.both("history", song), Value::Null);
        assert_eq!(c.count(song), 1);
    }
    assert_eq!(c.phone[&id("saved", "both")]["savedAt"], 5);
    assert_eq!(c.desktop[&id("saved", "both")]["savedAt"], 6);
}

#[test]
fn edit_beats_remove() {
    let c = case("edit_beats_remove");
    assert_eq!(c.both("note", "a")["text"], "desktop");
    assert_eq!(c.both("note", "b")["text"], "phone");
    assert_eq!(c.both("trim", "c"), "3,4");
    assert_eq!(c.both("profile", "user_bio"), "Hello");
    assert_eq!(c.both("playlist", U1)["name"], "P2");
    assert_eq!(c.both("order", U1), json!(["a", "b"]));
    assert_eq!(c.both("order", U2), json!(["c", "a", "b"]));
}

#[test]
fn member_added_beats_playlist_removed() {
    let c = case("member_added_beats_playlist_removed");
    assert_eq!(c.both("order", U1), json!(["b", "c"]));
    assert_eq!(c.both("member", &format!("{U1}/b"))["addedAt"], 3);
    // only removing a song doesn't save the playlist
    assert_eq!(c.both("playlist", U2), Value::Null);
}

#[test]
fn keep_beats_playlist_removed() {
    let c = case("keep_beats_playlist_removed");
    assert_eq!(c.both("order", U1), json!(["a"]));
    assert_ne!(c.both("member", &format!("{U1}/a")), Value::Null);
    assert_eq!(c.both("playlist", U2), Value::Null);
}

#[test]
fn both_renamed_phone_wins() {
    let c = case("both_renamed_phone_wins");
    assert_eq!(c.both("playlist", U1)["name"], "Phone");
    assert_eq!(c.both("trim", "a"), "3,4");
    // notes know when they were edited
    assert_eq!(c.both("note", "a")["text"], "desktop");
    assert_eq!(c.both("note", "b")["text"], "phone");
}

#[test]
fn rename_here_cover_there_keeps_both() {
    let p = case("rename_here_cover_there_keeps_both").both("playlist", U1);
    assert_eq!((&p["name"], &p["cover"]), (&json!("New name"), &json!("c".repeat(64))));
}

#[test]
fn reorder_wins_over_add() {
    let c = case("reorder_wins_over_add");
    assert_eq!(c.both("order", U1), json!(["c", "b", "a", "d"]));
    assert_eq!(c.both("order", U2), json!(["c", "b", "a", "d"]));
    assert_eq!(c.both("order", U3), json!(["b", "a", "c"]));
}

#[test]
fn plays_add_up() {
    let c = case("plays_add_up");
    assert_eq!(c.both("play", "a"), json!({"count": 8, "lastPlayedAt": 30}));
    assert_eq!(c.count("b"), 10);
    // the phone's count is below the copy without a clear
    assert_eq!(c.count("c"), 8);
}

#[test]
fn cleared_then_played_more() {
    assert_eq!(case("cleared_then_played_more").count("a"), 10);
}

#[test]
fn play_after_the_clear_survives() {
    let c = case("play_after_the_clear_survives");
    assert_eq!(c.count("a"), 1);
    assert_eq!(c.count("b"), Value::Null);
    assert_eq!(c.both("listen", "40"), Value::Null);
    assert_ne!(c.both("listen", "61"), Value::Null);
}

#[test]
fn cleared_then_played_the_same_number() {
    let c = case("cleared_then_played_the_same_number");
    assert_eq!(c.count("a"), 7);
    assert_eq!(c.count("b"), Value::Null);
}

#[test]
fn both_cleared_later_wins() {
    let c = case("both_cleared_later_wins");
    assert_eq!(c.both("cleared", "listening")["at"], 80);
    // the desktop's own 4, and the phone's 85 and 90
    assert_eq!(c.both("play", "a"), json!({"count": 6, "lastPlayedAt": 95}));
    assert_ne!(c.both("listen", "70"), Value::Null);
    assert_eq!(c.both("listen", "60"), Value::Null);
    assert_ne!(c.both("listen", "85"), Value::Null);
    assert_eq!(c.both("history", "a")["playedAt"], 95);
}

#[test]
fn history_after_the_clear_survives() {
    let c = case("history_after_the_clear_survives");
    assert_eq!(c.both("history", "b")["playedAt"], 60);
    assert_ne!(c.both("listen", "60"), Value::Null);
    for song in ["a", "d"] {
        assert_eq!(c.both("history", song), Value::Null, "{song}");
    }
    // the side that cleared keeps what it has, such as a song that was playing during the clear
    assert_ne!(c.both("listen", "48"), Value::Null);
    assert_eq!(c.both("history", "c")["playedAt"], 48);
}

#[test]
fn second_phone_does_not_cancel_a_clear() {
    let second = case("second_phone_pairs_after_a_clear");
    assert_eq!(second.desktop[&marker()]["at"], 1000);
    assert_eq!(second.phone[&marker()], json!({"id": "a".repeat(32), "at": 0}));
    assert_eq!(second.count("b"), 3);
    assert_ne!(second.both("listen", "400"), Value::Null);
    assert_ne!(second.both("history", "b"), Value::Null);

    let first = case("first_phone_gets_the_clear_later");
    assert_eq!(first.desktop_before, second.desktop);
    assert_eq!(first.desktop, second.desktop);
    for (kind, key) in [("play", "a"), ("listen", "10"), ("history", "a")] {
        assert_eq!(first.both(kind, key), Value::Null, "{kind}");
    }
    assert_eq!(first.count("b"), 3);
    assert_ne!(first.both("listen", "400"), Value::Null);
    assert_ne!(first.both("history", "b"), Value::Null);
}

#[test]
fn clearing_side_keeps_its_older_rows() {
    let c = case("clearing_side_keeps_its_older_rows");
    assert_ne!(c.both("listen", "400"), Value::Null);
    assert_eq!(c.both("listen", "700"), Value::Null);
    assert_eq!(c.both("history", "b")["playedAt"], 400);
    assert_eq!(c.count("b"), 1);
}

#[test]
fn skipped_set_at_the_end_travels() {
    let c = case("skipped_set_at_the_end_travels");
    assert_eq!(c.both("listen", "10")["skipped"], true);
    assert_eq!(
        c.both("listen", "11"),
        json!({"songId": "b", "secondsHeard": 55, "skipped": false})
    );
}

#[test]
fn kept_playlist_comes_back_with_its_uid() {
    let c = case("kept_playlist_comes_back_with_its_uid");
    assert_eq!(c.both("playlist", U1)["name"], "Kept");
    assert_eq!(c.both("order", U1), json!(["a", "b"]));
    assert!(c.merged.assign_phone.is_empty() && c.merged.assign_desktop.is_empty());
}

#[test]
fn artists_added_on_each_side_both_stay() {
    let c = case("artists_added_on_each_side_both_stay");
    for name in ["air", "moby", "justice"] {
        assert_ne!(c.both("artist", name), Value::Null, "{name}");
    }
}

#[test]
fn first_sync_removes_nothing() {
    let c = case("first_sync_removes_nothing");
    assert!(
        c.merged
            .phone
            .iter()
            .chain(&c.merged.desktop)
            .all(|op| op.new.is_some())
    );
    let gym = c.both("playlist", &uid(1));
    assert_eq!(
        (&gym["cover"], &gym["nameStyle"]),
        (&json!("c".repeat(64)), &json!("neon"))
    );
    assert_eq!(c.both("order", &uid(1)), json!(["a", "b", "c"]));
    assert_eq!(c.both("playlist", &uid(2))["name"], "Desktop only");
    assert_eq!(c.both("profile", "user_name"), "Phone");
    assert_eq!(c.both("profile", "user_bio"), "Hello");
    assert_eq!(c.both("play", "a"), json!({"count": 5, "lastPlayedAt": 20}));
    assert_eq!(c.both("note", "a")["text"], "newer");
    assert_eq!(c.both("note", "c")["text"], "stays");
    // an old clear on the phone doesn't reach back into the desktop's log
    assert_eq!(c.desktop[&marker()]["at"], 0);
    assert_eq!(c.phone[&marker()]["at"], 9);
    assert_ne!(c.both("listen", "4"), Value::Null);
    assert_ne!(c.both("history", "c"), Value::Null);
}

#[test]
fn two_playlists_with_one_name_stay_two() {
    let c = case("two_playlists_with_one_name_stay_two");
    assert_eq!(c.merged.assign_phone["new:9"], U1);
    assert_eq!(c.merged.assign_phone["new:10"], c.merged.assign_desktop["new:9"]);
    assert_eq!(c.both("order", U1), json!(["a", "d"]));
    assert_eq!(c.both("order", &c.merged.assign_phone["new:10"]), json!(["b", "e"]));
    assert_eq!(c.both("order", &c.merged.assign_phone["new:11"]), json!(["c"]));
    assert_eq!(c.phone.keys().filter(|k| k.0 == "playlist").count(), 3);
}

#[test]
fn refused_removal_puts_items_back() {
    let c = case("refused_removal_puts_items_back");
    assert!(c.merged.desktop.iter().all(|op| op.new.is_some()));
    assert_eq!(c.both("order", U1), json!(["a", "b"]));
    assert_eq!(c.both("order", U2), json!(["a", "b", "c"]));
    assert_ne!(c.both("member", &format!("{U2}/b")), Value::Null);
    assert_ne!(c.both("note", "a"), Value::Null);
    assert_ne!(c.both("artist", "air"), Value::Null);
    // the desktop's own removal still travels
    assert_eq!(c.both("note", "b"), Value::Null);
}

#[test]
fn both_refused_puts_items_back() {
    let c = case("both_refused_puts_items_back");
    for note in ["a", "b"] {
        assert_ne!(c.both("note", note), Value::Null, "{note}");
    }
}

#[test]
fn key_in_set_and_gone_counts_as_set() {
    let c = case("key_in_set_and_gone_counts_as_set");
    assert_eq!(c.both("playlist", U1)["name"], "P2");
    assert_eq!(c.both("order", U1), json!(["a"]));
    assert_ne!(c.both("note", "a"), Value::Null);
}

#[test]
fn first_sync_keeps_what_the_phone_left_empty() {
    let c = case("first_sync_keeps_what_the_phone_left_empty");
    let artist = c.both("artist", "air");
    assert_eq!(artist["url"], "https://music.example/phone");
    assert_eq!(artist["thumbnailUrl"], "https://img.example/air.jpg");
    let look = json!({"show": "text", "style": "neon", "logoFile": "d".repeat(64), "tint": false});
    assert_eq!(c.both("artistName", "air"), look);
}

#[test]
fn loss_limits() {
    let removals = |kind: &str, n: usize| -> Vec<Op> {
        (0..n)
            .map(|i| Op {
                kind: kind.into(),
                key: i.to_string(),
                old: Some(json!(1)),
                new: None,
            })
            .collect()
    };
    for (kind, most) in [("member", 50), ("playlist", 3), ("note", 20), ("trim", 20)] {
        assert!(!loss(&removals(kind, most)).needs_asking(), "{kind}");
        assert!(loss(&removals(kind, most + 1)).needs_asking(), "{kind}");
    }
    let mixed = loss(&[removals("artist", 11), removals("station", 10)].concat());
    assert_eq!((mixed.songs, mixed.playlists, mixed.notes), (0, 0, 21));
    assert!(mixed.needs_asking());
    let edits: Vec<Op> = removals("note", 30)
        .into_iter()
        .map(|op| Op {
            new: Some(json!(2)),
            ..op
        })
        .collect();
    assert!(!loss(&edits).needs_asking());
    assert!(!loss(&removals("play", 100)).needs_asking());
}

const SETTINGS: [&str; 9] = [
    "trim",
    "profile",
    "artist",
    "artistName",
    "notSuggested",
    "addOn",
    "station",
    "lyricsShift",
    "lyricsPick",
];

#[derive(Default)]
struct Device {
    items: Items,
    local: BTreeMap<String, u32>,
    local_before: BTreeMap<String, u32>,
    next_id: u32,
}

impl Device {
    fn changes(&self, copy: &Items) -> Changes {
        let now = Library {
            items: self.items.clone(),
            local_counts: self.local.clone(),
            ..Library::default()
        };
        differences(copy, &now, &self.local_before)
    }

    fn finish(&mut self, assign: &BTreeMap<String, String>, ops: &[Op]) {
        self.items = apply(&renamed(&self.items, assign), ops);
        let named = |uid: &String| assign.get(uid).unwrap_or(uid).clone();
        self.local = self.local.iter().map(|(uid, n)| (named(uid), *n)).collect();
        self.local
            .retain(|uid, _| self.items.contains_key(&id("playlist", uid)));
        self.local_before = self.local.clone();
    }

    /// One thing a user might do.
    fn act(&mut self, rng: &mut StdRng, clock: &mut i64) {
        *clock += 1;
        let now = *clock;
        let song = format!("s{}", rng.random_range(0..30));
        let playlists: Vec<String> = of_kind(&self.items, "playlist").map(|(k, _)| k.1.clone()).collect();
        let uid = (!playlists.is_empty()).then(|| playlists[rng.random_range(0..playlists.len())].clone());
        match (rng.random_range(0..36), uid) {
            (0..3, _) => {
                self.next_id += 1;
                let uid = format!("new:{}", self.next_id);
                let name = ["Mix", "Gym", "Road"][rng.random_range(0..3)];
                self.items.insert(
                    id("playlist", &uid),
                    json!({"name": name, "createdAt": now, "cover": null}),
                );
                self.items.insert(id("order", &uid), json!([]));
                for _ in 0..rng.random_range(0..5) {
                    self.add(&uid, &format!("s{}", rng.random_range(0..30)), now, rng);
                }
            }
            (3 | 26..28 | 30, Some(uid)) => {
                self.remove_playlist(&uid);
            }
            (4..6 | 31..33, Some(uid)) => {
                let field = ["name", "cover", "nameStyle"][rng.random_range(0..3)];
                self.items.get_mut(&id("playlist", &uid)).unwrap()[field] = json!(format!("{field} {now}"));
            }
            (6..9, Some(uid)) => self.add(&uid, &song, now, rng),
            (9..11, Some(uid)) => {
                let k = id("order", &uid);
                let mut order: Vec<Value> = self.items[&k].as_array().unwrap().clone();
                if !order.is_empty() {
                    let gone = order.remove(rng.random_range(0..order.len()));
                    self.items
                        .remove(&id("member", &format!("{uid}/{}", gone.as_str().unwrap())));
                }
                self.items.insert(k, json!(order));
            }
            (11, Some(uid)) => self
                .items
                .get_mut(&id("order", &uid))
                .unwrap()
                .as_array_mut()
                .unwrap()
                .shuffle(rng),
            (12 | 28 | 29 | 33, Some(uid)) => *self.local.entry(uid).or_insert(0) += 1,
            (13..15, _) => _ = self.items.insert(id("saved", &song), json!({"savedAt": now})),
            (15, _) => _ = self.items.remove(&id("saved", &song)),
            (16..18, _) => {
                let v = json!({"text": format!("note {now}"), "editedAt": now});
                self.items
                    .insert(id("note", &format!("s{}", rng.random_range(0..5))), v);
            }
            (18, _) => _ = self.items.remove(&id("note", &format!("s{}", rng.random_range(0..5)))),
            (19..24, _) => {
                let k = id(
                    SETTINGS[rng.random_range(0..SETTINGS.len())],
                    &format!("k{}", rng.random_range(0..4)),
                );
                let value = match (k.0.as_str(), rng.random_range(0..6)) {
                    (_, 0..2) => None,
                    ("notSuggested", _) => Some(json!(true)),
                    ("profile", 2) => Some(json!("")),
                    _ => Some(json!(format!("v{now}"))),
                };
                match value {
                    Some(v) => _ = self.items.insert(k, v),
                    None => _ = self.items.remove(&k),
                }
            }
            (24, _) => self.clear(now, rng),
            (25, _) => {
                // the listen that was still playing ends
                let last = self.items.iter_mut().rfind(|(k, _)| k.0 == "listen").map(|(_, v)| v);
                if let Some(v) = last.filter(|v| number(Some(v), "secondsHeard") >= 30) {
                    v["secondsHeard"] = json!(number(Some(v), "secondsHeard") + rng.random_range(0..2));
                    v["skipped"] = json!(true);
                }
            }
            _ => {
                for _ in 0..rng.random_range(1..6) {
                    *clock += 1;
                    self.play(
                        &format!("s{}", rng.random_range(0..30)),
                        *clock,
                        rng.random_range(10..60),
                    );
                }
            }
        }
    }

    fn remove_playlist(&mut self, uid: &str) {
        self.items.retain(|k, _| uid_of(k) != Some(uid));
        self.local.remove(uid);
    }

    fn clear(&mut self, now: i64, rng: &mut StdRng) {
        self.items
            .retain(|k, _| !matches!(k.0.as_str(), "play" | "listen" | "history"));
        self.items.insert(
            marker(),
            json!({"id": format!("{:032x}", rng.random::<u128>()), "at": now}),
        );
    }

    fn add(&mut self, uid: &str, song: &str, now: i64, rng: &mut StdRng) {
        let member = id("member", &format!("{uid}/{song}"));
        if self.items.contains_key(&member) {
            return;
        }
        self.items.insert(member, json!({"addedAt": now}));
        let order = self.items.get_mut(&id("order", uid)).unwrap().as_array_mut().unwrap();
        order.insert(if rng.random_bool(0.8) { order.len() } else { 0 }, json!(song));
    }

    fn play(&mut self, song: &str, now: i64, seconds: i64) {
        let listen = json!({"songId": song, "secondsHeard": seconds, "skipped": seconds < 30});
        self.items.insert(id("listen", &now.to_string()), listen);
        self.items.insert(id("history", song), json!({"playedAt": now}));
        trim_history(&mut self.items);
        if seconds >= i64::from(LISTEN_SEC) {
            let k = id("play", song);
            let count = number(self.items.get(&k), "count") + 1;
            self.items.insert(k, json!({"count": count, "lastPlayedAt": now}));
        }
    }
}

/// What the random runs reached, so that a change to them can't quietly stop covering a rule.
#[derive(Default)]
struct Seen {
    kinds_to_phone: BTreeSet<String>,
    kinds_to_desktop: BTreeSet<String>,
    both_cleared: u32,
    one_cleared: u32,
    kept_by_local_songs: u32,
    kept_by_a_change: u32,
    kept_by_a_reorder: u32,
    playlists_without_uid_on_both: u32,
    restarts: u32,
    refused: u32,
    both_refused: u32,
    history_trimmed: u32,
    paired_during_a_clear: u32,
    old_rows_put_back: u32,
}

/// A phone, and what the desktop stores about it.
#[derive(Default)]
struct Peer {
    phone: Device,
    paired: bool,
    copy: Items,
    /// The desktop's local playlist ids to this phone's uids.
    uids: BTreeMap<String, String>,
    local_before: BTreeMap<String, u32>,
}

struct Round<'a> {
    copy: &'a Items,
    first: bool,
    /// Both sides' changes and items before, with final uids.
    changes: [&'a Changes; 2],
    before: [&'a Items; 2],
    after: [&'a Items; 2],
    /// Removals each side made that count.
    removed: [&'a BTreeSet<Key>; 2],
}

fn touches(c: &Changes, uid: &str) -> bool {
    c.keep.contains(uid) || c.set.keys().any(|k| k.0 != "order" && uid_of(k) == Some(uid))
}

fn reorders(copy: Option<&Value>, now: Option<&Value>) -> bool {
    let songs = |v: Option<&Value>| v.and_then(Value::as_array).cloned().unwrap_or_default();
    let now = songs(now);
    let places: Vec<usize> = songs(copy)
        .iter()
        .filter_map(|s| now.iter().position(|n| n == s))
        .collect();
    !places.is_sorted()
}

fn check_library(r: &Round, seen: &mut Seen) {
    let [p, d] = r.after;
    let library = |items: &Items| -> Items {
        items
            .iter()
            .filter(|(k, _)| k.0 != "saved" && k.0 != "cleared")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    };
    assert_eq!(library(p), library(d));
    assert!(same("cleared", p.get(&marker()), d.get(&marker())));

    let removed = |k: &Key| r.removed.iter().any(|gone| gone.contains(k));
    for (side, before) in r.before.iter().enumerate() {
        for k in before
            .keys()
            .filter(|k| !matches!(k.0.as_str(), "play" | "listen" | "history" | "saved"))
        {
            let playlist_removed = uid_of(k).is_some_and(|uid| removed(&id("playlist", uid)));
            if !removed(k) && !playlist_removed {
                assert!(p.contains_key(k), "nobody removed {k:?}");
            }
        }
        for k in before.keys().filter(|k| k.0 == "saved") {
            assert!(r.after[side].contains_key(k), "{k:?}");
        }
    }
    for (gone, other) in [(0, 1), (1, 0)] {
        for k in r.removed[gone] {
            match uid_of(k) {
                None => assert_eq!(p.contains_key(k), r.changes[other].set.contains_key(k), "{k:?}"),
                Some(uid) if r.removed[gone].contains(&id("playlist", uid)) => {
                    if k.0 != "playlist" || r.removed[other].contains(k) {
                        continue;
                    }
                    let c = r.changes[other];
                    let order = id("order", uid);
                    let touched = touches(c, uid);
                    if touched || reorders(r.copy.get(&order), r.before[other].get(&order)) {
                        seen.kept_by_a_reorder += u32::from(!touched);
                        seen.kept_by_local_songs += u32::from(c.keep.contains(uid));
                        seen.kept_by_a_change += u32::from(touched && !c.keep.contains(uid));
                        for (k, v) in r.before[other].iter().filter(|(k, _)| uid_of(k) == Some(uid)) {
                            assert_eq!(p.get(k), Some(v), "{k:?}");
                        }
                    } else {
                        assert!(!p.contains_key(k), "{k:?} came back");
                    }
                }
                Some(uid) if k.0 == "member" && !removed(&id("playlist", uid)) => {
                    assert_eq!(p.contains_key(k), r.changes[other].set.contains_key(k), "{k:?}");
                }
                Some(_) => {}
            }
        }
    }
    for c in r.changes {
        for k in c.set.keys().filter(|k| k.0 == "saved") {
            assert!(p.contains_key(k) && d.contains_key(k), "{k:?}");
        }
    }

    for (k, v) in p.iter().filter(|(k, _)| k.0 == "order") {
        let order: Vec<&str> = v.as_array().unwrap().iter().map(|s| s.as_str().unwrap()).collect();
        let songs: BTreeSet<&str> = order.iter().copied().collect();
        let members: BTreeSet<&str> = p
            .keys()
            .filter(|m| m.0 == "member" && uid_of(m) == Some(&k.1))
            .map(|m| m.1.split_once('/').unwrap().1)
            .collect();
        assert_eq!(songs.len(), order.len(), "a song twice in {k:?}");
        assert_eq!(songs, members, "{k:?}");
        assert!(p.contains_key(&id("playlist", &k.1)));
    }
}

fn check_listening(r: &Round, seen: &mut Seen) {
    let clears = r.changes.map(|c| {
        let at = number(c.set.get(&marker()), "at");
        (at > 0 && !r.first).then_some(at)
    });
    let cleared = clears.iter().flatten().count();
    seen.both_cleared += u32::from(cleared == 2);
    seen.one_cleared += u32::from(cleared == 1);
    let at = clears.iter().flatten().max().copied();
    // the side whose rows from before `at` go
    let other = at.map(|at| usize::from(clears[0] == Some(at)));
    let after = r.after[0];

    let mut history: BTreeMap<Key, i64> = BTreeMap::new();
    let mut listens: BTreeMap<Key, i64> = BTreeMap::new();
    for (side, items) in r.before.iter().enumerate() {
        let stays = |time: i64| other != Some(side) || Some(time) > at;
        for (k, v) in of_kind(items, "history") {
            let time = number(Some(v), "playedAt");
            if stays(time) {
                let best = history.entry(k.clone()).or_insert(time);
                *best = time.max(*best);
            }
        }
        for (k, v) in of_kind(items, "listen").filter(|(k, _)| stays(k.1.parse().unwrap())) {
            let heard = number(Some(v), "secondsHeard");
            let best = listens.entry(k.clone()).or_insert(heard);
            *best = heard.max(*best);
        }
    }
    let mut newest: Vec<(i64, Key)> = history.into_iter().map(|(k, t)| (t, k)).collect();
    newest.sort_by_key(|h| -h.0);
    seen.history_trimmed += u32::from(newest.len() > 20);
    newest.truncate(20);
    let rows = |kind: &str, field: &str| -> BTreeMap<Key, i64> {
        of_kind(after, kind)
            .map(|(k, v)| (k.clone(), number(Some(v), field)))
            .collect()
    };
    let history: BTreeMap<Key, i64> = newest.into_iter().map(|(t, k)| (k, t)).collect();
    assert_eq!(rows("history", "playedAt"), history);
    assert_eq!(rows("listen", "secondsHeard"), listens);

    for n in 0..30 {
        let song = format!("s{n}");
        let k = id("play", &song);
        let count = |items: &Items| number(items.get(&k), "count");
        let gain = |side: usize| match clears[side] {
            Some(_) => count(r.before[side]),
            None => (count(r.before[side]) - count(r.copy)).max(0),
        };
        let want = match other {
            _ if r.first => count(r.before[0]).max(count(r.before[1])),
            Some(other) => {
                let since = of_kind(r.before[other], "listen").filter(|(k, v)| {
                    let long = number(Some(v), "secondsHeard") >= 30;
                    v["songId"] == song.as_str() && long && k.1.parse().ok() > at
                });
                count(r.before[1 - other]) + gain(other).min(since.count() as i64)
            }
            None => count(r.copy) + gain(0) + gain(1),
        };
        assert_eq!(count(after), want, "{song}");
    }
}

fn check_first(r: &Round) {
    let names = |items: &Items| {
        let mut names: BTreeMap<String, usize> = BTreeMap::new();
        for (_, v) in items.iter().filter(|(k, _)| k.0 == "playlist") {
            *names.entry(v["name"].to_string()).or_insert(0) += 1;
        }
        names
    };
    let mut want = names(r.before[0]);
    for (name, n) in names(r.before[1]) {
        let most = want.entry(name).or_insert(0);
        *most = n.max(*most);
    }
    assert_eq!(names(r.after[0]), want);
}

fn final_changes(c: Changes, assign: &BTreeMap<String, String>) -> Changes {
    Changes {
        set: renamed(&c.set, assign),
        keep: c
            .keep
            .iter()
            .map(|uid| assign.get(uid).unwrap_or(uid).clone())
            .collect(),
        ..c
    }
}

fn renamed_counts(counts: &BTreeMap<String, u32>, names: &BTreeMap<String, String>) -> BTreeMap<String, u32> {
    counts
        .iter()
        .map(|(uid, n)| (names.get(uid).unwrap_or(uid).clone(), *n))
        .collect()
}

/// One sync between a phone and the desktop, with every check that doesn't need the other phone.
fn sync(peer: &mut Peer, desktop: &mut Device, ignore: &[Side], new_uid: &mut dyn FnMut() -> String, seen: &mut Seen) {
    let first = !peer.paired;
    let mut view = Device {
        items: renamed(&desktop.items, &peer.uids),
        local: renamed_counts(&desktop.local, &peer.uids),
        local_before: peer.local_before.clone(),
        next_id: 0,
    };
    let (from_phone, from_desktop) = (peer.phone.changes(&peer.copy), view.changes(&peer.copy));
    let m = merge(&peer.copy, &from_phone, &from_desktop, first, ignore, new_uid);

    seen.kinds_to_phone.extend(m.phone.iter().map(|op| op.kind.clone()));
    seen.kinds_to_desktop.extend(m.desktop.iter().map(|op| op.kind.clone()));
    seen.playlists_without_uid_on_both += u32::from(!m.assign_phone.is_empty() && !m.assign_desktop.is_empty());
    seen.refused += u32::from(ignore.len() == 1);
    seen.both_refused +=
        u32::from(ignore.len() == 2 && !first && !from_phone.gone.is_empty() && !from_desktop.gone.is_empty());
    seen.old_rows_put_back += u32::from(m.phone.iter().any(|op| op.kind == "listen" && op.old == op.new));
    let removals = |ops: &[Op]| ops.iter().filter(|op| op.new.is_none() && op.kind != "play").count();
    if first || ignore.contains(&Side::Phone) {
        assert_eq!(removals(&m.desktop), 0);
    }
    if first || ignore.contains(&Side::Desktop) {
        assert_eq!(removals(&m.phone), 0);
    }

    let before = [
        renamed(&peer.phone.items, &m.assign_phone),
        renamed(&view.items, &m.assign_desktop),
    ];
    peer.phone.finish(&m.assign_phone, &m.phone);
    view.finish(&m.assign_desktop, &m.desktop);
    let nothing = BTreeSet::new();
    let r = Round {
        copy: &peer.copy,
        first,
        changes: [
            &final_changes(from_phone.clone(), &m.assign_phone),
            &final_changes(from_desktop.clone(), &m.assign_desktop),
        ],
        before: [&before[0], &before[1]],
        after: [&peer.phone.items, &view.items],
        removed: [(Side::Phone, &from_phone.gone), (Side::Desktop, &from_desktop.gone)]
            .map(|(side, gone)| if ignore.contains(&side) { &nothing } else { gone }),
    };
    check_library(&r, seen);
    check_listening(&r, seen);
    if first {
        check_first(&r);
        // another phone may still have to hear of this clear
        if let Some(marker_before) = before[1].get(&marker()) {
            assert_eq!(view.items.get(&marker()), Some(marker_before));
        }
    }

    peer.copy = apply_copy(&peer.copy, &m.copy);
    for op in m.phone.iter().filter(|op| op.new.is_some()) {
        let k = id(&op.kind, &op.key);
        assert!(same(&op.kind, peer.copy.get(&k), op.new.as_ref()), "{k:?}");
    }
    for (k, v) in &peer.phone.items {
        assert!(
            k.0 == "saved" || same(&k.0, peer.copy.get(k), Some(v)),
            "{k:?} is not in the copy"
        );
    }
    let kept = |k: &Key| k.0 == "saved" || k.0 == "history" || peer.phone.items.contains_key(k);
    assert!(peer.copy.keys().all(kept));
    assert_settled(&peer.copy, &peer.phone.items, &view.items);

    peer.paired = true;
    peer.uids.extend(m.assign_desktop);
    let known: BTreeSet<String> = peer.uids.values().cloned().collect();
    for (k, _) in of_kind(&view.items, "playlist").filter(|(k, _)| !known.contains(&k.1)) {
        desktop.next_id += 1;
        peer.uids.insert(format!("new:{}", desktop.next_id), k.1.clone());
    }
    let local_ids = peer
        .uids
        .iter()
        .map(|(local, uid)| (uid.clone(), local.clone()))
        .collect();
    desktop.items = renamed(&view.items, &local_ids);
    desktop.local = renamed_counts(&view.local, &local_ids);
    peer.local_before = view.local_before;
}

/// New local ids, counting up from `from`, for the playlists that have a uid.
fn without_uids(items: &Items, from: u32) -> BTreeMap<String, String> {
    of_kind(items, "playlist")
        .map(|(k, _)| k.1.clone())
        .filter(|uid| !uid.starts_with("new:"))
        .zip((from..).map(|n| format!("new:{n}")))
        .collect()
}

#[test]
fn merging_is_stable() {
    let mut rng = StdRng::seed_from_u64(20261223);
    let mut seen = Seen::default();
    for _ in 0..500 {
        let (mut peers, mut desktop) = ([Peer::default(), Peer::default()], Device::default());
        let (mut clock, mut new_uid) = (0, uids());
        for round in 0..rng.random_range(2..5) {
            // the second phone pairs later, or never
            let mut n = if round == 0 { 0 } else { rng.random_range(0..2) };
            if round == 1 && rng.random_bool(0.5) {
                // the second phone starts from a backup of the first, so they share old rows
                let items = &peers[0].phone.items;
                peers[1].phone.items = renamed(items, &without_uids(items, 500));
                peers[1].phone.local.clear();
                if rng.random_bool(0.5) {
                    n = 1;
                    clock += 1;
                    desktop.clear(clock, &mut rng);
                }
            }
            // rare by chance alone
            if rng.random_bool(0.15) {
                peers[n].phone.clear(clock + rng.random_range(1..20), &mut rng);
                desktop.clear(clock + rng.random_range(1..20), &mut rng);
            }
            for _ in 0..rng.random_range(0..7) {
                for peer in &mut peers {
                    peer.phone.act(&mut rng, &mut clock);
                }
                desktop.act(&mut rng, &mut clock);
            }
            if rng.random_bool(0.3) {
                // one side deletes a playlist the other only reorders
                let (phone, uids) = (&mut peers[n].phone, &peers[n].uids);
                let songs = |uid: &str| {
                    phone
                        .items
                        .get(&id("order", uid))
                        .map_or(0, |v| v.as_array().unwrap().len())
                };
                if let Some((local, uid)) = uids.iter().find(|(_, uid)| songs(uid) > 1)
                    && let Some(order) = desktop.items.get_mut(&id("order", local))
                {
                    order.as_array_mut().unwrap().reverse();
                    phone.remove_playlist(uid);
                }
            }
            let other = &peers[1 - n];
            let clear_waits = desktop.items.get(&marker()).is_some_and(|m| number(Some(m), "at") > 0)
                && other.paired
                && !same("cleared", desktop.items.get(&marker()), other.copy.get(&marker()));
            let peer = &mut peers[n];
            if peer.paired && rng.random_bool(0.1) {
                // the phone drops its uids and the copy; the desktop still knows its own
                seen.restarts += 1;
                peer.paired = false;
                peer.copy.clear();
                peer.local_before.clear();
                let local_ids = without_uids(&peer.phone.items, 1000 * round);
                peer.phone.finish(&local_ids, &[]);
                peer.phone.local_before.clear();
            }
            seen.paired_during_a_clear += u32::from(!peer.paired && clear_waits);
            let ignore: &[Side] = match rng.random_range(0..10) {
                0 => &[Side::Phone],
                1 => &[Side::Desktop],
                2..5 => &[Side::Phone, Side::Desktop],
                _ => &[],
            };
            sync(peer, &mut desktop, ignore, &mut new_uid, &mut seen);
        }
    }
    let every_kind: BTreeSet<String> = [
        "playlist", "member", "order", "saved", "note", "play", "listen", "history", "cleared",
    ]
    .iter()
    .chain(&SETTINGS)
    .map(|k| k.to_string())
    .collect();
    assert_eq!(seen.kinds_to_phone, every_kind);
    assert_eq!(seen.kinds_to_desktop, every_kind);
    for (what, times) in [
        ("both cleared", seen.both_cleared),
        ("one cleared", seen.one_cleared),
        ("kept by local songs", seen.kept_by_local_songs),
        ("kept by a change", seen.kept_by_a_change),
        ("kept by a reorder", seen.kept_by_a_reorder),
        ("no uid on both", seen.playlists_without_uid_on_both),
        ("restarts", seen.restarts),
        ("refused", seen.refused),
        ("both refused", seen.both_refused),
        ("paired during a clear", seen.paired_during_a_clear),
        ("old rows put back", seen.old_rows_put_back),
        ("history trimmed", seen.history_trimmed),
    ] {
        assert!(times > 10, "{what}: {times}");
    }
}
