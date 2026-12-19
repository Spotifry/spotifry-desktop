use super::{Activity, Ipc};
use crate::{NowPlaying, links};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

fn clock_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Dropping the connection makes Discord remove the card, so closing or exiting clears it.
pub fn spawn_presence(
    rt: &tokio::runtime::Handle,
    now: watch::Receiver<NowPlaying>,
    enabled: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    rt.spawn_blocking(move || {
        let mut ipc: Option<Ipc> = None;
        let mut shown: Option<Activity> = None;
        // Stop once the app drops its senders.
        while now.has_changed().is_ok() && enabled.has_changed().is_ok() {
            let want = if *enabled.borrow() {
                Activity::of(&now.borrow(), clock_ms())
            } else {
                None
            };
            match &want {
                None => {
                    ipc = None;
                    shown = None;
                }
                Some(w) if !w.same_as(shown.as_ref()) => {
                    if ipc.is_none() {
                        ipc = Ipc::connect(links::DISCORD_APP_ID, None);
                    }
                    let ok = ipc.as_mut().is_some_and(|i| i.show(Some(w)).is_ok());
                    if ok {
                        shown = want;
                    } else {
                        ipc = None;
                        shown = None;
                    }
                }
                Some(_) => {}
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    })
}
