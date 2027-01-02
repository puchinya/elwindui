//! Process/application lifecycle: the GCD-backed `Dispatcher`, the `NSApplicationDelegate`, and
//! the single entry point that enters AppKit's event loop.
//!
//! Kept out of `lib.rs` so the crate root is only wiring; `run` is the one well-defined place
//! that installs the task executor and the app delegate before any generated code runs.

use crate::ffi::mtm;
use elwindui_core::application::ActivationPolicy;
use elwindui_core::task::LocalExecutor;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate};
use objc2_foundation::NSObjectProtocol;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// AppKit's `Dispatcher` (docs/design/runtime/state_management_design.md): hops back to the main thread via GCD's
/// main queue, which `NSApplication.run()` (`application::run()` below) actively services as part
/// of its own event loop — so a job enqueued from any thread (a background `tokio` task
/// completing, say) is guaranteed to run promptly. See `elwindui_core::task` for how this lets a
/// suspended `#[command(async)]` body resume back on the UI thread, the same role C#'s
/// `SynchronizationContext.Post` plays.
pub struct AppKitDispatcher;

impl elwindui_core::task::Dispatcher for AppKitDispatcher {
    fn enqueue(&self, job: Box<dyn FnOnce() + Send + 'static>) {
        dispatch2::DispatchQueue::main().exec_async(job);
    }
}

thread_local! {
    /// `NSApplication.delegate` is an unretained (weak) reference, so this keeps it alive for the
    /// process's lifetime.
    static APP_DELEGATE: RefCell<Option<Retained<AppDelegate>>> = const { RefCell::new(None) };
    static WINDOWS: RefCell<Vec<RetainedWindow>> = const { RefCell::new(Vec::new()) };
    static NEXT_WINDOW_ID: Cell<u64> = const { Cell::new(0) };
    static TRAYS: RefCell<Vec<RetainedTrayIcon>> = const { RefCell::new(Vec::new()) };
    static NEXT_TRAY_ID: Cell<u64> = const { Cell::new(0) };
    static APP_MENUS: RefCell<Vec<(u64, Rc<dyn elwindui_core::ui::ApplicationMenuExt>)>> =
        const { RefCell::new(Vec::new()) };
    static NEXT_APP_MENU_ID: Cell<u64> = const { Cell::new(0) };
    static ACTIVATION_POLICY: Cell<ActivationPolicy> = const { Cell::new(ActivationPolicy::Regular) };
    static APP_LOOP_RUNNING: Cell<bool> = const { Cell::new(false) };
    static EXIT_IN_PROGRESS: Cell<bool> = const { Cell::new(false) };
    /// `exit()` was called from the teardown of an owner that is still closing.
    static EXIT_DEFERRED: Cell<bool> = const { Cell::new(false) };
    #[cfg(test)]
    static TERMINATE_HOOK: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    #[cfg(test)]
    static RELEASE_WINDOW_CALLS: Cell<usize> = const { Cell::new(0) };
    #[cfg(test)]
    static RELEASE_TRAY_CALLS: Cell<usize> = const { Cell::new(0) };
}

fn trigger_terminate() {
    #[cfg(test)]
    {
        let hook = TERMINATE_HOOK.with(|slot| slot.borrow().clone());
        if let Some(hook) = hook {
            hook();
            return;
        }
    }
    NSApplication::sharedApplication(mtm()).terminate(None);
}

/// Issue #254: the application-layer registry that becomes the strong lifetime authority for the
/// final most-derived Rust `Window` owner (`Rc<dyn WindowExt>`, obtained via `__self_weak` at
/// construction time) once it has been shown for the first time — mirrors
/// `elwindui-backend-winui3::app::RetainedWindow`. `InnerWindow` itself stores only a matching
/// `Weak`; the native close hook (`ElwinduiWindow::windowWillClose:`) is what calls
/// `release_window` — never a strong native-callback capture.
struct RetainedWindow {
    id: u64,
    owner: Rc<dyn elwindui_core::ui::WindowExt>,
}

/// Application-layer strong lifetime authority for a shown `TrayIcon` (`docs/design/runtime/tray_icon_design.md` §4).
struct RetainedTrayIcon {
    id: u64,
    owner: Rc<dyn elwindui_core::ui::TrayIconExt>,
}

