//! Settings group Storage & backup: what takes the space, the replay limit, backup.

use super::SettingsPage;
use crate::AppCx;
use crate::pages::BackupFlow;
use crate::pages::accent::AccentChoice;
use crate::pages::kit::{ItemOpts, Job, action, item, section, seg_row, short_path};
use engine::{Color, El, TextStyle, Ui, col, div, id, row, text};
use std::path::PathBuf;
use store::StorageUse;

pub const CACHE_MB: [i32; 5] = [512, 1024, 2048, 5120, 0];

const INK2: Color = Color::hex(0xF2F3F5); // the page's ink; the dot below it is drawn at 45%

pub fn cache_label(mb: i32) -> String {
    match mb {
        0 => "∞".into(),
        m if m >= 1024 => format!("{} GB", m / 1024),
        m => format!("{m} MB"),
    }
}

pub fn replay_line(mb: i32) -> String {
    if mb == 0 {
        "No limit".into()
    } else {
        format!("limit {}", cache_label(mb))
    }
}

pub fn saved_line(n: u32, folder: &str) -> String {
    format!("{n} song{} · {folder}", if n == 1 { "" } else { "s" })
}

/// Songs, replay, covers, database.
pub fn meter_colours(cur: AccentChoice) -> [Color; 4] {
    let mut rest = [
        AccentChoice::Blue,
        AccentChoice::Golden,
        AccentChoice::Chili,
        AccentChoice::Ember,
    ]
    .into_iter()
    .filter(|c| *c != cur);
    let (a, b) = (rest.next().unwrap(), rest.next().unwrap());
    [cur.color(), a.color(), b.color(), INK2]
}

#[derive(Default)]
pub struct StorageState {
    usage: Option<StorageUse>,
    job: Option<Job<StorageUse>>,
    started: bool,
    clearing: bool,
    // rows borrow their words from the page
    words: Vec<String>,
}

fn measure_job(cx: &AppCx, clear: bool) -> Job<StorageUse> {
    let (root, replay) = (cx.store.paths.root.clone(), cx.store.paths.replay_dir());
    let store = cx.replay.clone();
    Job::spawn(cx, async move {
        tokio::task::spawn_blocking(move || {
            if clear {
                store.clear();
            }
            store::measure_storage(&root, &replay)
        })
        .await
        .unwrap_or_default()
    })
}

