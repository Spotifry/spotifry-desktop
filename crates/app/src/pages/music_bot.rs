//! The music bot page: who listens, who may change the music, where the bot answers, and its setup.

use crate::pages::kit::{Job, action, kicker, section};
use crate::{AppCx, Page};
use engine::widgets::{FieldOpts, Tone, button, link, segmented, text_field};
use engine::{
    Color, Cursor, El, Fit, Id, Role, Side, TextStyle, Ui, col, div, icon, id, image, row, spacer, sub, text,
};
use platform::bot::{BotMember, BotServer, BotStatus, DiscordBot, Named, ServerRules, TokenStore};
use std::sync::Arc;
use std::time::Duration;
use store::Settings;

const ONLINE: Color = Color::hex(0x3BA55C);
const FACES: [u32; 5] = [0xC2562B, 0x3C6DB5, 0x5E8A47, 0x8A4FB0, 0xB0475E];
/// Side by side from this width, else one over the other.
const WIDE: f32 = 640.0;

/// "Ali", "Ali and Rina", "Ali, Rina and Dimas", "Ali, Rina and 3 more".
pub fn names(all: &[String]) -> String {
    match all {
        [] => "Nobody listening".into(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b} and {c}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
    }
}

/// The voice channels the bot may be brought into: with "Only these" voice channels, only those.
pub fn joinable(s: &BotServer, rules: &ServerRules) -> Vec<Named> {
    let Some(only) = &rules.only_channels else {
        return s.voice.clone();
    };
    let some: Vec<Named> = s
        .voice
        .iter()
        .filter(|c| only.iter().any(|o| o.id == c.id))
        .cloned()
        .collect();
    if some.is_empty() { s.voice.clone() } else { some }
}

/// The step to do now: the first until something is pasted.
pub fn setup_step(paste: &str) -> u8 {
    if paste.is_empty() { 1 } else { 2 }
}

/// Saves a non-blank paste and clears it; false when there was nothing to save.
pub fn save_token(tokens: &TokenStore, paste: &mut String) -> bool {
    if paste.trim().is_empty() || tokens.write(paste).is_err() {
        return false;
    }
    paste.clear();
    true
}

pub fn remove_token(tokens: &TokenStore, settings: &Settings) {
    settings.set_discord_bot(false);
    tokens.clear();
}

fn face_colour(who: &str) -> Color {
    let h = who
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    Color::hex(FACES[(h % FACES.len() as u32) as usize])
}

fn face<'a>(ui: &mut Ui, m: &BotMember, size: f32) -> El<'a> {
    let ring = ui.theme().bg;
    let img = m.avatar.as_deref().and_then(|u| ui.images.get(u, size, size, 2.0));
    let base = div().size(size, size).no_shrink().circle().clip().border(2.0, ring);
    match img {
        Some(i) => base.child(image(Some(i), Fit::Cover).size(size, size)),
        None => base
            .bg(face_colour(&m.id))
            .flex_row()
            .align_center()
            .justify_center()
            .child(text(
                m.name.chars().take(1).collect::<String>().to_uppercase(),
                TextStyle::albert(size * 0.45, 700).color(Color::hex(0xFFFFFF)),
            )),
    }
}

/// A row of words with a word-button at its end; `true` when pressed.
fn line<'a>(
    ui: &mut Ui,
    at: Id,
    title: String,
    subtitle: Option<String>,
    act: &'static str,
    danger: bool,
) -> (El<'a>, bool) {
    let th = *ui.theme();
    let words = col()
        .grow(1.0)
        .min_w(0.0)
        .child(text(title.clone(), TextStyle::albert(15.0, 600).color(th.ink).lines(1)))
        .child_opt(
            subtitle
                .map(|s| text(s, TextStyle::albert(13.0, 400).color(th.ink(0.52)).lines(2)).margin(3.0, 0.0, 0.0, 0.0)),
        );
    let el = row()
        .id(at)
        .role(Role::Button)
        .label(title)
        .cursor(Cursor::Pointer)
        .w_full()
        .min_h(64.0)
        .gap(24.0)
        .pad(15.0, 0.0, 15.0, 0.0)
        .child(words)
        .child(action(act, danger));
    (el, ui.clicked(at))
}

fn note<'a>(ui: &Ui, t: &'a str, size: f32) -> El<'a> {
    text(t, TextStyle::albert(size, 400).color(ui.theme().ink(0.52)))
}

struct Pill {
    label: String,
    icon: Option<&'static str>,
    person: Option<BotMember>,
    fixed: bool,
    gone: bool,
}

impl Pill {
    fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            person: None,
            fixed: false,
            gone: false,
        }
    }
}

