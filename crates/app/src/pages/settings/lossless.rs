//! Lossless sources: Monochrome and the add-ons, in the order they are asked.

use crate::AppCx;
use crate::pages::kit::Job;
use engine::widgets::{FieldOpts, Tone, button, spinner, switch, text_field};
use engine::{Color, Cursor, El, Role, Side, TextStyle, Ui, col, div, icon, id, row, sub, text};
use model::AddOn;
use sources::lossless::{
    AddOnProblem, AddOnStatus, AddOns, StatusTone, add_on_host, add_on_json, add_on_status_text, full_order,
    move_lossless, parse_add_ons,
};
use std::sync::Arc;
use std::time::Duration;

const ROW: f32 = 64.0;
const WAIT: f32 = 0.5;
const REFRESH: Duration = Duration::from_secs(20);

pub fn monochrome_line(on: bool) -> String {
    if on {
        "Unofficial, can stop working any day."
    } else {
        "Off"
    }
    .into()
}

fn addon_prefix(host: &str, version: &str) -> String {
    if version.is_empty() {
        format!("{host} · ")
    } else {
        format!("{host} · version {version} · ")
    }
}

pub fn addon_line(host: &str, version: &str, status: &str) -> String {
    format!("{}{status}", addon_prefix(host, version))
}

pub fn found_line(host: &str, version: &str) -> String {
    let v = if version.is_empty() {
        String::new()
    } else {
        format!(" · version {version}")
    };
    format!("{host}{v} · goes to the bottom of the list")
}