/// Allocates a retention id, registers `owner` as strongly retained until `release_window(id)` is
/// called, and returns the id for the caller (`InnerWindow::show`) to store on
/// `ElwinduiWindowIvars::retention_id`.
pub(crate) fn retain_window(owner: Rc<dyn elwindui_core::ui::WindowExt>) -> u64 {
    let id = NEXT_WINDOW_ID.with(|next| {
        let id = next.get();
        next.set(id.wrapping_add(1));
        id
    });
    WINDOWS.with(|windows| {
        windows.borrow_mut().push(RetainedWindow { id, owner });
    });
    id
}

/// Allocates a retention id and registers `owner` as strongly retained until
/// [`release_tray_icon`] is called.
pub(crate) fn retain_tray_icon(owner: Rc<dyn elwindui_core::ui::TrayIconExt>) -> u64 {
    let id = NEXT_TRAY_ID.with(|next| {
        let id = next.get();
        next.set(id.wrapping_add(1));
        id
    });
    TRAYS.with(|trays| {
        trays.borrow_mut().push(RetainedTrayIcon { id, owner });
    });
    id
}

/// Retains a shown `ApplicationMenu` until [`release_application_menu`]. It never keeps the
/// application running.
pub(crate) fn retain_application_menu(owner: Rc<dyn elwindui_core::ui::ApplicationMenuExt>) -> u64 {
    let id = NEXT_APP_MENU_ID.with(|next| next.replace(next.get().wrapping_add(1)));
    APP_MENUS.with(|menus| menus.borrow_mut().push((id, owner)));
    id
}

/// Releases a retained `ApplicationMenu` outside any `RefCell` borrow.
pub(crate) fn release_application_menu(id: u64) {
    let removed = APP_MENUS.with(|menus| {
        let mut menus = menus.borrow_mut();
        let index = menus.iter().position(|(retained, _)| *retained == id);
        index.map(|index| menus.remove(index))
    });
    drop(removed);

    if EXIT_DEFERRED.with(Cell::get) {
        terminate_if_idle();
    }
}

/// Closes every retained `ApplicationMenu`, including one shown by another's teardown. One whose
/// `close()` is already running on the call stack stays retained and releases itself.
fn close_application_menus() {
    loop {
        let next = APP_MENUS.with(|menus| {
            let menus = menus.borrow();
            let mut open = menus
                .iter()
                .filter(|(_, owner)| !owner.as_ui_element().__is_closed());
            open.next().map(|(id, owner)| (*id, Rc::clone(owner)))
        });
        let Some((id, menu)) = next else {
            break;
        };
        menu.close();
        if !menu.as_ui_element().__is_closed() {
            // Defensive guard against a custom override that does not reach the base `close()`.
            release_application_menu(id);
        }
    }
}

/// Whether the `close()` of a retained `ApplicationMenu` is still running.
fn application_menu_is_closing() -> bool {
    APP_MENUS.with(|menus| {
        let menus = menus.borrow();
        menus
            .iter()
            .any(|(_, owner)| owner.as_ui_element().__is_closed())
    })
}

/// Issue #254 §2.4: removes the entry under a short `RefCell` borrow, then drops the removed
/// owner only after that borrow has ended — owner destruction can synchronously re-enter Window
/// logic (e.g. via `Drop` on content still mounted), which must never observe `WINDOWS` still
/// mutably borrowed. Unlike WinUI3, application termination stays entirely policy-driven through
/// `AppDelegate::should_terminate_after_last_window_closed` (§2.12) — no exit call belongs here.
pub(crate) fn release_window(id: u64) {
    #[cfg(test)]
    RELEASE_WINDOW_CALLS.with(|calls| calls.set(calls.get() + 1));

    let removed = WINDOWS.with(|windows| {
        let mut windows = windows.borrow_mut();
        let index = windows.iter().position(|entry| entry.id == id);
        index.map(|index| windows.remove(index))
    });
    if let Some(window) = &removed {
        window.owner.as_ui_element().__native_closed();
    }
    drop(removed);
}

