//! Tray on Linux: a StatusNotifierItem served by ksni.

use crate::tray::{menu_labels, tray_icon_rgba};
use crate::{DesktopEvent, EventTx, MediaCommand, Wake};
use ksni::TrayMethods;

const WATCHER: &str = "org.kde.StatusNotifierWatcher";

/// True when something on the session bus is watching for tray icons. Don't call from a current-thread runtime's own thread.
pub fn tray_supported(rt: &tokio::runtime::Handle) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    rt.spawn(async move {
        let has = async {
            let conn = zbus::Connection::session().await.ok()?;
            let name = zbus::names::BusName::try_from(WATCHER).ok()?;
            zbus::fdo::DBusProxy::new(&conn)
                .await
                .ok()?
                .name_has_owner(name)
                .await
                .ok()
        };
        let _ = tx.send(has.await.unwrap_or(false));
    });
    rx.recv().unwrap_or(false)
}

struct Model {
    wants_play: bool,
    events: EventTx,
    wake: Wake,
}

impl Model {
    fn send(&self, e: DesktopEvent) {
        let _ = self.events.send(e);
        (self.wake)();
    }
}

impl ksni::Tray for Model {
    fn id(&self) -> String {
        "spotifry".into()
    }
    fn title(&self) -> String {
        "Spotifry".into()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Spotifry".into(),
            ..Default::default()
        }
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [16, 22, 24, 32, 48, 64]
            .into_iter()
            .map(|size| {
                // RGBA to ARGB, which is also the big-endian byte order of an ARGB32 value
                let data = tray_icon_rgba(size)
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| [p[3], p[0], p[1], p[2]])
                    .collect();
                ksni::Icon {
                    width: size as i32,
                    height: size as i32,
                    data,
                }
            })
            .collect()
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(DesktopEvent::Raise { activation_token: None });
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{MenuItem, StandardItem};
        let [open, play, next, quit] = menu_labels(self.wants_play);
        let item = |label: &str, e: DesktopEvent| {
            StandardItem {
                label: label.into(),
                activate: Box::new(move |t: &mut Model| t.send(e.clone())),
                ..Default::default()
            }
            .into()
        };
        vec![
            item(open, DesktopEvent::Raise { activation_token: None }),
            item(play, DesktopEvent::Player(MediaCommand::Toggle)),
            item(next, DesktopEvent::Player(MediaCommand::Next)),
            MenuItem::Separator,
            item(quit, DesktopEvent::Quit),
        ]
    }
}

pub struct Tray {
    rt: tokio::runtime::Handle,
    handle: ksni::Handle<Model>,
}

impl Tray {
    /// None when the icon could not be put on the bus. Don't call from a current-thread runtime's own thread.
    pub fn start(rt: &tokio::runtime::Handle, events: EventTx, wake: Wake) -> Option<Self> {
        let model = Model {
            wants_play: false,
            events,
            wake,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        rt.spawn(async move {
            let _ = tx.send(model.spawn().await);
        });
        let handle = rx.recv().ok()?.ok()?;
        Some(Tray { rt: rt.clone(), handle })
    }

    /// Switches the menu word between "Pause" and "Play".
    pub fn set_playing(&self, wants_play: bool) {
        let h = self.handle.clone();
        self.rt.spawn(async move {
            h.update(|m| m.wants_play = wants_play).await;
        });
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        drop(self.handle.shutdown());
    }
}
