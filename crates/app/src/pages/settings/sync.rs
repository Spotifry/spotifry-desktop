//! Settings group Sync: pairing a phone, and the phones that are paired.

mod pairing;
mod qr;
mod question;
#[cfg(test)]
mod tests;

pub(crate) use question::RemovalQuestion;

use super::SettingsPage;
use crate::pages::dialogs::ConfirmDialog;
use crate::pages::kit::{ItemOpts, action, item, section};
use crate::{AppCx, SyncCmd, SyncStatus, SyncView};
use engine::{El, TextStyle, Ui, col, id, sub, text};

const NAME_MAX: usize = 24;
const PORT_TAKEN: &str = "Another app is using port 47821. Close that app, then try again. If you don't know which app \
                          it is, restart the computer.";

#[derive(Default)]
pub struct SyncState {
    // rows borrow their words from the page
    phones: Vec<(String, String)>,
    trouble: String,
}

/// A phone's name as it is shown: it comes from outside, so it is cleaned and cut.
fn phone_name(raw: &str) -> String {
    let whole = store::clean_name(raw, usize::MAX);
    let mut name = store::clean_name(raw, NAME_MAX);
    if name.is_empty() {
        return "Unnamed phone".into();
    }
    if name.len() < whole.len() {
        name.push('…');
    }
    // the ellipsis is not ascii
    if name.trim_end_matches('…').is_ascii() {
        name
    } else {
        // keeps a right-to-left name from turning the sentence around it
        format!("\u{200E}\u{2068}{name}\u{2069}")
    }
}

/// "23 Dec, 14:32"
fn when(ms: i64) -> Option<String> {
    let at = jiff::Timestamp::from_millisecond(ms).ok()?;
    let here = at.to_zoned(jiff::tz::TimeZone::system());
    Some(here.strftime("%-d %b, %H:%M").to_string())
}

/// Ends with a full stop, so another sentence can follow.
fn sentence(text: &str) -> String {
    format!("{}.", text.trim_end_matches('.'))
}

/// The second line in the list of groups.
pub fn summary(v: &SyncView) -> String {
    let who = match &v.phones[..] {
        [] => return "No phone paired".into(),
        [(_, name, _)] => phone_name(name),
        all => format!("{} phones", all.len()),
    };
    let last = v.phones.iter().filter_map(|(.., at)| *at).max();
    let how = match &v.status {
        _ if v.asking.is_some() => "waiting for your answer".into(),
        SyncStatus::PortTaken => "can't sync".into(),
        SyncStatus::Failed(_) => "sync problem".into(),
        SyncStatus::Syncing => "syncing".into(),
        SyncStatus::Off | SyncStatus::Listening => last
            .and_then(when)
            .map_or("not synced yet".into(), |at| format!("synced {at}")),
    };
    format!("{who} · {how}")
}

fn phone_line(v: &SyncView, last: Option<i64>) -> String {
    // with several phones it isn't known which one syncs
    if v.status == SyncStatus::Syncing && v.phones.len() == 1 {
        return "Syncing…".into();
    }
    last.and_then(when)
        .map_or("Not synced yet".into(), |at| format!("Last synced {at}"))
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx, page: &'a mut SettingsPage) -> El<'a> {
    let clickable = ItemOpts {
        clickable: true,
        ..Default::default()
    };
    let v = &cx.state.data.sync;
    let words = &mut page.sync;
    words.phones = (v.phones.iter())
        .map(|(_, name, last)| (phone_name(name), phone_line(v, *last)))
        .collect();
    let mut rows = vec![];
    match &v.status {
        SyncStatus::PortTaken if !v.phones.is_empty() => {
            let bad = ItemOpts {
                danger: true,
                ..clickable
            };
            let (row, retry) = item(
                ui,
                id("sync.retry"),
                "Sync can't start",
                Some(PORT_TAKEN),
                bad,
                Some(action("Try again", false)),
            );
            if retry {
                cx.sync.send(SyncCmd::Retry);
            }
            rows.push(row.label("Try again").value(PORT_TAKEN));
        }
        SyncStatus::Failed(why) if !v.phones.is_empty() => {
            words.trouble = format!(
                "{} If it keeps happening, restart Spotifry on this computer and on your phone.",
                sentence(why)
            );
            let bad = ItemOpts {
                danger: true,
                ..Default::default()
            };
            rows.push(item(ui, id("sync.trouble"), "Sync problem", Some(&words.trouble), bad, None).0);
        }
        _ => {}
    }
    for (i, ((phone, ..), (name, line))) in v.phones.iter().zip(&words.phones).enumerate() {
        let row_id = sub(id("sync.phone"), i as u64);
        let (row, unpair) = item(ui, row_id, name, Some(line), clickable, Some(action("Unpair", true)));
        if unpair {
            let phone = *phone;
            cx.overlays.open(Box::new(ConfirmDialog::new(
                &format!("Unpair {name}?"),
                "Syncing stops. Everything already on your phone and this computer stays. To sync again, pair the phone \
                 again.",
                "Unpair",
                move |cx| cx.sync.send(SyncCmd::Unpair(phone)),
            )));
        }
        rows.push(row.label(format!("Unpair {name}")).value(line));
    }
    let (title, line) = if v.phones.is_empty() {
        (
            "Sync with your phone",
            "Keeps playlists, notes and listening history the same on both, over your Wi-Fi.",
        )
    } else {
        ("Pair another phone", "It syncs with this computer too.")
    };
    let (row, pair) = item(
        ui,
        id("sync.pair"),
        title,
        Some(line),
        clickable,
        Some(action("Pair a phone", false)),
    );
    if pair {
        pairing::open(cx);
    }
    rows.push(row.label("Pair a phone").value(format!("{title}. {line}")));
    let foot = (!v.phones.is_empty()).then(|| {
        text(
            "Your phone starts each sync by itself. Keep Spotifry open on both, on the same Wi-Fi.",
            TextStyle::albert(12.5, 400).color(ui.theme().ink(0.52)),
        )
        .margin(14.0, 0.0, 0.0, 0.0)
    });
    col().child(section(None, rows)).child_opt(foot)
}
