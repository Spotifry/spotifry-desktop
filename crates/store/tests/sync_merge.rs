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

fn trim_history(items: &mut Items) {
    let mut rows: Vec<(i64, Key)> = of_kind(items, "history")
        .map(|(k, v)| (number(Some(v), "playedAt"), k.clone()))
        .collect();
    rows.sort();
    for (_, k) in rows.iter().rev().skip(20) {
        items.remove(k);
    }
}

/// The receiving side, checking that every `old` is what it has.
fn apply(now: &Items, ops: &[Op]) -> Items {
    let mut after = now.clone();
    if let Some(op) = ops.iter().find(|op| op.kind == "cleared") {
        let at = number(op.new.as_ref(), "at");
        after.retain(|(kind, key), v| match kind.as_str() {
            "history" => number(Some(v), "playedAt") > at,
            "listen" => key.parse::<i64>().unwrap() > at,
            _ => true,
        });
    }
    for op in ops {
        let k = id(&op.kind, &op.key);
        let here = now.get(&k);
        if op.kind == "history" {
            // the row may have been trimmed here, so `old` can't be checked
            if number(op.new.as_ref(), "playedAt") > number(here, "playedAt") {
                after.insert(k, op.new.clone().unwrap());
            }
            continue;
        }
        assert_eq!(here, op.old.as_ref(), "{k:?}");
        assert!(op.kind == "cleared" || op.old != op.new, "{k:?}");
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
    let ignore = match f["ignoreRemovals"].as_str() {
        Some("phone") => Some(Side::Phone),
        Some("desktop") => Some(Side::Desktop),
        _ => None,
    };
    let merged = merge(&copy, &phone, &desktop, f["first"] == true, ignore, &mut uids());
    assert_eq!(result_json(&merged), f["result"], "{name}");
    let phone = apply(&renamed(&now_of(&copy, &phone), &merged.assign_phone), &merged.phone);
    let desktop = apply(
        &renamed(&now_of(&copy, &desktop), &merged.assign_desktop),
        &merged.desktop,
    );
    assert_settled(&apply_copy(&copy, &merged.copy), &phone, &desktop);
    Case { merged, phone, desktop }
}

fn library(items: &Items) -> Library {
    Library {
        items: items.clone(),
        ..Library::default()
    }
}

fn assert_settled(copy: &Items, phone: &Items, desktop: &Items) {
    let changes = |now| differences(copy, &library(now), &BTreeMap::new());
    let again = merge(copy, &changes(phone), &changes(desktop), false, None, &mut || {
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
    // the phone's 85 and 90, the desktop's 95
    assert_eq!(c.both("play", "a"), json!({"count": 3, "lastPlayedAt": 95}));
    assert_eq!(c.both("listen", "60"), Value::Null);
    assert_ne!(c.both("listen", "85"), Value::Null);
    assert_eq!(c.both("history", "a")["playedAt"], 95);
}

#[test]
fn history_after_the_clear_survives() {
    let c = case("history_after_the_clear_survives");
    assert_eq!(c.both("history", "b")["playedAt"], 60);
    assert_ne!(c.both("listen", "60"), Value::Null);
    for song in ["a", "c", "d"] {
        assert_eq!(c.both("history", song), Value::Null, "{song}");
    }
    // a song that was playing during the clear
    assert_eq!(c.both("listen", "48"), Value::Null);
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
            (3 | 26 | 27, Some(uid)) => {
                self.items.retain(|k, _| uid_of(k) != Some(uid.as_str()));
                self.local.remove(&uid);
            }
            (4..6, Some(uid)) => {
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
            (12 | 28 | 29, Some(uid)) => *self.local.entry(uid).or_insert(0) += 1,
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
            (24, _) => self.clear(now),
            (25, _) => {
                // the listen that was still playing ends
                let last = self.items.iter_mut().rfind(|(k, _)| k.0 == "listen").map(|(_, v)| v);
                if let Some(v) = last.filter(|v| number(Some(v), "secondsHeard") >= 30) {
                    v["secondsHeard"] = json!(number(Some(v), "secondsHeard") + rng.random_range(0..2));
                    v["skipped"] = json!(true);
                }
            }
            _ => {
                for _ in 0..rng.random_range(1..8) {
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

    fn clear(&mut self, now: i64) {
        self.items
            .retain(|k, _| !matches!(k.0.as_str(), "play" | "listen" | "history"));
        self.items
            .insert(marker(), json!({"id": format!("{now:032x}"), "at": now}));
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
    playlists_without_uid_on_both: u32,
    restarts: u32,
    refused: u32,
    history_trimmed: u32,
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

fn check_library(r: &Round, seen: &mut Seen) {
    let [p, d] = r.after;
    let library = |items: &Items| -> Items {
        items
            .iter()
            .filter(|(k, _)| k.0 != "saved")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    };
    assert_eq!(library(p), library(d));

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
                    if touches(c, uid) {
                        seen.kept_by_local_songs += u32::from(c.keep.contains(uid));
                        seen.kept_by_a_change += u32::from(!c.keep.contains(uid));
                        for (k, v) in r.before[other].iter().filter(|(k, _)| uid_of(k) == Some(uid)) {
                            assert_eq!(p.get(k), Some(v), "{k:?}");
                        }
                    } else if !c.set.contains_key(&id("order", uid)) {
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
    let clears: Vec<i64> = r
        .changes
        .iter()
        .filter_map(|c| c.set.get(&marker()))
        .map(|v| number(Some(v), "at"))
        .filter(|at| *at > 0 && !r.first)
        .collect();
    seen.both_cleared += u32::from(clears.len() == 2);
    seen.one_cleared += u32::from(clears.len() == 1);
    let at = clears.iter().max().copied().unwrap_or(0);
    let after = r.after[0];

    let mut history: BTreeMap<&Key, i64> = BTreeMap::new();
    let mut listens: BTreeMap<&Key, i64> = BTreeMap::new();
    for (k, v) in r.before.iter().flat_map(|items| items.iter()) {
        let (rows, time, value) = match k.0.as_str() {
            "history" => (&mut history, number(Some(v), "playedAt"), number(Some(v), "playedAt")),
            "listen" => (&mut listens, k.1.parse().unwrap(), number(Some(v), "secondsHeard")),
            _ => continue,
        };
        if time > at {
            let best = rows.entry(k).or_insert(value);
            *best = value.max(*best);
        }
    }
    let mut newest: Vec<(i64, &Key)> = history.iter().map(|(k, t)| (*t, *k)).collect();
    newest.sort_by_key(|h| -h.0);
    seen.history_trimmed += u32::from(newest.len() > 20);
    newest.truncate(20);
    let rows = |kind: &str, field: &str| -> BTreeMap<Key, i64> {
        of_kind(after, kind)
            .map(|(k, v)| (k.clone(), number(Some(v), field)))
            .collect()
    };
    let owned =
        |rows: BTreeMap<&Key, i64>| -> BTreeMap<Key, i64> { rows.into_iter().map(|(k, n)| (k.clone(), n)).collect() };
    assert_eq!(
        rows("history", "playedAt"),
        owned(newest.into_iter().map(|(t, k)| (k, t)).collect())
    );
    assert_eq!(rows("listen", "secondsHeard"), owned(listens));

    for n in 0..30 {
        let song = format!("s{n}");
        let k = id("play", &song);
        let count = |items: &Items| number(items.get(&k), "count");
        let [p, d] = r.before.map(count);
        let want = if r.first {
            p.max(d)
        } else if at > 0 {
            let long = |(_, v): &(&Key, &Value)| v["songId"] == song.as_str() && number(Some(v), "secondsHeard") >= 30;
            of_kind(after, "listen").filter(long).count() as i64
        } else {
            p + d - count(r.copy)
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

#[test]
fn merging_is_stable() {
    let mut rng = StdRng::seed_from_u64(20261223);
    let mut seen = Seen::default();
    for _ in 0..500 {
        let (mut phone, mut desktop) = (Device::default(), Device::default());
        let (mut copy, mut clock, mut new_uid) = (Items::new(), 0, uids());
        for round in 0..rng.random_range(1..4) {
            let first = round == 0 || rng.random_bool(0.1);
            // rare by chance alone
            if rng.random_bool(0.1) {
                phone.clear(clock + rng.random_range(1..20));
                desktop.clear(clock + rng.random_range(1..20));
            }
            for _ in 0..rng.random_range(0..12) {
                phone.act(&mut rng, &mut clock);
                desktop.act(&mut rng, &mut clock);
            }
            if first && round > 0 {
                // the phone drops its uids and the copy; the desktop still knows its own
                seen.restarts += 1;
                copy = Items::new();
                let uids: Vec<String> = phone
                    .items
                    .keys()
                    .filter(|k| k.0 == "playlist")
                    .map(|k| k.1.clone())
                    .collect();
                let local_ids: BTreeMap<String, String> = uids
                    .into_iter()
                    .filter(|u| !u.starts_with("new:"))
                    .zip((1000 * round..).map(|n| format!("new:{n}")))
                    .collect();
                phone.finish(&local_ids, &[]);
                phone.local_before.clear();
                desktop.local_before.clear();
            }
            let ignore = match rng.random_range(0..8) {
                0 => Some(Side::Phone),
                1 => Some(Side::Desktop),
                _ => None,
            };
            seen.refused += u32::from(ignore.is_some());
            let (from_phone, from_desktop) = (phone.changes(&copy), desktop.changes(&copy));
            let m = merge(&copy, &from_phone, &from_desktop, first, ignore, &mut new_uid);

            seen.kinds_to_phone.extend(m.phone.iter().map(|op| op.kind.clone()));
            seen.kinds_to_desktop.extend(m.desktop.iter().map(|op| op.kind.clone()));
            seen.playlists_without_uid_on_both += u32::from(!m.assign_phone.is_empty() && !m.assign_desktop.is_empty());
            let removals = |ops: &[Op]| ops.iter().filter(|op| op.new.is_none() && op.kind != "play").count();
            if first || matches!(ignore, Some(Side::Phone)) {
                assert_eq!(removals(&m.desktop), 0);
            }
            if first || matches!(ignore, Some(Side::Desktop)) {
                assert_eq!(removals(&m.phone), 0);
            }

            let before = [
                renamed(&phone.items, &m.assign_phone),
                renamed(&desktop.items, &m.assign_desktop),
            ];
            phone.finish(&m.assign_phone, &m.phone);
            desktop.finish(&m.assign_desktop, &m.desktop);
            let nothing = BTreeSet::new();
            let r = Round {
                copy: &copy,
                first,
                changes: [
                    &final_changes(from_phone.clone(), &m.assign_phone),
                    &final_changes(from_desktop.clone(), &m.assign_desktop),
                ],
                before: [&before[0], &before[1]],
                after: [&phone.items, &desktop.items],
                removed: [
                    if matches!(ignore, Some(Side::Phone)) {
                        &nothing
                    } else {
                        &from_phone.gone
                    },
                    if matches!(ignore, Some(Side::Desktop)) {
                        &nothing
                    } else {
                        &from_desktop.gone
                    },
                ],
            };
            check_library(&r, &mut seen);
            check_listening(&r, &mut seen);
            if first {
                check_first(&r);
            }

            copy = apply_copy(&copy, &m.copy);
            for (k, v) in &phone.items {
                assert!(k.0 == "saved" || copy.get(k) == Some(v), "{k:?} is not in the copy");
            }
            assert!(
                copy.keys()
                    .all(|k| k.0 == "saved" || k.0 == "history" || phone.items.contains_key(k))
            );
            assert_settled(&copy, &phone.items, &desktop.items);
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
        ("no uid on both", seen.playlists_without_uid_on_both),
        ("restarts", seen.restarts),
        ("refused", seen.refused),
        ("history trimmed", seen.history_trimmed),
    ] {
        assert!(times > 20, "{what}: {times}");
    }
}
