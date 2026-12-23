//! Settings: a list of groups and the picked group's rows.

mod about;
mod change_log;
mod history;
mod look;
mod lossless;
mod skins;
mod small_groups;
mod sound;
mod storage;
mod sync;

pub(crate) use sync::{RemovalQuestion, SETTLE};

use crate::pages::kit::Job;
use crate::{AppCx, Page};
use engine::{Cursor, El, Key, Role, TextStyle, Ui, col, div, id, row, sub, text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsGroup {
    Sound,
    Look,
    Skins,
    Music,
    Lyrics,
    Discord,
    Storage,
    Sync,
    History,
    About,
    Changes,
}

use SettingsGroup::*;

const ALL: [SettingsGroup; 11] = [
    Sound, Look, Skins, Music, Lyrics, Discord, Storage, Sync, History, About, Changes,
];

impl SettingsGroup {
    pub fn title(self) -> &'static str {
        match self {
            Sound => "Sound & playback",
            Look => "Look",
            Skins => "Skins",
            Music => "Music on this computer",
            Lyrics => "Lyrics",
            Discord => "Discord",
            Storage => "Storage & backup",
            Sync => "Sync",
            History => "History",
            About => "About",
            Changes => "Change log",
        }
    }

    /// The name stored under `desktop_settings_group`.
    pub fn key(self) -> &'static str {
        match self {
            Sound => "Sound",
            Look => "Look",
            Skins => "Skins",
            Music => "Music",
            Lyrics => "Lyrics",
            Discord => "Discord",
            Storage => "Storage",
            Sync => "Sync",
            History => "History",
            About => "About",
            Changes => "Changes",
        }
    }

    /// An unknown or missing name opens Sound.
    pub fn from_key(k: Option<&str>) -> Self {
        ALL.into_iter().find(|g| Some(g.key()) == k).unwrap_or(Sound)
    }
}

/// What the group list's second lines are made from.
pub struct SummaryFacts {
    pub lossless_on: bool,
    pub fade: u32,
    pub eq_on: bool,
    pub eq_preset: Option<String>,
    /// The stored accent name, "EMBER".
    pub accent: String,
    pub hide_non_music: bool,
    pub lyrics_off: Vec<String>,
    /// The music bot's words when it isn't off.
    pub bot: Option<String>,
    pub storage_total: Option<u64>,
    pub sync: String,
    pub version: String,
    pub checked: String,
}

pub fn summary(g: SettingsGroup, f: &SummaryFacts) -> String {
    match g {
        Sound => {
            let lossless = if f.lossless_on { "Lossless on, " } else { "" };
            let fade = if f.fade == 0 {
                "Crossfade off".to_string()
            } else {
                format!("Crossfade {} s", f.fade)
            };
            let eq = if !f.eq_on {
                "Off"
            } else {
                match &f.eq_preset {
                    Some(p) => p.strip_prefix(audio::autoeq::AUTOEQ_PREFIX).unwrap_or(p),
                    None => "Custom",
                }
            };
            format!("{lossless}{fade}, Equalizer: {eq}")
        }
        Look => {
            let name = match f.accent.as_str() {
                "BLUE" => "Blue",
                "GOLDEN" => "Golden",
                "CHILI" => "Chili red",
                "CUSTOM" => "Custom",
                "COVER" => "Cover",
                _ => "Ember orange",
            };
            format!("{name} accent")
        }
        Skins => "Mini player looks".into(),
        Music => if f.hide_non_music {
            "Hiding clips and voice notes"
        } else {
            "Showing all audio"
        }
        .into(),
        Lyrics => {
            let all = sources::LYRICS_SOURCES.len();
            format!("{} of {all} sources on", all.saturating_sub(f.lyrics_off.len()))
        }
        Discord => format!("Music bot: {}", f.bot.as_deref().unwrap_or("Off")),
        Storage => match f.storage_total {
            Some(n) => format!("{} used by Spotifry", store::size_text(n)),
            None => "Counting…".into(),
        },
        Sync => f.sync.clone(),
        History => "Searches and listening history".into(),
        About => {
            let mut c = f.checked.chars();
            let checked: String = c
                .next()
                .map(|x| x.to_lowercase().chain(c).collect())
                .unwrap_or_default();
            format!("Version {} · {checked}", f.version)
        }
        Changes => "What's new in each version".into(),
    }
}

