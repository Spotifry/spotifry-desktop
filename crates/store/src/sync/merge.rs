//! Merges what the phone and the desktop changed since their shared copy. Only the desktop merges; the phone applies.

use super::{Changes, Items, differs};
use crate::LISTEN_SEC;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

type Key = (String, String);

#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    pub kind: String,
    pub key: String,
    /// What the receiving side has now.
    pub old: Option<Value>,
    pub new: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Merged {
    pub phone: Vec<Op>,
    pub desktop: Vec<Op>,
    /// Turns the old shared copy into the new one.
    pub copy: Changes,
    /// `new:<local id>` to uid, for each playlist that had none. The ops already use the uid.
    pub assign_phone: BTreeMap<String, String>,
    pub assign_desktop: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Phone,
    Desktop,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Loss {
    pub songs: u32,
    pub playlists: u32,
    pub notes: u32,
}

impl Loss {
    pub fn needs_asking(&self) -> bool {
        self.songs > 50 || self.playlists > 3 || self.notes > 20
    }
}

/// What the side that gets these ops would lose.
pub fn loss(ops: &[Op]) -> Loss {
    let mut loss = Loss::default();
    for op in ops.iter().filter(|op| op.new.is_none()) {
        match op.kind.as_str() {
            "member" => loss.songs += 1,
            "playlist" => loss.playlists += 1,
            "note" | "trim" | "artist" | "station" => loss.notes += 1,
            _ => {}
        }
    }
    loss
}

fn id(kind: &str, key: &str) -> Key {
    (kind.into(), key.into())
}

fn marker() -> Key {
    id("cleared", "listening")
}

fn is_playlist_kind(kind: &str) -> bool {
    matches!(kind, "playlist" | "member" | "order")
}

fn has_uid(uid: &str) -> bool {
    !uid.starts_with("new:")
}

fn number(v: &Value, field: &str) -> i64 {
    v[field].as_i64().unwrap_or(0)
}

/// When a listen or history row happened.
fn time_of((kind, key): &Key, v: &Value) -> i64 {
    match kind.as_str() {
        "listen" => key.parse().unwrap_or(0),
        _ => number(v, "playedAt"),
    }
}

/// The key with the playlist's final uid; `None` for an item of a playlist that wasn't sent.
fn final_key((kind, key): &Key, assign: &BTreeMap<String, String>) -> Option<Key> {
    if !is_playlist_kind(kind) {
        return Some(id(kind, key));
    }
    let (uid, song) = key.split_once('/').map_or((key.as_str(), None), |(u, s)| (u, Some(s)));
    let uid = assign.get(uid).map(String::as_str).or(has_uid(uid).then_some(uid))?;
    Some((kind.clone(), song.map_or(uid.into(), |s| format!("{uid}/{s}"))))
}

/// One side, with final uids.
struct Device {
    now: Items,
    set: Items,
    keep: BTreeSet<String>,
    /// The removals to believe.
    removed: BTreeSet<Key>,
    cleared_at: Option<i64>,
}

impl Device {
    fn new(copy: &Items, c: &Changes, assign: &BTreeMap<String, String>, first: bool, ignore_removals: bool) -> Device {
        let set: Items = c
            .set
            .iter()
            .filter_map(|(k, v)| Some((final_key(k, assign)?, v.clone())))
            .collect();
        let lists_all_listening = set.contains_key(&marker());
        let mut now: Items = copy
            .iter()
            .filter(|(k, _)| !c.gone.contains(k))
            .filter(|(k, _)| !(lists_all_listening && matches!(k.0.as_str(), "play" | "listen" | "history")))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        now.extend(set.clone());
        let playlists: HashSet<String> = now.keys().filter(|k| k.0 == "playlist").map(|k| k.1.clone()).collect();
        now.retain(|(kind, key), _| {
            !is_playlist_kind(kind) || playlists.contains(key.split('/').next().unwrap_or_default())
        });
        // a first sync removes nothing, and neither does the marker it writes, which has `at` 0
        let cleared_at = set
            .get(&marker())
            .filter(|v| !first && differs(copy.get(&marker()), v))
            .map(|v| number(v, "at"))
            .filter(|at| *at > 0);
        Device {
            now,
            set,
            keep: c
                .keep
                .iter()
                .map(|uid| assign.get(uid).unwrap_or(uid).clone())
                .collect(),
            removed: if first || ignore_removals {
                BTreeSet::new()
            } else {
                c.gone.clone()
            },
            cleared_at,
        }
    }

    fn changed(&self, copy: &Items, k: &Key) -> bool {
        self.set.get(k).is_some_and(|v| differs(copy.get(k), v))
    }

    /// Whether this side did something to a playlist that the other side's removal must not undo.
    fn edited_playlist(&self, copy: &Items, uid: &str) -> bool {
        let order = id("order", uid);
        self.keep.contains(uid)
            || self.changed(copy, &id("playlist", uid))
            || members(&self.set, uid).any(|k| self.changed(copy, k))
            || reordered(copy.get(&order), self.now.get(&order))
    }

    /// Listens long enough to count as a play, by song, later than `at`.
    fn plays_after(&self, at: i64) -> HashMap<&str, i64> {
        let mut plays = HashMap::new();
        for (k, v) in self.now.iter().filter(|(k, _)| k.0 == "listen") {
            if time_of(k, v) > at && number(v, "secondsHeard") >= i64::from(LISTEN_SEC) {
                *plays.entry(v["songId"].as_str().unwrap_or_default()).or_insert(0) += 1;
            }
        }
        plays
    }
}

fn members<'a>(items: &'a Items, uid: &str) -> impl Iterator<Item = &'a Key> {
    let start = format!("{uid}/");
    items
        .range(id("member", &start)..)
        .map(|(k, _)| k)
        .take_while(move |k| k.0 == "member" && k.1.starts_with(&start))
}