/// Releases a retained `TrayIcon` entry outside any `RefCell` borrow and terminates the running
/// AppKit event loop once both `WINDOWS` and `TRAYS` are empty.
pub(crate) fn release_tray_icon(id: u64) {
    #[cfg(test)]
    RELEASE_TRAY_CALLS.with(|calls| calls.set(calls.get() + 1));

    let removed = TRAYS.with(|trays| {
        let mut trays = trays.borrow_mut();
        let index = trays.iter().position(|entry| entry.id == id);
        index.map(|index| trays.remove(index))
    });
    drop(removed);

    terminate_if_idle();
}

/// Terminates the running event loop when no `Window` or `TrayIcon` is retained and a deferred
/// `exit()` has no `ApplicationMenu` left to wait for.
fn terminate_if_idle() {
    if EXIT_DEFERRED.with(Cell::get) && application_menu_is_closing() {
        return;
    }
    let should_terminate = WINDOWS.with(|windows| windows.borrow().is_empty())
        && TRAYS.with(|trays| trays.borrow().is_empty())
        && APP_LOOP_RUNNING.with(Cell::get);
    if should_terminate {
        EXIT_DEFERRED.with(|flag| flag.set(false));
        APP_LOOP_RUNNING.with(|running| running.set(false));
        trigger_terminate();
    }
}

/// Cleanly closes every retained `TrayIcon`, `Window` and `ApplicationMenu` (disposing all
/// native status items so no ghost icons remain) and terminates the AppKit application loop.
pub fn exit() {
    if EXIT_IN_PROGRESS.with(|flag| flag.replace(true)) {
        return;
    }
    struct ExitGuard;
    impl Drop for ExitGuard {
        fn drop(&mut self) {
            EXIT_IN_PROGRESS.with(|flag| flag.set(false));
        }
    }
    let _exit_guard = ExitGuard;

    // Prevent individual close callbacks from terminating mid-drain before every tray item and
    // window has been torn down.
    let was_running = APP_LOOP_RUNNING.with(|running| running.replace(false));

    // Closing one owner can show another of any kind, so repeat until nothing is left.
    let mut deferred_tray_ids = Vec::new();
    loop {
        loop {
            let next = TRAYS.with(|trays| {
                trays
                    .borrow()
                    .iter()
                    .find(|entry| !deferred_tray_ids.contains(&entry.id))
                    .map(|entry| (entry.id, Rc::clone(&entry.owner)))
            });
            let Some((id, tray)) = next else {
                break;
            };
            let before = TRAYS.with(|trays| trays.borrow().len());
            tray.close();
            let after = TRAYS.with(|trays| trays.borrow().len());
            if after >= before {
                if tray.as_ui_element().__is_close_in_progress() {
                    // Close teardown (popup dismiss/unwind, `tray:on_unmount`, or `peer.close()`) is
                    // actively in progress on the call stack; leave this tray retained so its own
                    // `release_tray_icon` completes termination strictly after teardown finishes.
                    deferred_tray_ids.push(id);
                } else {
                    // Defensive guard against a custom override failing to release retention.
                    let removed = TRAYS.with(|trays| {
                        let mut trays = trays.borrow_mut();
                        let index = trays.iter().position(|entry| entry.id == id);
                        index.map(|i| trays.remove(i))
                    });
                    drop(removed);
                }
            }
        }

        loop {
            let window = WINDOWS.with(|windows| {
                windows
                    .borrow()
                    .first()
                    .map(|entry| Rc::clone(&entry.owner))
            });
            let Some(window) = window else {
                break;
            };
            let before = WINDOWS.with(|windows| windows.borrow().len());
            window.close();
            let after = WINDOWS.with(|windows| windows.borrow().len());
            if after >= before {
                let removed = WINDOWS.with(|windows| {
                    let mut windows = windows.borrow_mut();
                    if windows.is_empty() {
                        None
                    } else {
                        Some(windows.remove(0))
                    }
                });
                drop(removed);
            }
        }

        close_application_menus();

        let trays_done = TRAYS.with(|trays| {
            let trays = trays.borrow();
            trays
                .iter()
                .all(|entry| deferred_tray_ids.contains(&entry.id))
        });
        if trays_done && WINDOWS.with(|windows| windows.borrow().is_empty()) {
            break;
        }
    }

    let has_pending_trays = TRAYS.with(|trays| !trays.borrow().is_empty());
    if has_pending_trays || application_menu_is_closing() {
        // Restore `APP_LOOP_RUNNING` so the last `release_tray_icon` or `release_application_menu`
        // terminates the app once the closing owner finishes its popup, host teardown, and native
        // disposal.
        if was_running {
            EXIT_DEFERRED.with(|flag| flag.set(true));
            APP_LOOP_RUNNING.with(|running| running.set(true));
        }
    } else if was_running {
        trigger_terminate();
    }
}