/// A DJ or channel: removable with ×, greyed with "gone" when the server no longer has it. `true` when × was pressed.
fn pill<'a>(ui: &mut Ui, at: Id, p: Pill) -> (El<'a>, bool) {
    let th = *ui.theme();
    let ink = if p.fixed {
        th.accent
    } else if p.gone {
        th.ink(0.6)
    } else {
        th.ink
    };
    let x = sub(at, 1);
    let mut el = row()
        .id(at)
        .h(34.0)
        .gap(6.0)
        .radius(17.0)
        .bg(if p.fixed {
            th.accent.with_alpha(0.16)
        } else {
            th.ink(0.08)
        })
        .pad(0.0, 2.0, 0.0, if p.person.is_some() { 4.0 } else { 12.0 })
        .child_opt(p.icon.map(|i| icon(i, 16.0, ink)));
    if let Some(m) = &p.person {
        el = el.child(face(ui, m, 26.0));
    }
    el = el.child(text(p.label.clone(), TextStyle::albert(13.0, 600).color(ink).lines(1)));
    if p.gone {
        el = el.child(text("gone", TextStyle::albert(12.0, 400).color(th.ink(0.6))));
    }
    let removed = if p.fixed {
        el = el.child(div().w(10.0));
        false
    } else {
        el = el.child(
            row()
                .id(x)
                .size(32.0, 32.0)
                .circle()
                .justify_center()
                .role(Role::Button)
                .label(format!("Remove {}", p.label))
                .cursor(Cursor::Pointer)
                .child(text("×", TextStyle::albert(16.0, 400).color(th.ink(0.52)))),
        );
        ui.clicked(x)
    };
    (el, removed)
}

/// An outlined "+ …" chip.
fn add_chip<'a>(ui: &mut Ui, at: Id, label: &'a str) -> (El<'a>, bool) {
    let th = *ui.theme();
    let el = row()
        .id(at)
        .h(34.0)
        .gap(6.0)
        .radius(17.0)
        .px(12.0)
        .border(1.0, th.ink(0.25))
        .role(Role::Button)
        .label(label)
        .cursor(Cursor::Pointer)
        .child(icon("plus", 16.0, th.ink(0.52)))
        .child(text(label, TextStyle::albert(13.0, 600).color(th.ink(0.52)).lines(1)));
    (el, ui.clicked(at))
}

/// A row in a picker list; `true` when pressed.
fn pick<'a>(
    ui: &mut Ui,
    at: Id,
    label: String,
    who: Option<&BotMember>,
    glyph: Option<&'static str>,
) -> (El<'a>, bool) {
    let th = *ui.theme();
    let bg = if ui.hovered(at) { th.ink(0.06) } else { th.ink(0.0) };
    let mut el = row()
        .id(at)
        .w_full()
        .gap(10.0)
        .radius(8.0)
        .bg(bg)
        .pad(8.0, 8.0, 8.0, 8.0)
        .role(Role::Button)
        .label(label.clone())
        .cursor(Cursor::Pointer);
    if let Some(m) = who {
        el = el.child(face(ui, m, 26.0));
    }
    el = el
        .child_opt(glyph.map(|g| icon(g, 18.0, th.ink(0.52))))
        .child(text(label, TextStyle::albert(14.0, 400).color(th.ink).lines(1)));
    (el, ui.clicked(at))
}

fn tray<'a>(ui: &Ui, rows: Vec<El<'a>>) -> El<'a> {
    col()
        .w_full()
        .margin(12.0, 0.0, 0.0, 0.0)
        .radius(12.0)
        .bg(ui.theme().ink(0.08))
        .p(12.0)
        .gap(4.0)
        .children(rows)
}

/// A search or paste box with the field inside it.
fn field_box<'a>(ui: &mut Ui, at: Id, value: &mut String, opts: FieldOpts<'_>) -> (El<'a>, bool) {
    let th = *ui.theme();
    let (f, out) = text_field(
        ui,
        at,
        value,
        FieldOpts {
            style: TextStyle::albert(14.0, 400).color(th.ink),
            ..opts
        },
    );
    let el = row()
        .grow(1.0)
        .h(40.0)
        .radius(10.0)
        .bg(th.ink(0.06))
        .border(1.0, th.ink(0.07))
        .px(12.0)
        .child(f.grow(1.0));
    (el, out.submitted)
}

