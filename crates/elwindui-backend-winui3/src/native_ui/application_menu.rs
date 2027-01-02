//! The WinUI 3 peer behind `elwindui::ui::ApplicationMenu` (Issue #326).

use elwindui_core::ui::ApplicationMenuExt;
use elwindui_core::ui::native::{ApplicationMenuPeer, MenuBarPeer};
use std::cell::Cell;
use std::rc::{Rc, Weak};

/// [`ApplicationMenuPeer`] that only retains its owner: Windows has no application-wide menu bar.
pub(crate) struct WinUi3ApplicationMenuPeer {
    owner: Weak<dyn ApplicationMenuExt>,
    retention_id: Cell<Option<u64>>,
}

impl WinUi3ApplicationMenuPeer {
    pub(crate) fn new(owner: Weak<dyn ApplicationMenuExt>) -> Self {
        Self {
            owner,
            retention_id: Cell::new(None),
        }
    }
}

impl ApplicationMenuPeer for WinUi3ApplicationMenuPeer {
    fn presents_menu_bar(&self) -> bool {
        false
    }
    fn set_menu_bar(&self, _menu_bar: Option<Rc<dyn MenuBarPeer>>) {}
    fn show(&self) {
        if self.retention_id.get().is_none() {
            if let Some(owner) = self.owner.upgrade() {
                let id = crate::app::retain_application_menu(owner);
                self.retention_id.set(Some(id));
            }
        }
    }
    fn hide(&self) {}
    fn close(&self) {
        if let Some(id) = self.retention_id.take() {
            crate::app::release_application_menu(id);
        }
    }
    fn dispose(&self) {}
}
