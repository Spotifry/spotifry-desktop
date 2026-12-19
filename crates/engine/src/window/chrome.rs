// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// the window's frame: its look on each system, resize edges, the drag strip's double-click, and the macos toolbar

use super::WindowOptions;
use std::time::{Duration, Instant};
use winit::dpi::LogicalSize;
use winit::window::{CursorIcon, ResizeDirection, Window, WindowAttributes};

// how close to the window's edge the pointer has to be to resize a window that has no frame of its own
const RESIZE_EDGE: f32 = 6.0;

// two presses on the drag strip this close together in time and space maximise the window
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const DOUBLE_SLOP: f32 = 6.0;

const BAR_HEIGHT: f32 = 52.0;
// room the macos traffic lights take at the left of the bar
const MAC_TRAFFIC_LIGHTS: f32 = 78.0;

// what the app has to leave room for or draw itself at the top of the window
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chrome {
    pub own_controls: bool,
    pub left_inset: f32,
    pub bar_height: f32,
}

impl Chrome {
    pub(crate) fn for_os(mac: bool, fullscreen: bool) -> Self {
        Self {
            own_controls: !mac,
            left_inset: if mac && !fullscreen { MAC_TRAFFIC_LIGHTS } else { 0.0 },
            bar_height: BAR_HEIGHT,
        }
    }
}

// the resize edge under (x, y) in a w x h window, in logical pixels
pub(crate) fn edge_at(x: f32, y: f32, w: f32, h: f32) -> Option<ResizeDirection> {
    let (left, right, top, bottom) = (
        x < RESIZE_EDGE,
        x > w - RESIZE_EDGE,
        y < RESIZE_EDGE,
        y > h - RESIZE_EDGE,
    );
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(ResizeDirection::NorthWest),
        (_, true, true, _) => Some(ResizeDirection::NorthEast),
        (true, _, _, true) => Some(ResizeDirection::SouthWest),
        (_, true, _, true) => Some(ResizeDirection::SouthEast),
        (true, ..) => Some(ResizeDirection::West),
        (_, true, ..) => Some(ResizeDirection::East),
        (_, _, true, _) => Some(ResizeDirection::North),
        (.., true) => Some(ResizeDirection::South),
        _ => None,
    }
}

pub(crate) fn edge_cursor(edge: Option<ResizeDirection>) -> CursorIcon {
    match edge {
        Some(ResizeDirection::West | ResizeDirection::East) => CursorIcon::EwResize,
        Some(ResizeDirection::North | ResizeDirection::South) => CursorIcon::NsResize,
        Some(ResizeDirection::NorthWest | ResizeDirection::SouthEast) => CursorIcon::NwseResize,
        Some(ResizeDirection::NorthEast | ResizeDirection::SouthWest) => CursorIcon::NeswResize,
        None => CursorIcon::Default,
    }
}

// whether a press at pos, now, is the second half of a double-click after the press prev
pub(crate) fn is_double(prev: Option<(Instant, (f32, f32))>, now: Instant, pos: (f32, f32)) -> bool {
    prev.is_some_and(|(at, p)| {
        now.saturating_duration_since(at) < DOUBLE_CLICK && (pos.0 - p.0).hypot(pos.1 - p.1) < DOUBLE_SLOP
    })
}

// the window's look on each system, the same for the first window and one rebuilt after wayland dropped it
pub(crate) fn attributes(o: &WindowOptions) -> WindowAttributes {
    let attrs = Window::default_attributes()
        .with_title(o.title.clone())
        .with_inner_size(LogicalSize::new(o.size.0, o.size.1))
        .with_min_inner_size(LogicalSize::new(o.min_size.0, o.min_size.1));
    // the mac keeps its own traffic lights, sitting on top of our content
    #[cfg(target_os = "macos")]
    let attrs = {
        use winit::platform::macos::WindowAttributesExtMacOS;
        attrs
            .with_titlebar_transparent(true)
            .with_title_hidden(true)
            .with_fullsize_content_view(true)
    };
    // windows and linux draw their own window buttons, so the system's title bar goes
    #[cfg(not(target_os = "macos"))]
    let attrs = {
        let icon = o
            .icon
            .as_ref()
            .and_then(|(w, h, rgba)| winit::window::Icon::from_rgba(rgba.clone(), *w, *h).ok());
        attrs.with_decorations(false).with_window_icon(icon)
    };
    // wayland's app id and x11's window class, so the desktop matches the window to its .desktop file
    #[cfg(target_os = "linux")]
    let attrs = {
        use winit::platform::wayland::WindowAttributesExtWayland;
        attrs.with_name(o.app_id.clone(), o.app_id.clone())
    };
    #[cfg(target_os = "windows")]
    let attrs = {
        use winit::platform::windows::WindowAttributesExtWindows;
        attrs.with_undecorated_shadow(true)
    };
    attrs
}