fn rights<'a>(ui: &Ui, glyph: &'static str, title: &'a str, subtitle: &'a str, rows: &[(&'a str, &'a str)]) -> El<'a> {
    let th = *ui.theme();
    let mut c = col()
        .grow(1.0)
        .min_w(0.0)
        .pad(14.0, 18.0, 14.0, 18.0)
        .child(
            row()
                .gap(8.0)
                .child(icon(glyph, 18.0, th.ink))
                .child(text(title, TextStyle::albert(15.0, 600).color(th.ink))),
        )
        .child(note(ui, subtitle, 13.0).margin(0.0, 0.0, 6.0, 0.0));
    for (what, cmd) in rows {
        let (main, extra) = what.split_once(" · ").map_or((*what, None), |(a, b)| (a, Some(b)));
        c = c.child(
            row()
                .w_full()
                .py(9.0)
                .hairline(Side::Top, th.ink(0.07))
                .child(text(main, TextStyle::albert(14.0, 400).color(th.ink)))
                .child(match extra {
                    Some(e) => text(
                        format!("  · {e}"),
                        TextStyle::albert(12.0, 400).color(th.ink(0.52)).lines(1),
                    )
                    .grow(1.0)
                    .min_w(0.0),
                    None => spacer(),
                })
                .child(
                    text(*cmd, TextStyle::albert(12.0, 400).color(th.ink(0.52)).lines(1))
                        .no_shrink()
                        .px(6.0)
                        .py(2.0)
                        .radius(4.0)
                        .bg(th.ink(0.08)),
                ),
        );
    }
    c
}

fn step<'a>(ui: &Ui, n: u8, now: u8, title: &'a str, body: &'a str, below: Option<El<'a>>) -> El<'a> {
    let th = *ui.theme();
    let on = n == now;
    let dot = row().size(26.0, 26.0).no_shrink().circle().justify_center().child(text(
        n.to_string(),
        TextStyle::albert(13.0, 700).color(if on { th.on_accent } else { th.ink(0.52) }),
    ));
    let dot = if on {
        dot.bg(th.accent)
    } else {
        dot.border(1.0, th.ink(0.3))
    };
    row().w_full().gap(14.0).align_start().child(dot).child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .margin(3.0, 0.0, 0.0, 0.0)
            .child(text(
                title,
                TextStyle::albert(15.0, 600).color(if on { th.ink } else { th.ink(0.52) }),
            ))
            .child(note(ui, body, 13.0))
            .child_opt(below),
    )
}

pub struct MusicBotPage {
    paste: String,
    problem: Option<String>,
    picked: Option<String>,
    picking_dj: bool,
    picking_channel: bool,
    moving: bool,
    query: String,
    people: Vec<BotMember>,
    people_for: Option<(String, String)>,
    people_job: Option<Job<Vec<BotMember>>>,
    listeners: Vec<BotMember>,
    listeners_for: Option<BotStatus>,
    listeners_job: Option<Job<Vec<BotMember>>>,
    voice_job: Option<Job<Option<String>>>,
}

impl MusicBotPage {
    pub fn new(_cx: &AppCx) -> Self {
        Self {
            paste: String::new(),
            problem: None,
            picked: None,
            picking_dj: false,
            picking_channel: false,
            moving: false,
            query: String::new(),
            people: vec![],
            people_for: None,
            people_job: None,
            listeners: vec![],
            listeners_for: None,
            listeners_job: None,
            voice_job: None,
        }
    }

    fn voice(&mut self, cx: &AppCx, run: impl Future<Output = Option<String>> + Send + 'static) {
        self.problem = None;
        self.voice_job = Some(Job::spawn(cx, run));
    }

    /// What came back from the jobs, and the ones the state now asks for.
    fn poll(&mut self, cx: &AppCx, bot: &Arc<DiscordBot>, status: &BotStatus, in_voice: bool, server: Option<&str>) {
        if let Some(r) = self.voice_job.as_mut().and_then(Job::take) {
            self.problem = r;
            self.voice_job = None;
        }
        if let Some(l) = self.listeners_job.as_mut().and_then(Job::take) {
            self.listeners = l;
            self.listeners_job = None;
        }
        if let Some(p) = self.people_job.as_mut().and_then(Job::take) {
            self.people = p;
            self.people_job = None;
        }
        if !in_voice {
            self.listeners.clear();
            self.listeners_for = None;
        } else if self.listeners_for.as_ref() != Some(status) {
            self.listeners_for = Some(status.clone());
            let b = bot.clone();
            self.listeners_job = Some(Job::spawn(cx, async move { b.listeners().await }));
        }
        let want = server
            .filter(|_| self.picking_dj)
            .map(|s| (s.to_string(), self.query.clone()));
        if want.is_some() && self.people_for != want {
            let (s, q) = want.clone().unwrap_or_default();
            let b = bot.clone();
            self.people_job = Some(Job::spawn(cx, async move {
                tokio::time::sleep(Duration::from_millis(250)).await;
                b.members(&s, &q).await
            }));
        }
        self.people_for = want;
    }
}