pub struct SettingsPage {
    group: SettingsGroup,
    /// Narrow window: the group is open, not the list.
    opened: bool,
    pub(crate) storage_total: Option<u64>,
    storage_job: Option<Job<u64>>,
    pub(crate) sound: sound::SoundState,
    pub(crate) look: look::LookState,
    skins: skins::SkinsState,
    pub(crate) small: small_groups::SmallState,
    pub(crate) storage: storage::StorageState,
    sync: sync::SyncState,
    pub(crate) history: history::HistoryState,
    pub(crate) about: about::AboutState,
    pub(crate) changes: change_log::ChangeLog,
}

impl SettingsPage {
    pub fn new(cx: &AppCx) -> Self {
        let mut p = Self {
            group: SettingsGroup::from_key(cx.settings.settings_group().as_deref()),
            opened: false,
            storage_total: None,
            storage_job: None,
            sound: Default::default(),
            look: Default::default(),
            skins: Default::default(),
            small: Default::default(),
            storage: Default::default(),
            sync: Default::default(),
            history: Default::default(),
            about: Default::default(),
            changes: change_log::ChangeLog::new(cx),
        };
        p.remeasure(cx);
        p
    }

    /// Counts the app's files again, once now and after "Clear".
    pub fn remeasure(&mut self, cx: &AppCx) {
        let (root, replay) = (cx.store.paths.root.clone(), cx.store.paths.replay_dir());
        self.storage_job = Some(Job::spawn(cx, async move {
            let u = tokio::task::spawn_blocking(move || store::measure_storage(&root, &replay)).await;
            u.map(|u| u.songs + u.covers + u.replay + u.database).unwrap_or(0)
        }));
    }

    /// Settings already open at Skins, where the mini player's own button leads.
    pub fn at_skins(cx: &AppCx) -> Self {
        let mut page = Self::new(cx);
        (page.group, page.opened) = (Skins, true);
        page
    }

    fn pick(&mut self, cx: &AppCx, g: SettingsGroup) {
        self.group = g;
        cx.settings.set_settings_group(g.key());
    }

    fn facts(&self, cx: &AppCx) -> SummaryFacts {
        let s = cx.sound();
        let add_ons = sources::lossless::parse_add_ons(&cx.settings.add_ons_raw().unwrap_or_default());
        SummaryFacts {
            lossless_on: sources::lossless::lossless_on(cx.settings.monochrome(), &add_ons),
            fade: s.fade_seconds,
            eq_on: s.eq_on,
            eq_preset: s.eq_preset.clone(),
            accent: match cx.settings.accent().0 {
                store::Accent::Ember => "EMBER",
                store::Accent::Blue => "BLUE",
                store::Accent::Golden => "GOLDEN",
                store::Accent::Chili => "CHILI",
                store::Accent::Custom => "CUSTOM",
                store::Accent::Cover => "COVER",
            }
            .into(),
            hide_non_music: cx.settings.hide_non_music(),
            lyrics_off: cx.settings.lyrics_off().into_iter().collect(),
            bot: cx
                .state
                .desktop
                .bot
                .as_ref()
                .filter(|b| **b != platform::bot::BotStatus::Off)
                .map(|b| b.text()),
            storage_total: self.storage_total,
            sync: sync::summary(&cx.state.data.sync),
            version: env!("CARGO_PKG_VERSION").into(),
            checked: platform::updates::checked_text(cx.settings.update_checked()),
        }
    }
}

const SPLIT_FROM: f32 = 700.0;