/// The bold part, then the sentence after it.
pub fn refused_text(p: AddOnProblem) -> (String, String) {
    let t = p.text();
    (
        if t.ends_with('.') { t.into() } else { format!("{t}.") },
        p.hint().into(),
    )
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Check {
    #[default]
    Idle,
    Checking,
    Found(AddOn),
    Refused(AddOnProblem),
}

type Answer = Result<AddOn, AddOnProblem>;

/// The "Add an add-on" box: the link being typed and what the check of it said.
#[derive(Default)]
pub struct AddBox {
    pub open: bool,
    pub text: String,
    pub check: Check,
    id: u64,
    /// The link to read once the typing has paused, and when the pause began.
    pending: Option<String>,
    since: Option<f32>,
    job: Option<(u64, Job<Answer>)>,
}

impl AddBox {
    /// The text changed: any earlier check no longer counts.
    pub fn edit(&mut self, text: &str) {
        self.text = text.into();
        self.id += 1;
        self.job = None;
        self.since = None;
        let link = text.trim();
        self.pending = (!link.is_empty()).then(|| link.to_string());
        self.check = if link.is_empty() { Check::Idle } else { Check::Checking };
    }

    pub fn check_id(&self) -> u64 {
        self.id
    }

    pub fn answer(&mut self, id: u64, r: Answer) {
        if id == self.id {
            self.check = r.map_or_else(Check::Refused, Check::Found);
        }
    }

    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// Starts the read after a pause in typing; picks up its answer. Returns the wait left, if any.
    fn tick(&mut self, cx: &AppCx, now: f32) -> Option<f32> {
        if let Some((id, job)) = self.job.as_mut()
            && let Some(r) = job.take()
        {
            let id = *id;
            self.job = None;
            self.answer(id, r);
        }
        let link = self.pending.clone()?;
        let left = WAIT - (now - *self.since.get_or_insert(now));
        if left > 0.0 {
            return Some(left);
        }
        self.pending = None;
        let api = add_ons_api(cx);
        let read = async move {
            match api {
                Some(a) => a.read(&link).await,
                None => Err(AddOnProblem::Unreachable),
            }
        };
        self.job = Some((self.check_id(), Job::spawn(cx, read)));
        None
    }
}

#[derive(Default)]
struct State {
    add: AddBox,
}

// `None` only in tests and with the fake sources: reads then fail as "can't reach"
fn add_ons_api(cx: &AppCx) -> Option<Arc<AddOns>> {
    cx.add_ons.clone()
}

fn status_of(cx: &AppCx, key: &str) -> AddOnStatus {
    add_ons_api(cx).map_or(AddOnStatus::Unknown, |a| *a.status(key).borrow())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn load(cx: &AppCx) -> (Vec<String>, Vec<AddOn>) {
    let add_ons = parse_add_ons(&cx.settings.add_ons_raw().unwrap_or_default());
    let order: Vec<String> =
        serde_json::from_str(&cx.settings.lossless_order_raw().unwrap_or_default()).unwrap_or_default();
    (full_order(&order, &add_ons), add_ons)
}

/// Add-ons a sync brought, turned off, that weren't looked at yet: name and the phone's name, both as they came.
pub(super) fn arrived(cx: &AppCx) -> Vec<(String, String)> {
    let list: Vec<serde_json::Value> =
        serde_json::from_str(&cx.settings.add_ons_raw().unwrap_or_default()).unwrap_or_default();
    list.iter()
        .filter(|a| a["on"] == false)
        .filter_map(|a| Some((a["name"].as_str()?.into(), a["from"].as_str()?.into())))
        .collect()
}

fn write_order(cx: &AppCx, order: &[String]) {
    cx.settings
        .set_lossless_order_raw(&serde_json::to_string(order).unwrap_or_default());
}

pub fn toggle_add_on(cx: &AppCx, key: &str, on: bool) {
    cx.settings.change_add_ons(|list| {
        if let Some(a) = list.iter_mut().find(|a| a["key"] == key) {
            a["on"] = on.into();
        }
    });
}

pub fn remove_add_on(cx: &AppCx, key: &str) {
    cx.settings.change_add_ons(|list| list.retain(|a| a["key"] != key));
    let origin = format!("addon-{key}");
    let (mut order, _) = load(cx);
    order.retain(|o| *o != origin);
    write_order(cx, &order);
}

pub fn add_add_on(cx: &AppCx, a: AddOn) {
    let (mut order, had) = load(cx);
    // a second one with this link would ask the same add-on twice
    let is_it = |key: &str, base: &str| key == a.key || base == a.base;
    order.retain(|o| !had.iter().any(|x| is_it(&x.key, &x.base) && x.origin() == *o));
    order.push(a.origin());
    cx.settings.change_add_ons(|list| {
        list.retain(|x| {
            !is_it(
                x["key"].as_str().unwrap_or_default(),
                x["base"].as_str().unwrap_or_default(),
            )
        });
        list.push(add_on_json(&a));
    });
    write_order(cx, &order);
}

/// A small word-button.
fn word<'a>(ui: &mut Ui, iid: engine::Id, label: &'a str) -> El<'a> {
    let t = if ui.hovered(iid) { 1.0 } else { 0.6 };
    let ink = ui.theme().ink(t);
    text(label, TextStyle::albert(14.0, 700).color(ink).lines(1))
        .id(iid)
        .role(Role::Button)
        .label(label)
        .cursor(Cursor::Pointer)
        .no_shrink()
}

pub(super) fn arrow<'a>(
    ui: &mut Ui,
    iid: engine::Id,
    glyph: &'a str,
    label: &'a str,
    off: bool,
    shown: bool,
) -> El<'a> {
    let th = *ui.theme();
    let hot = ui.hovered(iid);
    let shown = shown || ui.is_focused(iid);
    row()
        .id(iid)
        .size(28.0, 28.0)
        .no_shrink()
        .justify_center()
        .radius(14.0)
        .bg(th.ink(if hot && !off { 0.08 } else { 0.0 }))
        .role(Role::Button)
        .label(label)
        .tooltip(label, None, Side::Top)
        .cursor(Cursor::Pointer)
        .focusable()
        .disabled(off)
        .opacity(if shown { 1.0 } else { 0.0 })
        .child(text(glyph, TextStyle::albert(16.0, 600).color(th.ink(0.7))))
}