fn songs(order: Option<&Value>) -> Vec<&str> {
    let list = order.and_then(Value::as_array);
    list.into_iter().flatten().filter_map(Value::as_str).collect()
}

/// Whether the songs in both lists are in a different relative order. Adding or removing is not reordering.
fn reordered(copy: Option<&Value>, now: Option<&Value>) -> bool {
    let (copy, now) = (songs(copy), songs(now));
    let (in_copy, in_now): (HashSet<_>, HashSet<_>) = (copy.iter().collect(), now.iter().collect());
    !copy
        .iter()
        .filter(|s| in_now.contains(s))
        .eq(now.iter().filter(|s| in_copy.contains(s)))
}

/// The side that reordered leads, then the side that added songs; the other side's songs go at the end.
fn merge_order<'a>(
    copy: Option<&'a Value>,
    p: Option<&'a Value>,
    d: Option<&'a Value>,
    mut members: BTreeSet<&'a str>,
) -> Value {
    let known: HashSet<&str> = songs(copy).into_iter().collect();
    let phone_leads = reordered(copy, p) || (!reordered(copy, d) && songs(p).iter().any(|s| !known.contains(s)));
    let (lead, other) = if phone_leads { (p, d) } else { (d, p) };
    let mut order: Vec<&str> = [lead, other, copy].into_iter().flat_map(songs).collect();
    order.retain(|s| members.remove(s));
    order.extend(members);
    json!(order)
}

fn is_blank(v: &Value) -> bool {
    v.is_null() || v == ""
}

/// For two different edits the phone wins, unless it only has an empty value that was never anything else.
fn pick<'a>(copy: &Value, p: &'a Value, d: &'a Value) -> &'a Value {
    if p == copy || (is_blank(p) && is_blank(copy) && !is_blank(d)) {
        d
    } else {
        p
    }
}

fn merge_fields(copy: Option<&Value>, p: &Value, d: &Value) -> Value {
    let copy = copy.unwrap_or(&Value::Null);
    let fields: BTreeSet<&String> = [p, d]
        .into_iter()
        .filter_map(Value::as_object)
        .flat_map(Map::keys)
        .collect();
    fields
        .into_iter()
        .map(|f| (f.clone(), pick(&copy[f], &p[f], &d[f]).clone()))
        .collect::<Map<_, _>>()
        .into()
}

/// An item that is one value: an edit beats a removal, and a removal beats no change.
fn merge_value(copy: &Items, p: &Device, d: &Device, k: &Key) -> Option<Value> {
    let (in_p, in_d) = (p.now.get(k), d.now.get(k));
    match (p.changed(copy, k), d.changed(copy, k)) {
        (true, true) => {
            let (in_p, in_d) = (in_p?, in_d?);
            if k.0 == "note" {
                let newer = number(in_d, "editedAt") > number(in_p, "editedAt");
                return Some(if newer { in_d } else { in_p }.clone());
            }
            Some(pick(copy.get(k).unwrap_or(&Value::Null), in_p, in_d).clone())
        }
        (true, false) => in_p.cloned(),
        (false, true) => in_d.cloned(),
        (false, false) if p.removed.contains(k) || d.removed.contains(k) => None,
        (false, false) => in_p.or(in_d).cloned(),
    }
}

