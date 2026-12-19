//! macOS only: Dock click.

use crate::{DesktopEvent, EventTx, Wake};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::NSApplicationDidBecomeActiveNotification;
use objc2_foundation::{NSNotificationCenter, NSObjectProtocol};
use std::ptr::NonNull;

/// Keeps the Dock watch alive; dropping it stops it.
pub struct Reopen(Retained<ProtocolObject<dyn NSObjectProtocol>>);

impl Drop for Reopen {
    fn drop(&mut self) {
        let center = NSNotificationCenter::defaultCenter();
        unsafe { center.removeObserver(self.0.as_ref()) };
    }
}

/// A Dock click activates the app (winit 0.30 does not report reopen), so each activation sends `Raise`.
pub fn on_reopen(events: EventTx, wake: Wake) -> Reopen {
    let block = RcBlock::new(move |_: NonNull<objc2_foundation::NSNotification>| {
        let _ = events.send(DesktopEvent::Raise { activation_token: None });
        wake();
    });
    let center = NSNotificationCenter::defaultCenter();
    let token = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSApplicationDidBecomeActiveNotification),
            None,
            None,
            &block,
        )
    };
    Reopen(token)
}
