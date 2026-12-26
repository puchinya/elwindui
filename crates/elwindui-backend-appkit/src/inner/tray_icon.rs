//! `NSStatusBar` / `NSStatusItem` implementation behind `elwindui::ui::TrayIcon`.

use crate::ffi::mtm;
use crate::inner::menu::icon_source_to_nsimage_sized;
use crate::inner::popup::AppKitPopupHost;
use elwindui_core::base::Rect;
use elwindui_core::graphics::IconSource;
use elwindui_core::ui::TrayIconExt;
use elwindui_core::ui::native::{TrayClickEvent, TrayClickKind};
use elwindui_core::ui::popup::{PopupAnchor, PopupHost};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSEventMask, NSEventModifierFlags, NSEventType, NSMenu, NSScreen, NSStatusBar,
    NSStatusBarButton, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSString};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const TRAY_ICON_POINT_SIZE: f64 = 18.0;
const TRAY_ICON_PIXEL_SIZE: usize = 36;

struct TrayButtonTargetIvars {
    click_cb: Rc<RefCell<Option<Box<dyn Fn(TrayClickEvent)>>>>,
}

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TrayButtonTargetIvars]
    struct TrayButtonTarget;

    unsafe impl NSObjectProtocol for TrayButtonTarget {}

    impl TrayButtonTarget {
        #[unsafe(method(perform:))]
        fn perform(&self, sender: &AnyObject) {
            let _in_flight: Retained<Self> = self.retain();
            let mtm = mtm();
            let app = NSApplication::sharedApplication(mtm);
            let kind = match app.currentEvent() {
                Some(event) => {
                    let event_type = event.r#type();
                    let is_secondary = matches!(
                        event_type,
                        NSEventType::RightMouseDown | NSEventType::RightMouseUp
                    ) || (matches!(
                        event_type,
                        NSEventType::LeftMouseDown | NSEventType::LeftMouseUp
                    ) && event
                        .modifierFlags()
                        .contains(NSEventModifierFlags::Control));
                    if is_secondary {
                        TrayClickKind::Secondary
                    } else {
                        TrayClickKind::Primary
                    }
                }
                None => TrayClickKind::Primary,
            };

            let (anchor, work_area) = anchor_and_work_area_for_sender(sender);
            let event = TrayClickEvent {
                kind,
                anchor,
                work_area,
            };
            // Clone/borrow safely: never hold the `RefCell` borrow across the user callback.
            let has_cb = self.ivars().click_cb.borrow().is_some();
            if !has_cb {
                return;
            }
            let cb_slot = Rc::clone(&self.ivars().click_cb);
            let taken = cb_slot.borrow_mut().take();
            if let Some(cb) = taken {
                cb(event);
                // Restore only if the callback did not replace or clear it (e.g. via `close()`).
                let mut slot = cb_slot.borrow_mut();
                if slot.is_none() {
                    *slot = Some(cb);
                }
            }
        }
    }
);

impl TrayButtonTarget {
    fn new(ivars: TrayButtonTargetIvars) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(ivars);
        unsafe { msg_send![super(this), init] }
    }
}

fn anchor_and_work_area_for_sender(sender: &AnyObject) -> (PopupAnchor, Rect) {
    let m = mtm();
    let screens = NSScreen::screens(m);
    let primary_screen = screens.firstObject().or_else(|| NSScreen::mainScreen(m));
    let primary_height = primary_screen
        .as_ref()
        .map(|s| s.frame().size.height)
        .unwrap_or(900.0);

    let button: Option<&NSStatusBarButton> = sender.downcast_ref::<NSStatusBarButton>();
    let button_window = button.and_then(|b| b.window());

    let target_screen = button_window
        .as_ref()
        .and_then(|w| w.screen())
        .or(primary_screen);

    let work_area = target_screen
        .map(|screen| {
            let vf = screen.visibleFrame();
            Rect {
                x: vf.origin.x as f32,
                y: (primary_height - (vf.origin.y + vf.size.height)) as f32,
                width: vf.size.width as f32,
                height: vf.size.height as f32,
            }
        })
        .unwrap_or(Rect {
            x: 0.0,
            y: 24.0,
            width: 1440.0,
            height: 876.0,
        });

    let anchor = if let Some(win) = button_window {
        let wf = win.frame();
        PopupAnchor::Rect(Rect {
            x: wf.origin.x as f32,
            y: (primary_height - (wf.origin.y + wf.size.height)) as f32,
            width: wf.size.width as f32,
            height: wf.size.height as f32,
        })
    } else {
        PopupAnchor::Rect(Rect {
            x: work_area.x + work_area.width - 28.0,
            y: 0.0,
            width: 24.0,
            height: work_area.y.max(24.0),
        })
    };

    (anchor, work_area)
}