fn merge_playlist(copy: &Items, p: &Device, d: &Device, uid: &str, out: &mut Items) {
    let (playlist, order) = (id("playlist", uid), id("order", uid));
    let gone = |by: &Device, other: &Device| by.removed.contains(&playlist) && !other.edited_playlist(copy, uid);
    if gone(p, d) || gone(d, p) {
        return;
    }
    let (value, songs): (Value, Items) = match (p.now.get(&playlist), d.now.get(&playlist)) {
        (Some(in_p), Some(in_d)) => {
            let keys: BTreeSet<&Key> = members(&p.now, uid).chain(members(&d.now, uid)).collect();
            let songs = keys
                .into_iter()
                .filter_map(|k| Some((k.clone(), merge_value(copy, p, d, k)?)));
            (merge_fields(copy.get(&playlist), in_p, in_d), songs.collect())
        }
        // only one side has it: it's new there, or the other side's removal doesn't count
        (Some(v), None) | (None, Some(v)) => {
            let owner = if p.now.contains_key(&playlist) { p } else { d };
            let songs = members(&owner.now, uid).map(|k| (k.clone(), owner.now[k].clone()));
            (v.clone(), songs.collect())
        }
        (None, None) => return,
    };
    let ids = songs.keys().filter_map(|k| Some(k.1.split_once('/')?.1)).collect();
    let merged = merge_order(copy.get(&order), p.now.get(&order), d.now.get(&order), ids);
    out.insert(playlist, value);
    out.insert(order, merged);
    out.extend(songs);
}

/// The play counts. After a clear at `at`, a side that didn't make it keeps only what it played since.
fn merge_plays(copy: &Items, p: &Device, d: &Device, first: bool, at: Option<i64>, out: &mut Items) {
    let both_cleared = p.cleared_at.is_some() && d.cleared_at.is_some();
    let sides = [p, d].map(|side| {
        let cap = at.filter(|_| both_cleared || side.cleared_at.is_none());
        (side, cap.map(|at| side.plays_after(at)))
    });
    let keys: BTreeSet<&Key> = p.now.keys().chain(d.now.keys()).filter(|k| k.0 == "play").collect();
    for k in keys {
        let before = copy.get(k).map_or(0, |v| number(v, "count"));
        let mut count = if first || at.is_some() { 0 } else { before };
        let mut last = None;
        for (side, cap) in &sides {
            let Some(v) = side.now.get(k) else { continue };
            let mut plays = number(v, "count");
            if side.cleared_at.is_none() {
                plays = plays.saturating_sub(before).max(0);
            }
            if let Some(cap) = cap {
                plays = plays.min(cap.get(k.1.as_str()).copied().unwrap_or(0));
            }
            count = if first {
                count.max(plays)
            } else {
                count.saturating_add(plays)
            };
            if at.is_none() || plays > 0 {
                last = last.max(v["lastPlayedAt"].as_i64());
            }
        }
        if count > 0 {
            out.insert(k.clone(), json!({"count": count, "lastPlayedAt": last}));
        }
    }
}

/// The row of a listen or history item: the longer listen or the later play, else the one that changed.
fn merge_row<'a>(copy: &Items, p: &'a Device, d: &'a Device, k: &Key) -> Option<&'a Value> {
    let (Some(in_p), Some(in_d)) = (p.now.get(k), d.now.get(k)) else {
        return p.now.get(k).or(d.now.get(k));
    };
    let field = if k.0 == "listen" { "secondsHeard" } else { "playedAt" };
    let rank = |side: &Device, v| (number(v, field), side.changed(copy, k));
    Some(if rank(d, in_d) > rank(p, in_p) { in_d } else { in_p })
}

fn merge_marker(copy: &Items, p: &Device, d: &Device, first: bool) -> Option<Value> {
    let k = marker();
    let later = |a: Option<&Value>, b: Option<&Value>| match (a, b) {
        (Some(a), Some(b)) if number(b, "at") > number(a, "at") => Some(b.clone()),
        (a, b) => a.or(b).cloned(),
    };
    if !first {
        let changed = |side: &Device| side.changed(copy, &k);
        return later(
            p.set.get(&k).filter(|_| changed(p)),
            d.set.get(&k).filter(|_| changed(d)),
        )
        .or_else(|| copy.get(&k).cloned());
    }
    let merged = later(p.now.get(&k), d.now.get(&k))?;
    if p.now.get(&k) != d.now.get(&k) {
        // both must end with one marker, but an old clear must not remove anything on a first sync
        return Some(json!({"id": merged["id"], "at": 0}));
    }
    Some(merged)
}

/// Turns what a side has into the merged library.
fn ops(now: &Items, merged: &Items, at: Option<i64>) -> Vec<Op> {
    let old_rows = at.is_some_and(|at| {
        now.iter()
            .any(|(k, v)| matches!(k.0.as_str(), "listen" | "history") && time_of(k, v) <= at)
    });
    let keys: BTreeSet<&Key> = now.keys().chain(merged.keys()).collect();
    keys.into_iter()
        .filter(|k| {
            let (old, new) = (now.get(*k), merged.get(*k));
            match k.0.as_str() {
                "saved" => old.is_none(),
                // the `cleared` op removes these rows
                "listen" | "history" if new.is_none() => false,
                // the side that cleared may still have a row from before, for a song that was playing
                "cleared" if old_rows => true,
                _ => new.is_none_or(|new| differs(old, new)),
            }
        })
        .map(|k| Op {
            kind: k.0.clone(),
            key: k.1.clone(),
            old: now.get(k).cloned(),
            new: merged.get(k).cloned(),
        })
        .collect()
}