/// Maps [`ActivationPolicy`] to AppKit's `NSApplicationActivationPolicy`.
fn native_activation_policy(policy: ActivationPolicy) -> NSApplicationActivationPolicy {
    match policy {
        ActivationPolicy::Regular => NSApplicationActivationPolicy::Regular,
        ActivationPolicy::Accessory => NSApplicationActivationPolicy::Accessory,
    }
}

/// Sets the process-wide activation policy (for example [`ActivationPolicy::Accessory`] to hide a
/// tray-only app from the macOS Dock and Cmd+Tab switcher). Must be called on the UI thread.
pub fn set_activation_policy(policy: ActivationPolicy) {
    ACTIVATION_POLICY.with(|slot| slot.set(policy));
    let app = NSApplication::sharedApplication(mtm());
    let _ = app.setActivationPolicy(native_activation_policy(policy));
}

/// Returns the last [`ActivationPolicy`] configured on this UI thread (default [`ActivationPolicy::Regular`]).
pub fn activation_policy() -> ActivationPolicy {
    ACTIVATION_POLICY.with(Cell::get)
}

/// Uses the real peer, which touches nothing native while there is no menu bar.
#[cfg(test)]
mod application_menu_tests {
    use elwindui_core::ui::native::{
        ApplicationMenuPeer, MenuBarPeer, NativePeerFactory, clear_native_peer_factory,
        register_native_peer_factory,
    };
    use elwindui_core::ui::{ApplicationMenu, ApplicationMenuExt};
    use std::cell::Cell;
    use std::rc::{Rc, Weak};

    fn shown() -> Weak<ApplicationMenu> {
        let menu = ApplicationMenu::new();
        menu.show();
        Rc::downgrade(&menu)
    }

    fn count_terminations() -> Rc<Cell<usize>> {
        super::reset_window_lifecycle_test_state();
        register_native_peer_factory(Rc::new(crate::native_ui::AppKitPeerFactory));
        let count = Rc::new(Cell::new(0));
        let counted = count.clone();
        super::TERMINATE_HOOK.with(|hook| {
            *hook.borrow_mut() = Some(Rc::new(move || counted.set(counted.get() + 1)))
        });
        count
    }

    /// `exit()` from an application menu's own teardown waits for that teardown to end.
    #[test]
    fn exit_from_a_closing_application_menu_waits_for_its_teardown() {
        let terminations = count_terminations();
        super::APP_LOOP_RUNNING.with(|running| running.set(true));
        let menu = shown().upgrade().expect("retained while shown");
        let during = terminations.clone();
        menu.__close_with_host_teardown(Box::new(move || {
            super::exit();
            assert_eq!(during.get(), 0, "the teardown is still running");
        }));
        assert_eq!(terminations.get(), 1);
        clear_native_peer_factory();
        super::reset_window_lifecycle_test_state();
    }