/// AppKit status-bar item plumbing behind [`crate::native_ui::tray_icon::AppKitTrayIconPeer`].
pub(crate) struct InnerTrayIcon {
    owner: Weak<dyn TrayIconExt>,
    retention_id: Cell<Option<u64>>,
    status_item: RefCell<Option<Retained<NSStatusItem>>>,
    target: RefCell<Option<Retained<TrayButtonTarget>>>,
    icon: RefCell<Option<IconSource>>,
    tooltip: RefCell<Option<String>>,
    click_cb: Rc<RefCell<Option<Box<dyn Fn(TrayClickEvent)>>>>,
    closed: Cell<bool>,
}

impl InnerTrayIcon {
    pub(crate) fn new(owner: Weak<dyn TrayIconExt>) -> Self {
        Self {
            owner,
            retention_id: Cell::new(None),
            status_item: RefCell::new(None),
            target: RefCell::new(None),
            icon: RefCell::new(None),
            tooltip: RefCell::new(None),
            click_cb: Rc::new(RefCell::new(None)),
            closed: Cell::new(false),
        }
    }

    pub(crate) fn show(&self) {
        if self.closed.get() {
            return;
        }
        if self.retention_id.get().is_none() {
            if let Some(owner) = self.owner.upgrade() {
                let id = crate::app::retain_tray_icon(owner);
                self.retention_id.set(Some(id));
            }
        }
        if self.status_item.borrow().is_some() {
            return;
        }
        let bar = NSStatusBar::systemStatusBar();
        let item = bar.statusItemWithLength(NSVariableStatusItemLength);
        let target = TrayButtonTarget::new(TrayButtonTargetIvars {
            click_cb: Rc::clone(&self.click_cb),
        });
        if let Some(button) = item.button(mtm()) {
            let _ = button.sendActionOn(NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown);
            unsafe {
                button.setTarget(Some(&target));
                button.setAction(Some(sel!(perform:)));
            }
            self.apply_icon_to_button(&button);
            self.apply_tooltip_to_button(&button);
        }
        *self.target.borrow_mut() = Some(target);
        *self.status_item.borrow_mut() = Some(item);
    }

    pub(crate) fn hide(&self) {
        if let Some(item) = self.status_item.borrow_mut().take() {
            if let Some(button) = item.button(mtm()) {
                unsafe {
                    button.setTarget(None);
                    button.setAction(None);
                }
            }
            NSStatusBar::systemStatusBar().removeStatusItem(&item);
        }
        *self.target.borrow_mut() = None;
    }

    pub(crate) fn close(&self) {
        self.closed.set(true);
        self.hide();
        *self.click_cb.borrow_mut() = None;
        if let Some(id) = self.retention_id.take() {
            crate::app::release_tray_icon(id);
        }
    }

    pub(crate) fn dispose(&self) {
        self.close();
    }

    pub(crate) fn set_icon(&self, icon: Option<IconSource>) {
        *self.icon.borrow_mut() = icon;
        let item = self.status_item.borrow().clone();
        if let Some(item) = item {
            if let Some(button) = item.button(mtm()) {
                self.apply_icon_to_button(&button);
            }
        }
    }

    pub(crate) fn set_tooltip(&self, tooltip: Option<&str>) {
        *self.tooltip.borrow_mut() = tooltip.map(str::to_string);
        let item = self.status_item.borrow().clone();
        if let Some(item) = item {
            if let Some(button) = item.button(mtm()) {
                self.apply_tooltip_to_button(&button);
            }
        }
    }

    pub(crate) fn set_on_click_event(&self, callback: Option<Box<dyn Fn(TrayClickEvent)>>) {
        *self.click_cb.borrow_mut() = callback;
    }