fn dot_size<'a>(ink: Color, dot: Color, size: Option<u64>) -> El<'a> {
    row()
        .gap(12.0)
        .align_center()
        .child(div().w(9.0).h(9.0).radius(4.5).bg(dot))
        .child(
            text(
                size.map_or("…".into(), store::size_text),
                TextStyle::albert(15.0, 700).color(ink).lines(1),
            )
            .min_w(64.0)
            .align_end(),
        )
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx, page: &'a mut SettingsPage) -> El<'a> {
    let th = *ui.theme();
    let mut remeasure = false;
    {
        let st = &mut page.storage;
        if !st.started {
            st.started = true;
            st.job = Some(measure_job(cx, false));
        }
        if let Some(u) = st.job.as_mut().and_then(Job::take) {
            st.usage = Some(u);
            st.job = None;
            if std::mem::take(&mut st.clearing) {
                remeasure = true;
            }
        }
    }
    if remeasure {
        page.remeasure(cx);
    }
    let StorageState {
        usage,
        job,
        started,
        clearing,
        words,
    } = &mut page.storage;
    let u = *usage;
    let cur = AccentChoice::of(cx.settings.accent().0);
    let cols = meter_colours(cur);
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mb = cx.settings.cache_mb();
    let sizes = u.map(|u| [u.songs, u.replay, u.covers, u.database]);

    *words = vec![
        saved_line(
            cx.db.saved_count().unwrap_or(0),
            &short_path(&cx.store.paths.songs_dir(), &home),
        ),
        replay_line(mb),
        u.map_or("Counting…".into(), |u| store::size_text(u.replay)),
    ];
    words.extend(CACHE_MB.map(cache_label));
    let [saved, limit, replay_size, label_refs @ ..] = &words[..] else {
        unreachable!()
    };

    let mut meter = row()
        .gap(2.0)
        .h(8.0)
        .w_full()
        .radius(4.0)
        .clip()
        .bg(th.ink(0.08))
        .margin(18.0, 0.0, 0.0, 0.0);
    if let Some(s) = sizes {
        let total = s.iter().sum::<u64>().max(1) as f32;
        for (n, c) in s.into_iter().zip(cols) {
            if n > 0 {
                meter = meter.child(div().h_full().w_pct(n as f32 / total).bg(c));
            }
        }
    }
    let big = col()
        .margin(22.0, 0.0, 0.0, 0.0)
        .child(text(
            u.map_or("…".into(), |u| store::size_text(u.total())),
            TextStyle::manrope(44.0, 700).color(th.ink(1.0)),
        ))
        .child(text(
            "used by Spotifry",
            TextStyle::albert(14.0, 400).color(th.ink(0.55)),
        ))
        .child(meter);

    let key = |ui: &mut Ui, n: &'static str, i: usize, sub: Option<&'a str>| {
        let dot = if i == 3 { th.ink(0.45) } else { cols[i] };
        item(
            ui,
            id(n),
            n,
            sub,
            ItemOpts::default(),
            Some(dot_size(th.ink(1.0), dot, sizes.map(|s| s[i]))),
        )
        .0
    };
    let space = section(
        Some("What takes the space"),
        vec![
            key(ui, "Saved songs", 0, Some(saved)),
            key(ui, "Played songs kept for replay", 1, Some(limit)),
            key(ui, "Covers", 2, Some("of the saved songs")),
            key(ui, "Database", 3, Some("playlists, history, settings")),
        ],
    );

    let label_refs: Vec<&str> = label_refs.iter().map(String::as_str).collect();
    let at = CACHE_MB.iter().position(|m| *m == mb).unwrap_or(0);
    let (limit_row, picked) = seg_row(
        ui,
        id("storage.limit"),
        "Limit",
        Some("Most space for played songs. ∞ keeps them all."),
        &label_refs,
        Some(at),
    );
    if let Some(i) = picked {
        cx.settings.set_cache_mb(CACHE_MB[i]);
    }
    let (clear_row, clear) = item(
        ui,
        id("storage.clear"),
        "Clear played songs kept for replay",
        Some(replay_size),
        ItemOpts {
            clickable: true,
            ..Default::default()
        },
        Some(action("Clear", false)),
    );
    if clear && !*clearing {
        *clearing = true;
        *started = true;
        *job = Some(measure_job(cx, true));
    }
    let replay = section(Some("Replay storage"), vec![limit_row, clear_row]);

    let (save_row, save) = item(
        ui,
        id("storage.save"),
        "Save backup",
        Some("Playlists, history, trims and settings in one file."),
        ItemOpts {
            clickable: true,
            ..Default::default()
        },
        Some(action("Save", false)),
    );
    let (restore_row, restore) = item(
        ui,
        id("storage.restore"),
        "Restore backup",
        Some("Brings a backup into this computer. A backup from the phone works too."),
        ItemOpts {
            clickable: true,
            ..Default::default()
        },
        Some(action("Restore", false)),
    );
    // the dialog lives in the overlays, so it outlasts this page
    if save || restore {
        let mut flow = BackupFlow::default();
        if save {
            flow.save(cx);
        } else {
            flow.choose(cx);
        }
        cx.overlays.open(Box::new(flow));
    }
    col()
        .child(big)
        .child(space)
        .child(replay)
        .child(section(Some("Backup"), vec![save_row, restore_row]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(v: u32) -> Color {
        Color::hex(v)
    }

    #[test]
    fn cache_labels() {
        assert_eq!(CACHE_MB.map(cache_label), ["512 MB", "1 GB", "2 GB", "5 GB", "∞"]);
        assert_eq!(replay_line(2048), "limit 2 GB");
        assert_eq!(replay_line(0), "No limit");
    }

    #[test]
    fn meter_colours_follow_accent() {
        assert_eq!(
            meter_colours(AccentChoice::Ember),
            [hex(0xFF8A3D), hex(0x5B95FF), hex(0xF5B03D), INK2]
        );
        assert_eq!(
            meter_colours(AccentChoice::Blue),
            [hex(0x5B95FF), hex(0xF5B03D), hex(0xFF6A55), INK2]
        );
    }

    #[test]
    fn saved_lines() {
        assert_eq!(saved_line(214, "~/Music/Spotifry"), "214 songs · ~/Music/Spotifry");
        assert_eq!(saved_line(1, "~/M"), "1 song · ~/M");
    }

    #[test]
    fn view_builds() {
        crate::testkit::with_fake_cx(|cx| {
            let mut p = SettingsPage::new(cx);
            let mut ui = engine::testing::ui_only();
            let _ = view(&mut ui, cx, &mut p);
        });
    }
}