    /// Shows another application menu while `exit()` closes this one, `remaining` times.
    struct ShowsAnother {
        owner: Weak<dyn ApplicationMenuExt>,
        id: Cell<Option<u64>>,
        remaining: Rc<Cell<usize>>,
    }
    impl ApplicationMenuPeer for ShowsAnother {
        fn presents_menu_bar(&self) -> bool {
            false
        }
        fn set_menu_bar(&self, _: Option<Rc<dyn MenuBarPeer>>) {}
        fn show(&self) {
            let owner = self.owner.upgrade().expect("shown by its owner");
            self.id
                .set(Some(crate::app::retain_application_menu(owner)));
        }
        fn hide(&self) {}
        fn close(&self) {
            if let Some(remaining) = self.remaining.get().checked_sub(1) {
                self.remaining.set(remaining);
                shown();
            }
            super::release_application_menu(self.id.take().expect("shown"));
        }
    }
    struct ChainedFactory(Rc<Cell<usize>>);
    impl NativePeerFactory for ChainedFactory {
        fn backend_name(&self) -> &'static str {
            "chained"
        }
        fn create_application_menu(
            &self,
            owner: Weak<dyn ApplicationMenuExt>,
        ) -> Rc<dyn ApplicationMenuPeer> {
            Rc::new(ShowsAnother {
                owner,
                id: Cell::new(None),
                remaining: self.0.clone(),
            })
        }
    }

    #[test]
    fn exit_also_closes_an_application_menu_shown_by_a_teardown() {
        let terminations = count_terminations();
        super::APP_LOOP_RUNNING.with(|running| running.set(true));
        let remaining = Rc::new(Cell::new(2));
        register_native_peer_factory(Rc::new(ChainedFactory(remaining.clone())));
        shown();
        super::exit();
        assert_eq!(remaining.get(), 0);
        super::APP_MENUS.with(|menus| assert!(menus.borrow().is_empty()));
        assert_eq!(terminations.get(), 1);
        clear_native_peer_factory();
        super::reset_window_lifecycle_test_state();
    }

    #[test]
    fn exit_closes_every_shown_application_menu() {
        let terminations = count_terminations();
        super::APP_LOOP_RUNNING.with(|running| running.set(true));
        let (first, second) = (shown(), shown());
        assert!(first.upgrade().is_some() && second.upgrade().is_some());
        super::exit();
        assert!(first.upgrade().is_none() && second.upgrade().is_none());
        assert_eq!(terminations.get(), 1);
        clear_native_peer_factory();
        super::reset_window_lifecycle_test_state();
    }
}

#[cfg(test)]
mod activation_policy_tests {
    use super::{ActivationPolicy, activation_policy, native_activation_policy};
    use objc2_app_kit::NSApplicationActivationPolicy;

    #[test]
    fn activation_policy_defaults_to_regular_and_maps_to_appkit() {
        assert_eq!(activation_policy(), ActivationPolicy::Regular);
        assert_eq!(
            native_activation_policy(ActivationPolicy::Regular),
            NSApplicationActivationPolicy::Regular
        );
        assert_eq!(
            native_activation_policy(ActivationPolicy::Accessory),
            NSApplicationActivationPolicy::Accessory
        );
    }