    pub(crate) fn show_native_menu(&self, menu: &NSMenu) {
        let item = self.status_item.borrow().clone();
        let Some(item) = item else {
            return;
        };
        let Some(button) = item.button(mtm()) else {
            return;
        };
        let y = if button.isFlipped() {
            button.bounds().size.height
        } else {
            0.0
        };
        let _ = menu.popUpMenuPositioningItem_atLocation_inView(
            None,
            NSPoint::new(0.0, y),
            Some(&button),
        );
    }

    pub(crate) fn popup_host(&self) -> Rc<dyn PopupHost> {
        let excluded = self
            .status_item
            .borrow()
            .as_ref()
            .and_then(|item| item.button(mtm()))
            .and_then(|button| button.window())
            .map(|window| window.windowNumber());
        Rc::new(AppKitPopupHost::with_excluded_window(None, excluded))
    }

    fn apply_icon_to_button(&self, button: &NSStatusBarButton) {
        let icon = self.icon.borrow().clone();
        let image = icon.and_then(|src| {
            icon_source_to_nsimage_sized(&src, TRAY_ICON_POINT_SIZE, TRAY_ICON_PIXEL_SIZE, true)
        });
        button.setImage(image.as_deref());
    }

    fn apply_tooltip_to_button(&self, button: &NSStatusBarButton) {
        let tooltip = self.tooltip.borrow().clone();
        match tooltip {
            Some(text) if !text.is_empty() => {
                button.setToolTip(Some(&NSString::from_str(&text)));
            }
            _ => {
                button.setToolTip(None);
            }
        }
    }
}

impl Drop for InnerTrayIcon {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inner::menu::icon_source_to_nsimage_sized;
    use elwindui_core::graphics::{BitmapImage, ImageSource, SystemIcon};

    #[test]
    fn all_system_icons_map_to_tray_template_nsimages() {
        let all = [
            SystemIcon::Add,
            SystemIcon::Remove,
            SystemIcon::Delete,
            SystemIcon::Edit,
            SystemIcon::Copy,
            SystemIcon::Cut,
            SystemIcon::Paste,
            SystemIcon::Undo,
            SystemIcon::Redo,
            SystemIcon::Search,
            SystemIcon::Settings,
            SystemIcon::Refresh,
        ];
        for icon in all {
            let image = icon_source_to_nsimage_sized(
                &IconSource::System(icon),
                TRAY_ICON_POINT_SIZE,
                TRAY_ICON_PIXEL_SIZE,
                true,
            )
            .unwrap_or_else(|| panic!("expected SF Symbol image for {icon:?}"));
            assert!(
                image.isTemplate(),
                "system tray icon {icon:?} must be a template image"
            );
        }
    }

    #[test]
    fn invalid_encoded_image_degrades_gracefully_without_panicking() {
        let bad = BitmapImage::from_encoded(vec![0xDE, 0xAD, 0xBE, 0xEF]);
        let image = icon_source_to_nsimage_sized(
            &IconSource::Image(ImageSource::Raster(bad)),
            TRAY_ICON_POINT_SIZE,
            TRAY_ICON_PIXEL_SIZE,
            true,
        );
        assert!(image.is_none());
    }

    #[test]
    fn app_termination_policy_tracks_retained_tray_icons() {
        crate::app::reset_window_lifecycle_test_state();
        assert!(
            crate::app::should_terminate_after_last_window_closed_policy(),
            "Window-only apps must keep auto-terminating when the last window closes"
        );
        let tray = elwindui_core::ui::TrayIcon::new();
        let tray_dyn: Rc<dyn elwindui_core::ui::TrayIconExt> = tray.clone();
        let id = crate::app::retain_tray_icon(tray_dyn);
        assert_eq!(crate::app::retained_tray_count_for_test(), 1);
        assert!(
            !crate::app::should_terminate_after_last_window_closed_policy(),
            "Active retained TrayIcon must prevent auto-termination on last window close"
        );
        crate::app::release_tray_icon(id);
        assert_eq!(crate::app::retained_tray_count_for_test(), 0);
        assert_eq!(crate::app::release_tray_call_count_for_test(), 1);
        assert!(
            crate::app::should_terminate_after_last_window_closed_policy(),
            "Once all TrayIcons are released, Window-only termination policy resumes"
        );
    }
}
