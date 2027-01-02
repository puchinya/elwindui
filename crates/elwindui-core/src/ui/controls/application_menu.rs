//! `elwindui::ui::ApplicationMenu` — the application-wide menu bar.

use super::*;
use crate::ui::native::{ApplicationMenuPeer, create_native_peer};
use std::cell::OnceCell;

/// `elwindui::ui::ApplicationMenu`, a menu bar that belongs to the application rather than to one
/// `Window` (Issue #326, `docs/specs/ui_spec.md` §4).
///
/// Like `Window` and `TrayIcon`, it is a top-level host and not a `UIElement`; use
/// `#[elwindui::component(inherits ApplicationMenu)]` with `show()`, `hide()` and `close()`. macOS
/// shows its menu bar while the front `Window` has none. Windows has no application-wide menu bar:
/// there it keeps the same state and lifecycle but shows nothing.
///
/// The native peer is realized on the first `show()`. From then until `close()` the backend's
/// registry keeps the most-derived owner alive; it never keeps the application running.
#[elwindui_macros::component]
#[content(menu_bar)]
#[prop(menu_bar: Option<std::rc::Rc<dyn crate::ui::MenuBarExt>>)]
pub struct ApplicationMenu {
    self_weak: Weak<dyn ApplicationMenuExt>,
    peer: OnceCell<Rc<dyn ApplicationMenuPeer>>,
    menu_bar: MenuBarSlot,
    closed: Cell<bool>,
}

#[elwindui_macros::component]
impl ApplicationMenu {
    /// Sets or clears the menu bar. Does nothing after `close()`.
    ///
    /// # Panics
    ///
    /// Panics, changing nothing, when `menu_bar` is set on another live `Window` or
    /// `ApplicationMenu`.
    fn set_menu_bar(&self, menu_bar: Option<Rc<dyn MenuBarExt>>) {
        let this = self.as_ui_element();
        if !this.closed.get() {
            this.replace_menu_bar(menu_bar);
        }
    }

    /// Makes this the application menu in use, in place of any shown earlier. No-op after `close()`.
    #[overridable]
    fn show(&self) {
        let this = self.as_ui_element();
        if !this.closed.get() {
            this.realize().show();
        }
    }

    /// Stops using this application menu without unmounting it; the one shown before it, if any, is
    /// used again.
    #[overridable]
    fn hide(&self) {
        if let Some(peer) = self.as_ui_element().peer.get() {
            peer.hide();
        }
    }

    /// Permanently closes this application menu, detaches its menu bar and releases it. Repeated
    /// calls are no-ops.
    #[overridable]
    fn close(&self) {
        self.as_ui_element()
            .__close_with_host_teardown(Box::new(|| {}));
    }

    /// Framework-reserved mount hook mirroring [`Window::mount_override`]. User overrides are
    /// rejected at compile time.
    #[overridable]
    fn mount_override(&self, _environment: crate::environment::EnvironmentContext) {}

    /// Framework-reserved unmount hook mirroring [`Window::unmount_override`].
    #[overridable]
    fn unmount_override(&self) {}

    fn construct() -> Self {
        Self {
            self_weak: __self_weak.clone(),
            peer: OnceCell::new(),
            menu_bar: MenuBarSlot::new(),
            closed: Cell::new(false),
        }
    }
}

impl ApplicationMenu {
    fn realize(&self) -> Rc<dyn ApplicationMenuPeer> {
        if let Some(peer) = self.peer.get() {
            return peer.clone();
        }
        let peer = create_native_peer("ApplicationMenu", |factory| {
            factory.create_application_menu(self.self_weak.clone())
        });
        if self.peer.set(peer.clone()).is_err() {
            panic!("elwindui: an ApplicationMenu's native peer was realized more than once");
        }
        if peer.presents_menu_bar() {
            if let Some(menu_bar) = self.menu_bar.peer() {
                peer.set_menu_bar(Some(menu_bar));
            }
        }
        peer
    }

    fn replace_menu_bar(&self, menu_bar: Option<Rc<dyn MenuBarExt>>) {
        self.menu_bar.replace(menu_bar, |_| {
            if let Some(peer) = self.peer.get().filter(|peer| peer.presents_menu_bar()) {
                peer.set_menu_bar(self.menu_bar.peer());
            }
        });
    }

    /// Whether `close()` was called. The backend stops retaining this owner when the teardown ends.
    #[doc(hidden)]
    pub fn __is_closed(&self) -> bool {
        self.closed.get()
    }

    /// Codegen hook for a generated `close()`: runs `host_teardown` (the component's unmount) before
    /// the menu bar is detached and the owner is released.
    #[doc(hidden)]
    pub fn __close_with_host_teardown(&self, host_teardown: Box<dyn FnOnce()>) {
        if self.closed.replace(true) {
            return;
        }
        host_teardown();
        self.replace_menu_bar(None);
        if let Some(peer) = self.peer.get() {
            peer.close();
        }
    }
}

impl Drop for ApplicationMenu {
    fn drop(&mut self) {
        if let Some(peer) = self.peer.get() {
            peer.dispose();
        }
    }
}
