//! AppKit `TrayIconPeer` implementation.

use crate::inner::InnerTrayIcon;
use crate::native_ui::menu::AppKitMenuPeer;
use elwindui_core::graphics::IconSource;
use elwindui_core::ui::TrayIconExt;
use elwindui_core::ui::native::{MenuPeer, TrayClickEvent, TrayIconPeer};
use elwindui_core::ui::popup::{PopupAnchor, PopupHost};
use std::rc::{Rc, Weak};

pub(crate) struct AppKitTrayIconPeer {
    inner: InnerTrayIcon,
}

impl AppKitTrayIconPeer {
    pub(crate) fn new(owner: Weak<dyn TrayIconExt>) -> Self {
        Self {
            inner: InnerTrayIcon::new(owner),
        }
    }
}

impl TrayIconPeer for AppKitTrayIconPeer {
    fn show(&self) {
        self.inner.show();
    }

    fn hide(&self) {
        self.inner.hide();
    }

    fn close(&self) {
        self.inner.close();
    }

    fn set_icon(&self, icon: Option<IconSource>) {
        self.inner.set_icon(icon);
    }

    fn set_tooltip(&self, tooltip: Option<&str>) {
        self.inner.set_tooltip(tooltip);
    }

    fn set_on_click_event(&self, callback: Option<Box<dyn Fn(TrayClickEvent)>>) {
        self.inner.set_on_click_event(callback);
    }

    fn show_native_menu(&self, menu: Rc<dyn MenuPeer>, _anchor: &PopupAnchor) {
        let menu = menu
            .as_any()
            .downcast_ref::<AppKitMenuPeer>()
            .expect("AppKit tray menu peer must be an AppKitMenuPeer")
            .ns();
        self.inner.show_native_menu(&menu);
    }

    fn popup_host(&self) -> Rc<dyn PopupHost> {
        self.inner.popup_host()
    }

    fn dispose(&self) {
        self.inner.dispose();
    }
}