impl Page for MusicBotPage {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        let th = *ui.theme();
        let Some(bot) = cx.desktop().map(|d| d.bot_arc()) else {
            return col().child(text("Music bot", TextStyle::manrope(30.0, 800).color(th.ink)));
        };
        let status = bot.status().borrow().clone();
        let servers = bot.servers().borrow().clone();
        let place = bot.place();
        let server = self
            .picked
            .as_ref()
            .and_then(|p| servers.iter().find(|s| &s.id == p))
            .or_else(|| {
                place
                    .as_ref()
                    .and_then(|p| servers.iter().find(|s| s.id == p.server_id))
            })
            .or(servers.first())
            .cloned();
        self.poll(
            cx,
            &bot,
            &status,
            place.is_some(),
            server.as_ref().map(|s| s.id.as_str()),
        );
        let rules_of = |id: &str| bot.rules().get(id);
        let on = cx.settings.discord_bot();
        let mut page = col().w_full().pad(0.0, 0.0, 24.0, 0.0);

        // the top: back, title with its switch, the status and the last problem
        let back = id("mb.back");
        let back_link = link(ui, back, "‹ Back", TextStyle::albert(14.0, 600).color(th.ink(0.52)));
        if ui.clicked(back) {
            cx.nav.back();
        }
        let switch = engine::widgets::switch(ui, id("mb.sw"), on);
        let switch = row()
            .id(id("mb.on2"))
            .role(Role::Toggle)
            .label("Music bot")
            .toggled(on)
            .cursor(Cursor::Pointer)
            .child(switch);
        if ui.clicked(id("mb.on2")) {
            cx.settings.set_discord_bot(!on);
        }
        let dot = match &status {
            BotStatus::Online { .. } | BotStatus::InVoice { .. } => ONLINE,
            BotStatus::Failed(_) => th.danger,
            _ => th.ink(0.5),
        };
        page = page
            .child(back_link)
            .child(
                row()
                    .w_full()
                    .margin(6.0, 0.0, 0.0, 0.0)
                    .child(text("Music bot", TextStyle::manrope(30.0, 800).color(th.ink)).grow(1.0))
                    .child(switch),
            )
            .child(
                row()
                    .gap(8.0)
                    .margin(4.0, 0.0, 0.0, 0.0)
                    .child(div().size(8.0, 8.0).circle().bg(dot))
                    .child(text(
                        status.text(),
                        TextStyle::albert(14.0, 400).color(if matches!(status, BotStatus::Failed(_)) {
                            th.danger
                        } else {
                            th.ink(0.52)
                        }),
                    )),
            )
            .child_opt(
                self.problem
                    .clone()
                    .map(|p| text(p, TextStyle::albert(13.0, 400).color(th.danger)).margin(6.0, 0.0, 0.0, 0.0)),
            );

        // join a voice channel
        if place.is_none() && matches!(status, BotStatus::Online { .. }) && !servers.is_empty() {
            let mut rows = vec![];
            for s in &servers {
                for (i, c) in joinable(s, &rules_of(&s.id)).into_iter().enumerate() {
                    let at = sub(id(&format!("mb.join.{}", s.id)), i as u64);
                    let subtitle = (servers.len() > 1).then(|| s.name.clone());
                    let (r, hit) = line(ui, at, c.name, subtitle, "Join", false);
                    if hit {
                        let (b, sid, cid) = (bot.clone(), s.id.clone(), c.id);
                        self.voice(cx, async move { b.join_quietly(&sid, &cid).await });
                    }
                    rows.push(r);
                }
            }
            page = page.child(section(Some("Join a voice channel"), rows));
        }