pub fn view(ui: &mut Ui, cx: &mut AppCx, back: &mut bool) -> El<'static> {
    let th = *ui.theme();
    let me = id("lossless");
    let mut st = std::mem::take(ui.memory::<State>(me));
    let (g, r, sw, up, dn, rm) = (100, 200, 300, 400, 500, 600);
    if !arrived(cx).is_empty() {
        cx.settings.change_add_ons(|list| {
            for a in list.iter_mut().filter_map(|a| a.as_object_mut()) {
                a.remove("from");
            }
        });
    }

    // what was done this frame comes first, so the rows below are drawn from the new order
    let (cur, add_ons) = load(cx);
    let drag = ui.reorder(sub(me, 1), cur.len(), ROW, |i| sub(me, g + i as u64));
    if let Some((from, to)) = drag.dropped {
        write_order(cx, &move_lossless(&cur, &cur[from], to));
    }
    for (i, o) in cur.iter().enumerate() {
        let n = i as u64;
        if ui.clicked(sub(me, up + n)) && i > 0 {
            write_order(cx, &move_lossless(&cur, o, i - 1));
        }
        if ui.clicked(sub(me, dn + n)) && i + 1 < cur.len() {
            write_order(cx, &move_lossless(&cur, o, i + 1));
        }
        if ui.clicked(sub(me, sw + n)) {
            match o.strip_prefix("addon-") {
                Some(key) => toggle_add_on(cx, key, !add_ons.iter().any(|a| a.key == key && a.on)),
                None => cx.settings.set_monochrome(!cx.settings.monochrome()),
            }
        }
        if ui.clicked(sub(me, rm + n))
            && let Some(key) = o.strip_prefix("addon-")
        {
            remove_add_on(cx, key);
        }
    }
    let (order, add_ons) = load(cx);
    let (now, mono) = (now_ms(), cx.settings.monochrome());
    ui.wake_in(REFRESH);

    let mut rows = col();
    for (i, o) in order.iter().enumerate() {
        let n = i as u64;
        let a = o
            .strip_prefix("addon-")
            .and_then(|k| add_ons.iter().find(|a| a.key == k));
        let (title, on) = (a.map_or("Monochrome", |a| a.name.as_str()), a.map_or(mono, |a| a.on));
        let rid = sub(me, r + n);
        let shown = ui.hovered(rid);
        let mut line = row().align_center().gap(0.0);
        let mut said = monochrome_line(on);
        match a {
            None => {
                line = line.child(text(
                    monochrome_line(on),
                    TextStyle::albert(13.0, 400).color(th.ink(0.52)).lines(1),
                ))
            }
            Some(a) => {
                let (words, tone) = add_on_status_text(a, &status_of(cx, &a.key), false, now);
                said = addon_line(&add_on_host(&a.base), &a.version, &words);
                let c = match tone {
                    StatusTone::Ok => th.ink(1.0),
                    StatusTone::Bad => th.danger,
                    _ => th.ink(0.52),
                };
                line = line
                    .child(text(
                        addon_prefix(&add_on_host(&a.base), &a.version),
                        TextStyle::albert(13.0, 400).color(th.ink(0.52)).lines(1),
                    ))
                    .child(text(words, TextStyle::albert(13.0, 400).color(c).lines(1)));
            }
        }
        let name = row()
            .align_center()
            .gap(8.0)
            .child(text(
                title.to_string(),
                TextStyle::albert(15.0, 600).color(th.ink(1.0)).lines(1),
            ))
            .child_if(a.is_none(), || {
                text("Built in", TextStyle::albert(11.5, 600).color(th.ink(0.6)))
                    .pad(2.0, 6.0, 2.0, 6.0)
                    .radius(5.0)
                    .bg(th.ink(0.08))
            });
        let lifted = drag.lifts(i);
        let shift = ui.reorder_shift(&drag, i, ROW);
        let grip = icon("grip", 16.0, th.ink(0.35))
            .id(sub(me, g + n))
            .cursor(Cursor::Grab)
            .role(Role::Button)
            .label("Drag to reorder");
        let mut el = row()
            .id(rid)
            .passive(rid)
            .role(Role::ListItem)
            .label(format!("{title}, {said}"))
            .w_full()
            .h(ROW)
            .no_shrink()
            .align_center()
            .gap(10.0)
            .translate(0.0, shift)
            .child(grip)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(name)
                    .child(line.margin(3.0, 0.0, 0.0, 0.0)),
            )
            .child(arrow(ui, sub(me, up + n), "↑", "Move up", i == 0, shown))
            .child(arrow(
                ui,
                sub(me, dn + n),
                "↓",
                "Move down",
                i + 1 == order.len(),
                shown,
            ));
        if a.is_some() {
            let rid = sub(me, rm + n);
            let c = th.danger;
            el = el.child(
                text("Remove", TextStyle::albert(14.0, 600).color(c).lines(1))
                    .id(rid)
                    .role(Role::Button)
                    .label(format!("Remove {title}"))
                    .cursor(Cursor::Pointer)
                    .no_shrink(),
            );
        }
        let sid = sub(me, sw + n);
        el = el.child(
            row()
                .id(sid)
                .role(Role::Toggle)
                .label(title.to_string())
                .toggled(on)
                .cursor(Cursor::Pointer)
                .focusable()
                .child(switch(ui, sub(sid, 1), on)),
        );
        el = if lifted {
            el.bg(th.ink(0.1)).radius(12.0).z(5)
        } else {
            el.hairline(Side::Bottom, th.ink(0.07))
        };
        rows = rows.child(el);
    }

    let add = add_box(ui, cx, &mut st.add, me);

    let back_id = sub(me, 900);
    if ui.clicked(back_id) {
        *back = true;
    }
    let out = col()
        .child(
            row()
                .id(back_id)
                .role(Role::Button)
                .label("Sound & playback")
                .cursor(Cursor::Pointer)
                .align_center()
                .gap(4.0)
                .margin(0.0, 0.0, 12.0, 0.0)
                .child(icon("back", 16.0, th.ink(0.6)))
                .child(text("Sound & playback", TextStyle::albert(14.0, 600).color(th.ink(0.6)))),
        )
        .child(text("Lossless", TextStyle::manrope(28.0, 700).color(th.ink(1.0))))
        .child(
            text(
                "FLAC, 5–10× the data. Unofficial: any source here can stop working.",
                TextStyle::albert(15.0, 400).color(th.ink(0.52)).lines(3),
            )
            .margin(6.0, 0.0, 0.0, 0.0),
        )
        .child(text("Sources", TextStyle::albert(13.0, 600).color(th.ink(0.45))).margin(34.0, 0.0, 4.0, 0.0))
        .child(
            text(
                "All are asked at once. When more than one has the song, the higher one plays. Drag to change the order.",
                TextStyle::albert(13.0, 400).color(th.ink(0.52)).lines(3),
            )
            .margin(0.0, 0.0, 6.0, 0.0),
        )
        .child(rows)
        .child(add)
        .child(
            text(
                "Add-ons get the song’s title, artist and length, nothing else.",
                TextStyle::albert(13.0, 400).color(th.ink(0.45)).lines(3),
            )
            .margin(8.0, 0.0, 0.0, 0.0),
        );
    *ui.memory::<State>(me) = st;
    out
}