    #[test]
    fn reentrant_exit_during_popup_unmount_and_tray_unmount_preserves_full_teardown_order() {
        use elwindui_core::base::Rect;
        use elwindui_core::graphics::IconSource;
        use elwindui_core::ui::native::{
            MenuItemPeer, MenuPeer, NativePeerFactory, TrayClickEvent, TrayClickKind, TrayIconPeer,
            clear_native_peer_factory, register_native_peer_factory,
        };
        use elwindui_core::ui::popup::{
            PopupAnchor, PopupHost, PopupRequest, PopupSurfaceHandle, PopupTeardownScope,
        };
        use elwindui_core::ui::{
            LayoutExt, TextBlock, TrayIcon, TrayIconExt, UIElementExt, VerticalLayout, ViewFactory,
            unmount_subtree,
        };
        use std::any::Any;
        use std::cell::{Cell, RefCell};
        use std::rc::{Rc, Weak};

        struct DummyMenuItem;
        impl MenuItemPeer for DummyMenuItem {
            fn set_text(&self, _: &str) {}
            fn set_icon(&self, _: Option<IconSource>) {}
            fn set_shortcut(&self, _: &str) {}
            fn set_enabled(&self, _: bool) {}
            fn set_on_select(&self, _: Option<Box<dyn Fn()>>) {}
            fn as_any(&self) -> &dyn Any {
                self
            }
        }
        struct DummyMenu;
        impl MenuPeer for DummyMenu {
            fn set_items(&self, _: &[Rc<dyn MenuItemPeer>]) {}
            fn as_any(&self) -> &dyn Any {
                self
            }
        }
        struct RecordingPopupHandle {
            open: Cell<bool>,
            content: RefCell<Option<Rc<dyn UIElementExt>>>,
            teardown_scope: Option<PopupTeardownScope>,
            log: Rc<RefCell<Vec<String>>>,
        }
        impl PopupSurfaceHandle for RecordingPopupHandle {
            fn close(&self) {
                if self.open.replace(false) {
                    let _guard = self.teardown_scope.as_ref().map(PopupTeardownScope::enter);
                    if let Some(content) = self.content.borrow_mut().take() {
                        unmount_subtree(&content);
                    }
                    self.log.borrow_mut().push("popup:native_detach".into());
                }
            }
            fn is_open(&self) -> bool {
                self.open.get()
            }
        }
        struct RecordingPopupHost {
            log: Rc<RefCell<Vec<String>>>,
        }
        impl PopupHost for RecordingPopupHost {
            fn show_popup(&self, request: PopupRequest) -> Option<Rc<dyn PopupSurfaceHandle>> {
                Some(Rc::new(RecordingPopupHandle {
                    open: Cell::new(true),
                    content: RefCell::new(Some(request.content)),
                    teardown_scope: request.teardown_scope,
                    log: Rc::clone(&self.log),
                }))
            }
        }
        struct RetainingMockTrayPeer {
            name: &'static str,
            owner: Weak<dyn TrayIconExt>,
            retention_id: Cell<Option<u64>>,
            click_cb: RefCell<Option<Rc<dyn Fn(TrayClickEvent)>>>,
            log: Rc<RefCell<Vec<String>>>,
        }
        impl RetainingMockTrayPeer {
            fn fire_primary(&self) {
                let cb = self.click_cb.borrow().clone();
                if let Some(cb) = cb {
                    cb(TrayClickEvent {
                        kind: TrayClickKind::Primary,
                        anchor: PopupAnchor::Rect(Rect {
                            x: 10.0,
                            y: 0.0,
                            width: 20.0,
                            height: 20.0,
                        }),
                        work_area: Rect {
                            x: 0.0,
                            y: 20.0,
                            width: 1000.0,
                            height: 700.0,
                        },
                        popup_dismissed_by_this_click: false,
                    });
                }
            }
        }
        impl TrayIconPeer for RetainingMockTrayPeer {
            fn show(&self) {
                if self.retention_id.get().is_none() {
                    if let Some(owner) = self.owner.upgrade() {
                        self.retention_id.set(Some(super::retain_tray_icon(owner)));
                    }
                }
            }
            fn hide(&self) {}
            fn close(&self) {
                self.log
                    .borrow_mut()
                    .push(format!("{}:peer_close", self.name));
                if let Some(id) = self.retention_id.take() {
                    self.log
                        .borrow_mut()
                        .push(format!("{}:retention_release", self.name));
                    super::release_tray_icon(id);
                }
            }
            fn set_icon(&self, _: Option<IconSource>) {}
            fn set_tooltip(&self, _: Option<&str>) {}
            fn set_on_click_event(&self, cb: Option<Box<dyn Fn(TrayClickEvent)>>) {
                *self.click_cb.borrow_mut() = cb.map(Rc::from);
            }
            fn show_native_menu(&self, _: Rc<dyn MenuPeer>, _: &PopupAnchor) {}
            fn popup_host(&self) -> Rc<dyn PopupHost> {
                Rc::new(RecordingPopupHost {
                    log: Rc::clone(&self.log),
                })
            }
        }
        struct RetainingFactory {
            names: RefCell<Vec<&'static str>>,
            peers: RefCell<Vec<Rc<RetainingMockTrayPeer>>>,
            log: Rc<RefCell<Vec<String>>>,
        }
        impl NativePeerFactory for RetainingFactory {
            fn backend_name(&self) -> &'static str {
                "appkit-exit-drain-test"
            }
            fn create_menu_item(&self) -> Rc<dyn MenuItemPeer> {
                Rc::new(DummyMenuItem)
            }
            fn create_menu(&self) -> Rc<dyn MenuPeer> {
                Rc::new(DummyMenu)
            }
            fn create_tray_icon(&self, owner: Weak<dyn TrayIconExt>) -> Rc<dyn TrayIconPeer> {
                let name = self.names.borrow_mut().remove(0);
                let peer = Rc::new(RetainingMockTrayPeer {
                    name,
                    owner,
                    retention_id: Cell::new(None),
                    click_cb: RefCell::new(None),
                    log: Rc::clone(&self.log),
                });
                self.peers.borrow_mut().push(Rc::clone(&peer));
                peer
            }
        }
        struct Guard;
        impl Drop for Guard {
            fn drop(&mut self) {
                clear_native_peer_factory();
                super::reset_window_lifecycle_test_state();
            }
        }