// wayland has an xdg toplevel behind every window, x11 never does
#[cfg(target_os = "linux")]
pub(crate) fn is_wayland(window: &Window) -> bool {
    use winit::platform::wayland::WindowExtWayland;
    window.xdg_toplevel().is_some()
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn is_wayland(_window: &Window) -> bool {
    false
}

// an empty unified toolbar so the traffic lights sit centred in the 52 px bar; it steps aside in full screen
#[cfg(target_os = "macos")]
pub(crate) fn style_macos_window(window: &Window) {
    use objc2_app_kit::{NSView, NSWindowDidExitFullScreenNotification, NSWindowWillEnterFullScreenNotification};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let view: &NSView = unsafe { &*(appkit.ns_view.as_ptr() as *const NSView) };
    let Some(ns_window) = view.window() else { return };
    set_toolbar(&ns_window, true);
    // in full screen the empty toolbar drops down with the menu bar as a blank grey strip, so it goes there
    unsafe {
        on_fullscreen_change(&ns_window, NSWindowWillEnterFullScreenNotification, false);
        on_fullscreen_change(&ns_window, NSWindowDidExitFullScreenNotification, true);
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn style_macos_window(_window: &Window) {}

#[cfg(target_os = "macos")]
fn set_toolbar(ns_window: &objc2_app_kit::NSWindow, on: bool) {
    use objc2::MainThreadOnly;
    use objc2_app_kit::{NSToolbar, NSWindowToolbarStyle};

    if !on {
        ns_window.setToolbar(None);
        return;
    }
    let Some(mtm) = objc2::MainThreadMarker::new() else {
        return;
    };
    let toolbar = NSToolbar::initWithIdentifier(NSToolbar::alloc(mtm), objc2_foundation::ns_string!("app-toolbar"));
    ns_window.setToolbar(Some(&toolbar));
    ns_window.setToolbarStyle(NSWindowToolbarStyle::Unified);
}

// turns the toolbar on or off whenever this window posts the given full screen notification
#[cfg(target_os = "macos")]
unsafe fn on_fullscreen_change(
    ns_window: &objc2_app_kit::NSWindow,
    name: &objc2_foundation::NSNotificationName,
    toolbar: bool,
) {
    use objc2_app_kit::NSWindow;
    use objc2_foundation::{NSNotification, NSNotificationCenter};

    let block = block2::RcBlock::new(move |note: std::ptr::NonNull<NSNotification>| {
        let Some(window) = unsafe { note.as_ref() }
            .object()
            .and_then(|o| o.downcast::<NSWindow>().ok())
        else {
            return;
        };
        set_toolbar(&window, toolbar);
    });
    let token = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(name),
            Some(ns_window),
            None,
            &block,
        )
    };
    // the window lives as long as the app, so the observer is kept for good
    std::mem::forget(token);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_map_to_directions() {
        assert_eq!(edge_at(2.0, 2.0, 1000.0, 700.0), Some(ResizeDirection::NorthWest));
        assert_eq!(edge_at(998.0, 350.0, 1000.0, 700.0), Some(ResizeDirection::East));
        assert_eq!(edge_at(500.0, 698.0, 1000.0, 700.0), Some(ResizeDirection::South));
        assert_eq!(edge_at(500.0, 350.0, 1000.0, 700.0), None);
    }

    #[test]
    fn double_click_needs_400ms_and_6px() {
        let t = Instant::now();
        let prev = Some((t, (100.0, 20.0)));
        assert!(is_double(prev, t + Duration::from_millis(300), (103.0, 22.0)));
        assert!(!is_double(prev, t + Duration::from_millis(400), (100.0, 20.0)));
        assert!(!is_double(prev, t + Duration::from_millis(100), (106.0, 20.0)));
        assert!(!is_double(None, t, (100.0, 20.0)));
    }

    #[test]
    fn mac_chrome_insets_for_traffic_lights() {
        let mac = Chrome::for_os(true, false);
        assert_eq!((mac.own_controls, mac.left_inset, mac.bar_height), (false, 78.0, 52.0));
        assert_eq!(Chrome::for_os(true, true).left_inset, 0.0);
        let other = Chrome::for_os(false, false);
        assert_eq!(
            (other.own_controls, other.left_inset, other.bar_height),
            (true, 0.0, 52.0)
        );
    }
}
