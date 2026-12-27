//! WinUI 3 `TrayIconPeer` implementation.

use crate::inner::InnerTrayIcon;
use crate::native_ui::menu::WinUi3MenuPeer;
use elwindui_core::graphics::IconSource;
use elwindui_core::ui::TrayIconExt;
use elwindui_core::ui::native::{MenuPeer, TrayClickEvent, TrayIconPeer};
use elwindui_core::ui::popup::{PopupAnchor, PopupHost};
use std::rc::{Rc, Weak};

pub(crate) struct WinUi3TrayIconPeer {
    inner: InnerTrayIcon,
}

impl WinUi3TrayIconPeer {
    pub(crate) fn new(owner: Weak<dyn TrayIconExt>) -> Self {
        Self {
            inner: InnerTrayIcon::new(owner),
        }
    }
}

impl TrayIconPeer for WinUi3TrayIconPeer {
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

    fn show_native_menu(&self, menu: Rc<dyn MenuPeer>, anchor: &PopupAnchor) {
        let menu = menu
            .as_any()
            .downcast_ref::<WinUi3MenuPeer>()
            .expect("WinUI 3 tray menu peer must be a WinUi3MenuPeer")
            .inner();
        self.inner.show_native_menu(menu, anchor);
    }

    fn popup_host(&self) -> Rc<dyn PopupHost> {
        self.inner.popup_host()
    }

    fn dispose(&self) {
        self.inner.dispose();
    }
}
