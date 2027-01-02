//! The AppKit peer behind `elwindui::ui::ApplicationMenu` (Issue #326).

use super::menu::menu_bar_inner;
use crate::inner::main_menu::{self, MenuOwner};
use elwindui_core::ui::ApplicationMenuExt;
use elwindui_core::ui::native::{ApplicationMenuPeer, MenuBarPeer};
use std::cell::Cell;
use std::rc::{Rc, Weak};

/// [`ApplicationMenuPeer`] taking part in the choice of `NSApplication.mainMenu`
/// (`inner::main_menu`).
pub(crate) struct AppKitApplicationMenuPeer {
    owner: Weak<dyn ApplicationMenuExt>,
    menu_owner: MenuOwner,
    retention_id: Cell<Option<u64>>,
}

impl AppKitApplicationMenuPeer {
    pub(crate) fn new(owner: Weak<dyn ApplicationMenuExt>) -> Self {
        Self {
            owner,
            menu_owner: MenuOwner::new(),
            retention_id: Cell::new(None),
        }
    }
}

impl ApplicationMenuPeer for AppKitApplicationMenuPeer {
    fn presents_menu_bar(&self) -> bool {
        true
    }
    fn set_menu_bar(&self, menu_bar: Option<Rc<dyn MenuBarPeer>>) {
        main_menu::attach(self.menu_owner, menu_bar.as_ref().map(menu_bar_inner));
    }
    fn show(&self) {
        if self.retention_id.get().is_none() {
            if let Some(owner) = self.owner.upgrade() {
                let id = crate::app::retain_application_menu(owner);
                self.retention_id.set(Some(id));
            }
        }
        main_menu::show_application(self.menu_owner);
    }
    fn hide(&self) {
        main_menu::hide_application(self.menu_owner);
    }
    fn close(&self) {
        main_menu::remove(self.menu_owner);
        if let Some(id) = self.retention_id.take() {
            crate::app::release_application_menu(id);
        }
    }
    fn dispose(&self) {
        main_menu::remove(self.menu_owner);
    }
}