        // Path (b): `tray1.close()` -> popup child `on_unmount` -> `app::exit()` with 2 retained trays.
        {
            super::reset_window_lifecycle_test_state();
            let _guard = Guard;
            let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            let log_term = Rc::clone(&log);
            super::TERMINATE_HOOK.with(|slot| {
                *slot.borrow_mut() = Some(Rc::new(move || {
                    log_term.borrow_mut().push("app:terminate".into());
                }));
            });
            super::APP_LOOP_RUNNING.with(|r| r.set(true));

            let factory = Rc::new(RetainingFactory {
                names: RefCell::new(vec!["tray1", "tray2"]),
                peers: RefCell::new(Vec::new()),
                log: Rc::clone(&log),
            });
            register_native_peer_factory(Rc::clone(&factory) as Rc<dyn NativePeerFactory>);

            let tray1 = TrayIcon::new();
            let tray2 = TrayIcon::new();
            let log_popup = Rc::clone(&log);
            tray1.set_popup(Some(ViewFactory::new(move |_| {
                let root = VerticalLayout::new();
                let child = TextBlock::new();
                let l_child = Rc::clone(&log_popup);
                child.add_unmount_hook(Box::new(move || {
                    l_child.borrow_mut().push("popup:child_unmount".into());
                    super::exit();
                }));
                let l_root = Rc::clone(&log_popup);
                root.add_unmount_hook(Box::new(move || {
                    l_root.borrow_mut().push("popup:root_unmount".into());
                }));
                root.children().add(child as Rc<dyn UIElementExt>);
                Some(root as Rc<dyn UIElementExt>)
            })));
            tray1.show();
            tray2.show();
            assert_eq!(super::retained_tray_count_for_test(), 2);

            factory.peers.borrow()[0].fire_primary();
            let log_host = Rc::clone(&log);
            tray1.__close_with_host_teardown(Box::new(move || {
                log_host.borrow_mut().push("tray1:on_unmount".into());
            }));

            assert_eq!(super::retained_tray_count_for_test(), 0);
            assert_eq!(
                *log.borrow(),
                vec![
                    "popup:child_unmount",
                    "tray2:peer_close",
                    "tray2:retention_release",
                    "popup:root_unmount",
                    "popup:native_detach",
                    "tray1:on_unmount",
                    "tray1:peer_close",
                    "tray1:retention_release",
                    "app:terminate",
                ]
            );
        }

        // Path (c): `tray1.close()` -> `tray1:on_unmount` -> `app::exit()` with 2 retained trays.
        {
            super::reset_window_lifecycle_test_state();
            let _guard = Guard;
            let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            let log_term = Rc::clone(&log);
            super::TERMINATE_HOOK.with(|slot| {
                *slot.borrow_mut() = Some(Rc::new(move || {
                    log_term.borrow_mut().push("app:terminate".into());
                }));
            });
            super::APP_LOOP_RUNNING.with(|r| r.set(true));

            let factory = Rc::new(RetainingFactory {
                names: RefCell::new(vec!["tray1", "tray2"]),
                peers: RefCell::new(Vec::new()),
                log: Rc::clone(&log),
            });
            register_native_peer_factory(Rc::clone(&factory) as Rc<dyn NativePeerFactory>);

            let tray1 = TrayIcon::new();
            let tray2 = TrayIcon::new();
            tray1.show();
            tray2.show();
            assert_eq!(super::retained_tray_count_for_test(), 2);

            let log_host = Rc::clone(&log);
            tray1.__close_with_host_teardown(Box::new(move || {
                log_host.borrow_mut().push("tray1:on_unmount_begin".into());
                super::exit();
                log_host.borrow_mut().push("tray1:on_unmount_end".into());
            }));

            assert_eq!(super::retained_tray_count_for_test(), 0);
            assert_eq!(
                *log.borrow(),
                vec![
                    "tray1:on_unmount_begin",
                    "tray2:peer_close",
                    "tray2:retention_release",
                    "tray1:on_unmount_end",
                    "tray1:peer_close",
                    "tray1:retention_release",
                    "app:terminate",
                ]
            );
        }
    }
}