        // in voice now
        if let Some(at) = &place {
            let mut rows = vec![];
            let faces = self
                .listeners
                .iter()
                .take(4)
                .map(|m| face(ui, m, 28.0).margin(0.0, 0.0, 0.0, -6.0))
                .collect::<Vec<_>>();
            let who = names(&self.listeners.iter().map(|m| m.name.clone()).collect::<Vec<_>>());
            rows.push(
                row()
                    .w_full()
                    .gap(12.0)
                    .pad(12.0, 0.0, 12.0, 0.0)
                    .child(icon("volume", 20.0, th.ink))
                    .child(
                        text(
                            at.channel_name.clone(),
                            TextStyle::albert(15.0, 600).color(th.ink).lines(1),
                        )
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(row().children(faces))
                    .child(text(who, TextStyle::albert(13.0, 400).color(th.ink(0.52)))),
            );
            if let Some(song) = cx.state.player.current() {
                let by = bot
                    .added_by(&song.id)
                    .map(|n| format!(" · added by {n}"))
                    .unwrap_or_default();
                let cover = song
                    .thumbnail_url
                    .as_deref()
                    .and_then(|u| ui.images.get(&crate::art_at(u, false), 48.0, 48.0, 2.0));
                rows.push(
                    row()
                        .w_full()
                        .gap(12.0)
                        .pad(12.0, 0.0, 12.0, 0.0)
                        .child(
                            image(cover, Fit::Cover)
                                .size(48.0, 48.0)
                                .no_shrink()
                                .radius(6.0)
                                .clip()
                                .bg(th.ink(0.08)),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .child(text(
                                    song.title.clone(),
                                    TextStyle::albert(15.0, 600).color(th.ink).lines(1),
                                ))
                                .child(text(
                                    format!("{}{by}", song.artist),
                                    TextStyle::albert(13.0, 400).color(th.ink(0.52)).lines(1),
                                )),
                        ),
                );
            }
            let playing = cx.state.detail.wants_play;
            let toggle = button(
                ui,
                id("mb.toggle"),
                if playing { "Pause" } else { "Play" },
                Some(if playing { "pause" } else { "play" }),
                Tone::Plain,
            );
            let skip = button(ui, id("mb.skip"), "Skip", Some("next"), Tone::Plain);
            if ui.clicked(id("mb.toggle")) {
                cx.msg(crate::Msg::Shell(crate::ShellMsg::PlayClicked));
            }
            if ui.clicked(id("mb.skip")) {
                cx.send(audio::Command::Next);
            }
            let leave_id = id("mb.leave");
            let leave = row()
                .id(leave_id)
                .h(44.0)
                .px(20.0)
                .radius(22.0)
                .border(1.0, th.danger.with_alpha(0.5))
                .role(Role::Button)
                .label("Leave channel")
                .cursor(Cursor::Pointer)
                .child(text("Leave channel", TextStyle::albert(15.0, 600).color(th.danger)));
            if ui.clicked(leave_id) {
                let b = bot.clone();
                self.voice(cx, async move {
                    b.leave_voice().await;
                    None
                });
            }
            let others: Vec<Named> = server
                .as_ref()
                .map(|s| joinable(s, &rules_of(&s.id)))
                .unwrap_or_default()
                .into_iter()
                .filter(|c| c.id != at.channel_id)
                .collect();
            let mut buttons = row()
                .w_full()
                .wrap()
                .gap(12.0)
                .pad(12.0, 18.0, 12.0, 18.0)
                .child(toggle)
                .child(skip)
                .child(leave);
            if !others.is_empty() {
                let mv = id("mb.move");
                if ui.clicked(mv) {
                    self.moving = !self.moving;
                }
                buttons = buttons.child(spacer()).child(note(ui, "Move to", 13.0)).child(
                    row()
                        .id(mv)
                        .h(40.0)
                        .gap(6.0)
                        .px(14.0)
                        .radius(10.0)
                        .bg(th.ink(0.08))
                        .role(Role::Button)
                        .label("Another channel")
                        .cursor(Cursor::Pointer)
                        .child(text(
                            "Another channel",
                            TextStyle::albert(14.0, 600).color(th.ink).lines(1),
                        ))
                        .child(icon("chevron-down", 18.0, th.ink(0.52))),
                );
            }
            rows.push(buttons);
            if self.moving {
                let mut list = vec![];
                for (i, c) in others.into_iter().enumerate() {
                    let (r, hit) = pick(ui, sub(id("mb.moveto"), i as u64), c.name, None, Some("volume"));
                    if hit {
                        self.moving = false;
                        let (b, cid) = (bot.clone(), c.id);
                        self.voice(cx, async move { b.move_to(&cid).await });
                    }
                    list.push(r);
                }
                rows.push(tray(ui, list));
            }
            page = page.child(section(Some("In voice now"), rows));
        }

        if let Some(server) = &server {
            if servers.len() >= 2 {
                let mut chips = row().wrap().gap(8.0).margin(22.0, 0.0, 0.0, 0.0);
                for (i, s) in servers.iter().enumerate() {
                    let at = sub(id("mb.server"), i as u64);
                    if ui.clicked(at) {
                        self.picked = Some(s.id.clone());
                        self.picking_dj = false;
                        self.picking_channel = false;
                    }
                    chips = chips.child(server_chip(ui, at, s.name.clone(), s.id == server.id));
                }
                page = page.child(chips);
            }
            let rules = rules_of(&server.id);
            page = page
                .child(self.who(ui, cx, &bot, server, &rules))
                .child(self.where_(ui, &bot, server, &rules));
        }
        page.child(self.setup(ui, cx, &bot))
    }
}