fn add_box(ui: &mut Ui, cx: &mut AppCx, b: &mut AddBox, me: engine::Id) -> El<'static> {
    let th = *ui.theme();
    let (open_id, cancel, field) = (sub(me, 910), sub(me, 911), sub(me, 913));
    if ui.clicked(open_id) {
        b.open = true;
    }
    if !b.open {
        return row()
            .id(open_id)
            .role(Role::Button)
            .label("Add an add-on")
            .cursor(Cursor::Pointer)
            .pad(18.0, 0.0, 18.0, 0.0)
            .child(text("+ Add an add-on", TextStyle::albert(15.0, 600).color(th.accent)));
    }
    if let Some(left) = b.tick(cx, ui.time()) {
        ui.wake_in(Duration::from_secs_f32(left));
    }
    let found = match &b.check {
        Check::Found(a) => Some(a.clone()),
        _ => None,
    };
    let mut submit = false;
    let mut shown = b.text.clone();
    let opts = FieldOpts {
        placeholder: "https://…",
        style: TextStyle::albert(14.0, 500).color(th.ink(1.0)),
        autofocus: true,
        ..Default::default()
    };
    let (input, out) = text_field(ui, field, &mut shown, opts);
    if out.changed {
        b.edit(&shown);
    }
    submit |= out.submitted;
    let refused = matches!(b.check, Check::Refused(_));
    let edge = if refused { th.danger } else { th.ink(0.25) };
    let field_box = col()
        .grow(1.0)
        .min_w(0.0)
        .child(input.margin(8.0, 0.0, 6.0, 0.0))
        .child(div().h(if refused { 2.0 } else { 1.0 }).w_full().bg(edge));

    let go_card = |ui: &mut Ui, a: &AddOn| -> El<'static> {
        let first: String = a
            .name
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_default();
        row()
            .align_center()
            .gap(12.0)
            .pad(14.0, 14.0, 14.0, 14.0)
            .radius(14.0)
            .bg(th.accent.with_alpha(0.12))
            .border(1.0, th.accent.with_alpha(0.35))
            .margin(12.0, 0.0, 0.0, 0.0)
            .child(
                row()
                    .size(36.0, 36.0)
                    .no_shrink()
                    .justify_center()
                    .radius(10.0)
                    .bg(th.accent)
                    .child(text(first, TextStyle::manrope(16.0, 800).color(Color::hex(0x2A1205)))),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text(
                        a.name.clone(),
                        TextStyle::albert(15.0, 700).color(th.ink(1.0)).lines(1),
                    ))
                    .child(
                        text(
                            found_line(&add_on_host(&a.base), &a.version),
                            TextStyle::albert(13.0, 400).color(th.ink(0.52)).lines(2),
                        )
                        .margin(2.0, 0.0, 0.0, 0.0),
                    ),
            )
            .child(word(ui, sub(me, 914), "Cancel"))
            .child(button(ui, sub(me, 915), "Add", None, Tone::Accent))
    };

    let mut el = col()
        .margin(6.0, 0.0, 0.0, 0.0)
        .pad(18.0, 0.0, 18.0, 0.0)
        .hairline(Side::Top, th.ink(0.07))
        .child(text("Add an add-on", TextStyle::albert(15.0, 700).color(th.ink(1.0))))
        .child(
            text(
                "Paste the link its maker gave you.",
                TextStyle::albert(13.0, 400).color(th.ink(0.52)),
            )
            .margin(3.0, 0.0, 0.0, 0.0),
        );
    let mut inline = row()
        .align_center()
        .gap(12.0)
        .margin(12.0, 0.0, 0.0, 0.0)
        .child(field_box);
    if found.is_none() {
        inline = inline.child(word(ui, cancel, "Cancel"));
        let idle = row()
            .pad(7.0, 16.0, 7.0, 16.0)
            .radius(16.0)
            .bg(th.ink(0.1))
            .child(text("Add", TextStyle::albert(14.0, 700).color(th.ink(0.45))));
        inline = inline.child(idle);
    }
    el = el.child(inline);
    match &b.check {
        Check::Checking => {
            el = el.child(
                row()
                    .align_center()
                    .gap(8.0)
                    .margin(12.0, 0.0, 0.0, 0.0)
                    .child(spinner(ui, 16.0, th.accent))
                    .child(text(
                        "Checking the link…",
                        TextStyle::albert(13.0, 400).color(th.ink(0.52)),
                    )),
            );
        }
        Check::Found(a) => el = el.child(go_card(ui, a)),
        Check::Refused(p) => {
            let (bold, hint) = refused_text(*p);
            el = el
                .child(text(bold, TextStyle::albert(13.5, 700).color(th.danger).lines(2)).margin(10.0, 0.0, 0.0, 0.0))
                .child_if(!hint.is_empty(), || {
                    text(hint, TextStyle::albert(13.0, 400).color(th.danger).lines(3))
                });
        }
        Check::Idle => {}
    }
    let add_now = found.is_some() && (ui.clicked(sub(me, 915)) || submit);
    if ui.clicked(cancel) || ui.clicked(sub(me, 914)) {
        b.close();
    } else if add_now && let Some(a) = found {
        add_add_on(cx, a);
        b.close();
    }
    el
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;
    use sources::lossless::MONOCHROME;

    fn addon(name: &str) -> AddOn {
        AddOn {
            key: name.to_lowercase(),
            base: format!("https://{name}.net"),
            name: name.into(),
            version: "1".into(),
            on: true,
            wifi_only: false,
        }
    }

    #[test]
    fn source_lines() {
        assert_eq!(
            addon_line("addon.example", "1.2", "Working"),
            "addon.example · version 1.2 · Working"
        );
        assert_eq!(addon_line("h", "", "Off"), "h · Off");
        assert_eq!(monochrome_line(true), "Unofficial, can stop working any day.");
        assert_eq!(monochrome_line(false), "Off");
    }

    #[test]
    fn refused_words() {
        assert_eq!(
            refused_text(AddOnProblem::Unreachable),
            ("Couldn't reach it. Check the link.".into(), "".into())
        );
        assert_eq!(
            refused_text(AddOnProblem::NotSafe),
            (
                "Use an https link.".into(),
                "Plain http only works for a server on your home network.".into()
            )
        );
    }

    #[test]
    fn found_words() {
        assert_eq!(
            found_line("h.net", "2"),
            "h.net · version 2 · goes to the bottom of the list"
        );
        assert_eq!(found_line("h.net", ""), "h.net · goes to the bottom of the list");
    }

    #[test]
    fn old_check_is_ignored() {
        let mut b = AddBox::default();
        b.edit("https://a");
        let first = b.check_id();
        b.edit("https://b");
        b.answer(first, Ok(addon("A")));
        assert_eq!(b.check, Check::Checking);
        b.answer(b.check_id(), Err(AddOnProblem::NotSafe));
        assert_eq!(b.check, Check::Refused(AddOnProblem::NotSafe));
        b.edit("  ");
        assert_eq!(b.check, Check::Idle);
    }

    #[test]
    fn add_toggle_remove_keep_order() {
        testkit::with_fake_cx(|cx| {
            add_add_on(cx, addon("A"));
            add_add_on(cx, addon("B"));
            assert_eq!(load(cx).0, [MONOCHROME, "addon-a", "addon-b"]);
            toggle_add_on(cx, "a", false);
            assert!(!load(cx).1[0].on);
            remove_add_on(cx, "a");
            assert_eq!(load(cx).0, [MONOCHROME, "addon-b"]);
            assert_eq!(
                cx.settings.lossless_order_raw().as_deref(),
                Some(r#"["monochrome","addon-b"]"#)
            );
        });
    }

    #[test]
    fn the_same_link_is_kept_once() {
        testkit::with_fake_cx(|cx| {
            add_add_on(cx, addon("A"));
            add_add_on(cx, addon("B"));
            let again = AddOn {
                key: "a-2".into(),
                ..addon("A")
            };
            add_add_on(cx, again.clone());
            assert_eq!(load(cx).1, [addon("B"), again]);
            assert_eq!(
                cx.settings.lossless_order_raw().as_deref(),
                Some(r#"["monochrome","addon-b","addon-a-2"]"#)
            );
        });
    }

    #[test]
    fn view_builds() {
        testkit::with_fake_cx(|cx| {
            add_add_on(cx, addon("A"));
            let mut ui = engine::testing::ui_only();
            let mut back = false;
            let _ = view(&mut ui, cx, &mut back);
            assert!(!back);
        });
    }
}