pub(crate) fn should_terminate_after_last_window_closed_policy() -> bool {
    TRAYS.with(|trays| trays.borrow().is_empty())
}

#[cfg(test)]
pub(crate) fn reset_window_lifecycle_test_state() {
    let menus = APP_MENUS.take();
    drop(menus);
    WINDOWS.with(|windows| {
        assert!(
            windows.borrow().is_empty(),
            "window lifecycle test must start without retained windows"
        );
    });
    TRAYS.with(|trays| {
        assert!(
            trays.borrow().is_empty(),
            "lifecycle test must start without retained tray icons"
        );
    });
    RELEASE_WINDOW_CALLS.with(|calls| calls.set(0));
    RELEASE_TRAY_CALLS.with(|calls| calls.set(0));
    APP_LOOP_RUNNING.with(|running| running.set(false));
    EXIT_IN_PROGRESS.with(|flag| flag.set(false));
    EXIT_DEFERRED.with(|flag| flag.set(false));
    TERMINATE_HOOK.with(|slot| *slot.borrow_mut() = None);
}

#[cfg(any(test, feature = "tray-regression"))]
pub(crate) fn retained_window_count_for_test() -> usize {
    WINDOWS.with(|windows| windows.borrow().len())
}

#[cfg(any(test, feature = "tray-regression"))]
pub(crate) fn retained_tray_count_for_test() -> usize {
    TRAYS.with(|trays| trays.borrow().len())
}

#[cfg(test)]
pub(crate) fn release_window_call_count_for_test() -> usize {
    RELEASE_WINDOW_CALLS.with(Cell::get)
}

#[cfg(test)]
pub(crate) fn release_tray_call_count_for_test() -> usize {
    RELEASE_TRAY_CALLS.with(Cell::get)
}

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSApplicationDelegate for AppDelegate {
        /// Terminate after the last window closes only when no `TrayIcon` is active.
        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate_after_last_window_closed(&self, _sender: &NSApplication) -> bool {
            should_terminate_after_last_window_closed_policy()
        }
    }
);

impl AppDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

/// The single entry point that owns "enter the platform event loop" — kept separate from
/// `Window::show()` so that there's one well-defined place to install the task executor (see
/// `elwindui_core::task::set_current`) and the app delegate before any generated code runs. Call
/// once, after showing the app's window(s).

/// Runs `startup` on AppKit's main thread, then enters the AppKit main event loop.
pub fn run<F>(startup: F)
where
    F: FnOnce() + 'static,
{
    elwindui_core::task::set_current(LocalExecutor::new(AppKitDispatcher));

    // No ambient Environment entry needed (CI-6 of #80): every generated component's `mount()`
    // calls `elwindui_core::environment::application_environment()` directly, a plain deterministic
    // function call reachable from `startup()` and from any later event callback alike. See
    // `docs/design/runtime/theme_environment_design.md`'s "Application boundary".
    let mtm = mtm();
    let app = NSApplication::sharedApplication(mtm);
    let delegate = AppDelegate::new(mtm);
    app.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*delegate)));
    APP_DELEGATE.with(|d| *d.borrow_mut() = Some(delegate));

    APP_LOOP_RUNNING.with(|running| running.set(true));
    startup();
    #[cfg(feature = "render-stats")]
    crate::diagnostics::schedule_env_report();
    app.run();
    APP_LOOP_RUNNING.with(|running| running.set(false));
}