fn server_chip<'a>(ui: &mut Ui, at: Id, label: String, on: bool) -> El<'a> {
    let th = *ui.theme();
    row()
        .id(at)
        .px(12.0)
        .py(6.0)
        .radius(15.0)
        .bg(if on { th.ink(0.11) } else { th.ink(0.06) })
        .role(Role::Button)
        .label(label.clone())
        .toggled(on)
        .cursor(Cursor::Pointer)
        .child(text(
            label,
            TextStyle::albert(13.0, if on { 600 } else { 400 })
                .color(if on { th.ink } else { th.ink(0.5) })
                .lines(1),
        ))
}

impl MusicBotPage {
    fn who<'a>(
        &mut self,
        ui: &mut Ui,
        cx: &AppCx,
        bot: &Arc<DiscordBot>,
        server: &BotServer,
        rules: &ServerRules,
    ) -> El<'a> {
        let th = *ui.theme();
        let save = |r: ServerRules| bot.rules().set(&server.id, r);
        let everyone = rights(
            ui,
            "headphones",
            "Everyone in the voice channel",
            "Friends can still pick the music.",
            &[
                ("Add songs", "/play"),
                ("See the queue", "/queue"),
                ("See what's playing", "/nowplaying"),
            ],
        );
        let djs = rights(
            ui,
            "star",
            "DJs only",
            "What could ruin it for everyone.",
            &[
                ("Skip", "/skip"),
                ("Pause and resume", "/pause"),
                ("Play a playlist · replaces the queue", "/playlist"),
                ("Make the bot leave", "/leave"),
            ],
        );
        let box_id = id("mb.who");
        let wide = ui.rect(box_id).is_none_or(|r| r.w >= WIDE);
        let rights = if wide {
            row()
                .passive(box_id)
                .w_full()
                .align_start()
                .child(everyone)
                .child(div().w(1.0).h(60.0).bg(th.ink(0.07)))
                .child(djs)
        } else {
            col()
                .passive(box_id)
                .w_full()
                .child(everyone)
                .child(div().w_full().h(1.0).bg(th.ink(0.07)))
                .child(djs)
        };

        let mut chips = row().wrap().gap(8.0).margin(12.0, 0.0, 0.0, 0.0);
        let mut pill_ = Pill::new("You (owner)");
        pill_.icon = Some("star");
        pill_.fixed = true;
        chips = chips.child(pill(ui, id("mb.owner"), pill_).0);
        let role_ids: Vec<&str> = server.roles.iter().map(|r| r.id.as_str()).collect();
        for (i, r) in rules.dj_roles.iter().enumerate() {
            let mut p = Pill::new(format!("@{}", r.name));
            p.gone = !role_ids.contains(&r.id.as_str());
            let (el, gone) = pill(ui, sub(id("mb.role"), i as u64), p);
            if gone {
                let mut next = rules.clone();
                next.dj_roles.retain(|x| x.id != r.id);
                save(next);
            }
            chips = chips.child(el);
        }
        for (i, who) in rules.dj_people.iter().enumerate() {
            let mut p = Pill::new(who.name.clone());
            p.person = Some(BotMember {
                id: who.id.clone(),
                name: who.name.clone(),
                avatar: None,
            });
            let (el, gone) = pill(ui, sub(id("mb.person"), i as u64), p);
            if gone {
                let mut next = rules.clone();
                next.dj_people.retain(|x| x.id != who.id);
                save(next);
            }
            chips = chips.child(el);
        }
        let (add, hit) = add_chip(ui, id("mb.adddj"), "Add a role or person");
        if hit {
            self.picking_dj = !self.picking_dj;
        }
        chips = chips.child(add);

        let intent = bot.members_intent();
        let mut dj = col()
            .w_full()
            .pad(14.0, 18.0, 14.0, 18.0)
            .hairline(Side::Top, th.ink(0.07))
            .child(text("DJs", TextStyle::albert(15.0, 600).color(th.ink)))
            .child(note(ui, "You're always a DJ, so nobody can lock you out.", 13.0))
            .child(chips);
        if !intent {
            let guide = id("mb.guide1");
            let l = link(ui, guide, "Setup guide", TextStyle::albert(13.0, 600).color(th.accent));
            if ui.clicked(guide) {
                cx.open_url(platform::links::SETUP_GUIDE_URL);
            }
            dj = dj.child(
                row()
                    .gap(10.0)
                    .margin(10.0, 0.0, 0.0, 0.0)
                    .child(
                        note(
                            ui,
                            "To pick anyone in the server, turn on Server Members Intent for your bot.",
                            13.0,
                        )
                        .shrink(1.0),
                    )
                    .child(l),
            );
        }
        if self.picking_dj {
            let q = self.query.trim().to_lowercase();
            let roles: Vec<&Named> = server
                .roles
                .iter()
                .filter(|r| r.name.to_lowercase().contains(&q) && !rules.dj_roles.iter().any(|x| x.id == r.id))
                .collect();
            let folks: Vec<&BotMember> = self
                .people
                .iter()
                .filter(|p| !rules.dj_people.iter().any(|x| x.id == p.id))
                .collect();
            let (search, _) = field_box(
                ui,
                id("mb.search"),
                &mut self.query,
                FieldOpts {
                    placeholder: "Search roles and people",
                    ..Default::default()
                },
            );
            let mut list = vec![search];
            if !roles.is_empty() {
                list.push(kicker("Roles").margin(8.0, 0.0, 2.0, 0.0));
            }
            for (i, r) in roles.iter().enumerate() {
                let (el, hit) = pick(ui, sub(id("mb.pickrole"), i as u64), format!("@{}", r.name), None, None);
                if hit {
                    let mut next = rules.clone();
                    next.dj_roles.push((*r).clone());
                    save(next);
                    self.picking_dj = false;
                }
                list.push(el);
            }
            if !folks.is_empty() {
                list.push(kicker("People").margin(8.0, 0.0, 2.0, 0.0));
            }
            for (i, p) in folks.iter().enumerate() {
                let (el, hit) = pick(ui, sub(id("mb.pickperson"), i as u64), p.name.clone(), Some(p), None);
                if hit {
                    let mut next = rules.clone();
                    next.dj_people.push(Named {
                        id: p.id.clone(),
                        name: p.name.clone(),
                    });
                    save(next);
                    self.picking_dj = false;
                }
                list.push(el);
            }
            if folks.is_empty() && !intent {
                list.push(
                    note(
                        ui,
                        "Without Server Members Intent, only people in a voice channel right now show up here.",
                        13.0,
                    )
                    .pad(8.0, 8.0, 8.0, 8.0),
                );
            } else if roles.is_empty() && folks.is_empty() {
                list.push(note(ui, "Nobody found.", 13.0).pad(8.0, 8.0, 8.0, 8.0));
            }
            dj = dj.child(tray(ui, list));
        }
        section(Some("Who can do what"), vec![rights, dj])
    }

    fn where_<'a>(&mut self, ui: &mut Ui, bot: &Arc<DiscordBot>, server: &BotServer, rules: &ServerRules) -> El<'a> {
        let th = *ui.theme();
        let save = |r: ServerRules| bot.rules().set(&server.id, r);
        let only = rules.only_channels.clone();
        let (strip, picked) = segmented(
            ui,
            id("mb.seg"),
            &["Any channel", "Only these"],
            usize::from(only.is_some()),
        );
        match (picked, &only) {
            (Some(0), _) => {
                let mut next = rules.clone();
                next.only_channels = None;
                save(next);
                self.picking_channel = false;
            }
            (Some(_), None) => {
                let mut next = rules.clone();
                next.only_channels = Some(vec![]);
                save(next);
            }
            _ => {}
        }
        let head = row()
            .w_full()
            .gap(24.0)
            .pad(14.0, 18.0, 14.0, 18.0)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text("Channels", TextStyle::albert(15.0, 600).color(th.ink)))
                    .child(note(ui, "The bot answers commands only in these channels. In any other channel it replies privately to the person who typed, saying where it answers. You're answered in every channel.", 13.0)),
            )
            .child(strip);
        let mut rows = vec![head];
        if let Some(only) = only {
            let all: Vec<&Named> = server.text.iter().chain(&server.voice).collect();
            let is_voice = |c: &Named| server.voice.iter().any(|v| v.id == c.id);
            let label = |c: &Named| {
                if is_voice(c) {
                    c.name.clone()
                } else {
                    format!("#{}", c.name)
                }
            };
            let mut chips = row().wrap().gap(8.0);
            for (i, c) in only.iter().enumerate() {
                let mut p = Pill::new(label(c));
                p.icon = is_voice(c).then_some("volume");
                p.gone = !all.iter().any(|x| x.id == c.id);
                let (el, gone) = pill(ui, sub(id("mb.chan"), i as u64), p);
                if gone {
                    let mut next = rules.clone();
                    next.only_channels = Some(only.iter().filter(|x| x.id != c.id).cloned().collect());
                    save(next);
                }
                chips = chips.child(el);
            }
            let (add, hit) = add_chip(ui, id("mb.addchan"), "Add a channel");
            if hit {
                self.picking_channel = !self.picking_channel;
            }
            let mut body = col()
                .w_full()
                .pad(14.0, 18.0, 14.0, 18.0)
                .hairline(Side::Top, th.ink(0.07))
                .child(chips.child(add));
            if !only.is_empty() && !only.iter().any(|c| all.iter().any(|x| x.id == c.id)) {
                body = body.child(
                    note(ui, "None of these channels exist any more, so I answer anywhere.", 13.0)
                        .margin(10.0, 0.0, 0.0, 0.0),
                );
            }
            if self.picking_channel {
                let mut list = vec![];
                for (i, c) in all.iter().filter(|c| !only.iter().any(|o| o.id == c.id)).enumerate() {
                    let (el, hit) = pick(
                        ui,
                        sub(id("mb.pickchan"), i as u64),
                        label(c),
                        None,
                        is_voice(c).then_some("volume"),
                    );
                    if hit {
                        let mut next = rules.clone();
                        let mut now = only.clone();
                        now.push((*c).clone());
                        next.only_channels = Some(now);
                        save(next);
                        self.picking_channel = false;
                    }
                    list.push(el);
                }
                if list.is_empty() {
                    list.push(note(ui, "Every channel is in the list.", 13.0).pad(8.0, 8.0, 8.0, 8.0));
                }
                body = body.child(tray(ui, list));
            }
            rows.push(body);
        }
        section(Some("Where it answers"), rows)
    }

    fn setup<'a>(&mut self, ui: &mut Ui, cx: &mut AppCx, bot: &Arc<DiscordBot>) -> El<'a> {
        let token = bot.tokens().read();
        let mut rows = vec![];
        match &token {
            None => {
                let now = setup_step(&self.paste);
                let save_id = id("mb.save");
                let (input, entered) = field_box(
                    ui,
                    id("mb.token"),
                    &mut self.paste,
                    FieldOpts {
                        placeholder: "Paste the token here",
                        secret: true,
                        ..Default::default()
                    },
                );
                let save = action("Save", false)
                    .id(save_id)
                    .role(Role::Button)
                    .label("Save")
                    .cursor(Cursor::Pointer)
                    .pad(8.0, 6.0, 8.0, 6.0);
                if entered || ui.clicked(save_id) {
                    save_token(bot.tokens(), &mut self.paste);
                }
                let paste_row = row()
                    .w_full()
                    .gap(12.0)
                    .margin(10.0, 0.0, 0.0, 0.0)
                    .child(input)
                    .child(save);
                rows.push(
                    col()
                        .w_full()
                        .gap(16.0)
                        .pad(16.0, 18.0, 16.0, 18.0)
                        .child(step(ui, 1, now, "Create the bot", "Go to discord.com/developers/applications and click New Application. Open Bot, click Reset Token and copy it.", None))
                        .child(step(ui, 2, now, "Paste the token", "Paste it here.", Some(paste_row)))
                        .child(step(ui, 3, now, "Invite it", "Click Add the bot to a server.", None)),
                );
            }
            Some(t) => {
                let (r, hit) = line(
                    ui,
                    id("mb.remove"),
                    "Bot token".into(),
                    Some("Kept on this computer only, never in backups.".into()),
                    "Remove",
                    true,
                );
                if hit {
                    remove_token(bot.tokens(), &cx.settings);
                }
                rows.push(r);
                let (r, hit) = line(
                    ui,
                    id("mb.invite"),
                    "Add the bot to a server".into(),
                    Some("Opens Discord in your browser, where you pick the server.".into()),
                    "Open",
                    false,
                );
                if hit && let Some(url) = platform::bot::invite_link(t) {
                    cx.open_url(&url);
                }
                rows.push(r);
            }
        }
        rows.push(note(ui, "In Discord's developer page, open Bot and turn off Public Bot, so only you can add it to a server. It leaves servers you're not in.", 12.5).pad(12.0, 0.0, 12.0, 0.0));
        let (r, hit) = line(
            ui,
            id("mb.guide"),
            "Setup guide".into(),
            Some("Making the bot, step by step.".into()),
            "Open",
            false,
        );
        if hit {
            cx.open_url(platform::links::SETUP_GUIDE_URL);
        }
        rows.push(r);
        rows.push(note(ui, "YouTube's rules don't allow playing its music to others. This is for you and your friends, on your own server, at your own risk.", 12.5).pad(12.0, 0.0, 12.0, 0.0));
        section(Some("Setup"), rows)
    }
}