impl Page for SettingsPage {
    fn view<'a>(&'a mut self, ui: &mut Ui, cx: &mut AppCx) -> El<'a> {
        if let Some(n) = self.storage_job.as_mut().and_then(Job::take) {
            self.storage_total = Some(n);
            self.storage_job = None;
        }
        let th = *ui.theme();
        let width = cx.win.as_ref().map_or(1280.0, |w| w.size().0);
        let split = width >= SPLIT_FROM;
        let facts = self.facts(cx);

        // Up and Down walk the list
        let ids: Vec<_> = (0..ALL.len() as u64).map(|i| sub(id("settings-group"), i)).collect();
        if let Some(at) = ids.iter().position(|i| ui.is_focused(*i)) {
            let to = if ui.key_pressed(Key::Down) {
                Some((at + 1).min(ALL.len() - 1))
            } else if ui.key_pressed(Key::Up) {
                Some(at.saturating_sub(1))
            } else {
                None
            };
            if let Some(to) = to {
                ui.focus(ids[to]);
                if split {
                    self.pick(cx, ALL[to]);
                }
            }
        }

        let mut list = if split {
            col().w(230.0).no_shrink()
        } else {
            col().w_full()
        };
        for (i, g) in ALL.into_iter().enumerate() {
            let iid = ids[i];
            let picked = split && g == self.group;
            if ui.clicked(iid) {
                self.pick(cx, g);
                self.opened = true;
            }
            let hot = picked || ui.hovered(iid);
            let sum = summary(g, &facts);
            if matches!(g, Storage | About) {
                list = list.child(div().h(1.0).w_full().bg(th.ink(0.08)).margin(10.0, 0.0, 10.0, 0.0));
            }
            let item = col()
                .id(iid)
                .focusable()
                .role(Role::Button)
                .label(g.title())
                .value(sum.clone())
                .cursor(Cursor::Pointer)
                .w_full()
                .pad(9.0, 0.0, 9.0, 16.0)
                .child(text(
                    g.title(),
                    TextStyle::albert(15.0, 600)
                        .color(th.ink(if hot { 1.0 } else { 0.55 }))
                        .lines(1),
                ))
                .child(text(sum, TextStyle::albert(12.5, 400).color(th.ink(0.38)).lines(1)).margin(2.0, 0.0, 0.0, 0.0))
                .child_if(picked, || {
                    div().absolute().left(0.0).top(12.0).bottom(12.0).w(2.0).bg(th.ink(1.0))
                });
            list = list.child(item);
        }

        let h1 = text("Settings", TextStyle::manrope(46.0, 800).color(th.ink(1.0)));
        let g = self.group;
        // the skin cards are pictures, so they take the room the text groups leave
        let widest = if g == Skins { 1200.0 } else { 640.0 };
        let mut body = col().grow(1.0).min_w(0.0).max_w(widest);
        let show_group = split || self.opened;
        if show_group {
            if !split {
                let back = id("settings-back");
                if ui.clicked(back) {
                    self.opened = false;
                }
                body = body.child(
                    row()
                        .id(back)
                        .role(Role::Button)
                        .label("Back")
                        .cursor(Cursor::Pointer)
                        .gap(8.0)
                        .align_center()
                        .margin(0.0, 0.0, 14.0, 0.0)
                        .child(text("←", TextStyle::albert(18.0, 600).color(th.accent)))
                        .child(text("Back", TextStyle::albert(15.0, 600).color(th.accent))),
                );
            }
            let in_lossless = g == Sound && self.sound.lossless_open();
            body = body.child_if(!in_lossless, || {
                text(g.title(), TextStyle::manrope(28.0, 700).color(th.ink(1.0))).margin(0.0, 0.0, 14.0, 0.0)
            });
            let view = match g {
                Sound => sound::view(ui, cx, self),
                Look => look::view(ui, cx, self),
                Skins => skins::view(ui, cx, self),
                Music => small_groups::music_view(ui, cx, self),
                Lyrics => small_groups::lyrics_view(ui, cx, self),
                Discord => small_groups::discord_view(ui, cx, self),
                Storage => storage::view(ui, cx, self),
                Sync => sync::view(ui, cx, self),
                History => history::view(ui, cx, self),
                About => about::view(ui, cx, self),
                Changes => change_log::view(ui, cx, self),
            };
            body = body.child(view);
        }

        let mut page = col().pad(0.0, 0.0, 110.0, 0.0).child(h1.margin(0.0, 0.0, 24.0, 0.0));
        if split {
            page = page.child(row().gap(64.0).align_start().child(list.sticky_top(0.0)).child(body));
        } else if show_group {
            page = page.child(body);
        } else {
            page = page.child(list);
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    fn facts() -> SummaryFacts {
        SummaryFacts {
            lossless_on: true,
            fade: 5,
            eq_on: true,
            eq_preset: Some("Normal".into()),
            accent: "EMBER".into(),
            hide_non_music: true,
            lyrics_off: ["lrc.red", "Deezer"].map(String::from).into(),
            bot: None,
            storage_total: Some(4_080_218_931),
            sync: "No phone paired".into(),
            version: "2.4.0".into(),
            checked: "Checked 17 Dec, 09:12".into(),
        }
    }

    #[test]
    fn remembered_group() {
        assert_eq!(SettingsGroup::from_key(Some("Storage")), SettingsGroup::Storage);
        assert_eq!(SettingsGroup::from_key(Some("x")), SettingsGroup::Sound);
        assert_eq!(SettingsGroup::from_key(None), SettingsGroup::Sound);
        for g in ALL {
            assert_eq!(SettingsGroup::from_key(Some(g.key())), g);
        }
    }

    #[test]
    fn titles() {
        assert_eq!(SettingsGroup::Sound.title(), "Sound & playback");
        assert_eq!(SettingsGroup::Changes.title(), "Change log");
        assert_eq!(SettingsGroup::Music.title(), "Music on this computer");
    }

    #[test]
    fn summaries() {
        let f = facts();
        assert_eq!(summary(Sound, &f), "Lossless on, Crossfade 5 s, Equalizer: Normal");
        assert_eq!(summary(Look, &f), "Ember orange accent");
        assert_eq!(summary(Skins, &f), "Mini player looks");
        assert_eq!(summary(Music, &f), "Hiding clips and voice notes");
        assert_eq!(summary(Lyrics, &f), "9 of 11 sources on");
        assert_eq!(summary(Discord, &f), "Music bot: Off");
        assert_eq!(summary(Storage, &f), "3.8 GB used by Spotifry");
        assert_eq!(summary(Sync, &f), "No phone paired");
        assert_eq!(summary(History, &f), "Searches and listening history");
        assert_eq!(summary(About, &f), "Version 2.4.0 · checked 17 Dec, 09:12");
        assert_eq!(summary(Changes, &f), "What's new in each version");
    }

    #[test]
    fn sound_summary_variants() {
        let mut f = facts();
        f.lossless_on = false;
        f.fade = 0;
        f.eq_on = false;
        assert_eq!(summary(Sound, &f), "Crossfade off, Equalizer: Off");
        f.eq_on = true;
        f.eq_preset = None;
        assert_eq!(summary(Sound, &f), "Crossfade off, Equalizer: Custom");
        f.eq_preset = Some("AutoEq: HD 600".into());
        assert_eq!(summary(Sound, &f), "Crossfade off, Equalizer: HD 600");
    }

    #[test]
    fn other_summaries() {
        let mut f = facts();
        f.hide_non_music = false;
        f.storage_total = None;
        f.bot = Some("Online".into());
        assert_eq!(summary(Music, &f), "Showing all audio");
        assert_eq!(summary(Storage, &f), "Counting…");
        assert_eq!(summary(Discord, &f), "Music bot: Online");
    }

    #[test]
    fn page_builds_and_remembers() {
        testkit::with_fake_cx(|cx| {
            let mut p = SettingsPage::new(cx);
            let mut ui = engine::testing::ui_only();
            let _ = p.view(&mut ui, cx);
            p.pick(cx, Storage);
            assert_eq!(cx.settings.settings_group().as_deref(), Some("Storage"));
            assert_eq!(SettingsPage::new(cx).group, Storage);
        });
    }
}
