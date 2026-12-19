//! Tray on Windows and macOS: tray-icon, created on the calling (winit) thread.

use crate::tray::{menu_labels, tray_icon_rgba};
use crate::{DesktopEvent, EventTx, MediaCommand, Wake};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub fn tray_supported(_rt: &tokio::runtime::Handle) -> bool {
    true
}

pub struct Tray {
    _icon: TrayIcon,
    play: MenuItem,
}

impl Tray {
    /// Call on the thread that runs the event loop. None when the system refuses the icon.
    pub fn start(_rt: &tokio::runtime::Handle, events: EventTx, wake: Wake) -> Option<Self> {
        let [open, play, next, quit] = menu_labels(false);
        let (open, play, next, quit) = (
            MenuItem::new(open, true, None),
            MenuItem::new(play, true, None),
            MenuItem::new(next, true, None),
            MenuItem::new(quit, true, None),
        );
        let menu = Menu::new();
        menu.append_items(&[&open, &play, &next, &PredefinedMenuItem::separator(), &quit])
            .ok()?;
        let icon = Icon::from_rgba(tray_icon_rgba(32), 32, 32).ok()?;
        let builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Spotifry")
            .with_icon(icon);
        // Windows: left click opens the app, right click shows the menu. macOS: a click shows the menu.
        #[cfg(windows)]
        let builder = builder.with_menu_on_left_click(false);
        let tray = builder.build().ok()?;

        let ids = (
            open.id().clone(),
            play.id().clone(),
            next.id().clone(),
            quit.id().clone(),
        );
        let tx = (events.clone(), wake.clone());
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            let event = match e.id() {
                id if *id == ids.0 => DesktopEvent::Raise { activation_token: None },
                id if *id == ids.1 => DesktopEvent::Player(MediaCommand::Toggle),
                id if *id == ids.2 => DesktopEvent::Player(MediaCommand::Next),
                id if *id == ids.3 => DesktopEvent::Quit,
                _ => return,
            };
            let _ = tx.0.send(event);
            (tx.1)();
        })));
        #[cfg(windows)]
        tray_icon::TrayIconEvent::set_event_handler(Some(move |e: tray_icon::TrayIconEvent| {
            use tray_icon::{MouseButton, MouseButtonState};
            if let tray_icon::TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                let _ = events.send(DesktopEvent::Raise { activation_token: None });
                wake();
            }
        }));
        #[cfg(not(windows))]
        let _ = (events, wake);
        Some(Tray { _icon: tray, play })
    }

    /// Switches the menu word between "Pause" and "Play".
    pub fn set_playing(&self, wants_play: bool) {
        self.play.set_text(menu_labels(wants_play)[1]);
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        MenuEvent::set_event_handler(None);
        #[cfg(windows)]
        tray_icon::TrayIconEvent::set_event_handler(None::<fn(tray_icon::TrayIconEvent)>);
        // the TrayIcon field removes the icon when dropped
    }
}