/// A uid for every playlist without one. On a first sync, the nth playlist of a name is the other side's nth.
fn assign_uids(
    phone: &Changes,
    desktop: &Changes,
    first: bool,
    new_uid: &mut dyn FnMut() -> String,
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    fn oldest_first(c: &Changes) -> Vec<(&str, &Value)> {
        let playlists = c.set.iter().filter(|(k, _)| k.0 == "playlist");
        let mut list: Vec<_> = playlists.map(|(k, v)| (k.1.as_str(), v)).collect();
        // by length first, so that new:9 is before new:10
        list.sort_by_key(|(uid, v)| (number(v, "createdAt"), uid.len(), *uid));
        list
    }
    let shared = |uid: &str| {
        let k = id("playlist", uid);
        has_uid(uid) && phone.set.contains_key(&k) && desktop.set.contains_key(&k)
    };
    let (mut by_phone, mut by_desktop) = (BTreeMap::new(), BTreeMap::new());
    let mut twins: HashMap<&str, VecDeque<&str>> = HashMap::new();
    if first {
        for (uid, v) in oldest_first(desktop).into_iter().filter(|(uid, _)| !shared(uid)) {
            twins
                .entry(v["name"].as_str().unwrap_or_default())
                .or_default()
                .push_back(uid);
        }
    }
    for (uid, v) in oldest_first(phone).into_iter().filter(|(uid, _)| !shared(uid)) {
        let twin = twins
            .get_mut(v["name"].as_str().unwrap_or_default())
            .and_then(VecDeque::pop_front);
        let final_uid = match twin {
            _ if has_uid(uid) => uid.to_string(),
            Some(twin) if has_uid(twin) => twin.to_string(),
            _ => new_uid(),
        };
        if let Some(twin) = twin.filter(|t| !has_uid(t)) {
            by_desktop.insert(twin.to_string(), final_uid.clone());
        }
        if !has_uid(uid) {
            by_phone.insert(uid.to_string(), final_uid);
        }
    }
    for (uid, _) in oldest_first(desktop) {
        if !has_uid(uid) && !by_desktop.contains_key(uid) {
            by_desktop.insert(uid.to_string(), new_uid());
        }
    }
    (by_phone, by_desktop)
}

/// `copy` is what both had after the last sync. On a `first` sync there is none, so each side's changes
/// must hold everything it has. `ignore_removals` names the side whose removals the user refused.
pub fn merge(
    copy: &Items,
    phone: &Changes,
    desktop: &Changes,
    first: bool,
    ignore_removals: Option<Side>,
    new_uid: &mut dyn FnMut() -> String,
) -> Merged {
    let stored = copy;
    let nothing = Items::new();
    let copy = if first { &nothing } else { stored };
    let (assign_phone, assign_desktop) = assign_uids(phone, desktop, first, new_uid);
    let ignored = |side| ignore_removals == Some(side);
    let p = Device::new(copy, phone, &assign_phone, first, ignored(Side::Phone));
    let d = Device::new(copy, desktop, &assign_desktop, first, ignored(Side::Desktop));
    let at = p.cleared_at.max(d.cleared_at);

    let mut merged = Items::new();
    let keys: BTreeSet<&Key> = p.now.keys().chain(d.now.keys()).collect();
    for k in keys {
        let value = match k.0.as_str() {
            "playlist" => {
                merge_playlist(copy, &p, &d, &k.1, &mut merged);
                None
            }
            "member" | "order" | "play" => None,
            "cleared" => merge_marker(copy, &p, &d, first),
            "listen" | "history" => merge_row(copy, &p, &d, k)
                .filter(|v| at.is_none_or(|at| time_of(k, v) > at))
                .cloned(),
            "saved" => copy.get(k).or(p.now.get(k)).or(d.now.get(k)).cloned(),
            _ => merge_value(copy, &p, &d, k),
        };
        if let Some(v) = value {
            merged.insert(k.clone(), v);
        }
    }
    merge_plays(copy, &p, &d, first, at, &mut merged);

    Merged {
        phone: ops(&p.now, &merged, at),
        desktop: ops(&d.now, &merged, at),
        copy: Changes {
            gone: stored.keys().filter(|k| !merged.contains_key(*k)).cloned().collect(),
            set: merged.into_iter().filter(|(k, v)| differs(stored.get(k), v)).collect(),
            ..Changes::default()
        },
        assign_phone,
        assign_desktop,
    }
}
