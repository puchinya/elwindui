//! Process/application lifecycle: the `DispatcherQueue`-backed `Dispatcher`, the C ABI
//! trampoline into the C++/WinRT app host (`cpp/app_host.cpp`), and the entry point that starts
//! the XAML application.
//!
//! Kept out of `lib.rs` so the crate root is only wiring; `run` is the one well-defined place
//! that installs the task executor before any generated code runs.

/// WinUI3's `Dispatcher` (docs/design/runtime/state_management_design.md): hops back to the UI thread via the
/// current thread's `DispatcherQueue` — the WinUI3/WinAppSDK analog of AppKit's
/// `dispatch2::DispatchQueue::main()`. `application::run()` (below) is what pumps this queue as
/// part of its own message loop, so a job enqueued from any thread is guaranteed to run promptly.
pub struct WinUI3Dispatcher {
    queue: bindings::Microsoft::UI::Dispatching::DispatcherQueue,
}

impl elwindui_core::task::Dispatcher for WinUI3Dispatcher {
    fn enqueue(&self, job: Box<dyn FnOnce() + Send + 'static>) {
        let job = std::cell::RefCell::new(Some(job));
        let _ = self.queue.TryEnqueue(
            &bindings::Microsoft::UI::Dispatching::DispatcherQueueHandler::new(move || {
                if let Some(job) = job.borrow_mut().take() {
                    job();
                }
                Ok(())
            }),
        );
    }
}

/// The single entry point that owns "enter the platform message loop" — kept separate from
/// `Window::show()` for the same reason as `elwindui-backend-appkit`'s `application::run()` (see
/// that module's doc comment): it's the one well-defined place to install the task executor before
/// any generated code runs.
use crate::bindings;
use elwindui_core::application::ActivationPolicy;
use elwindui_core::task::LocalExecutor;
use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    // The generated callback wrapper requires its closure to be `Send`, whereas startup is
    // intentionally UI-thread-local. Keeping it in TLS means the callback captures nothing
    // and startup never acquires an incorrect `Send` bound.
    static STARTUP: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    static WINDOWS: RefCell<Vec<RetainedWindow>> = const { RefCell::new(Vec::new()) };
    static NEXT_WINDOW_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static TRAYS: RefCell<Vec<RetainedTrayIcon>> = const { RefCell::new(Vec::new()) };
    static NEXT_TRAY_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static APP_MENUS: RefCell<Vec<(u64, Rc<dyn elwindui_core::ui::ApplicationMenuExt>)>> =
        const { RefCell::new(Vec::new()) };
    static NEXT_APP_MENU_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static ACTIVATION_POLICY: std::cell::Cell<ActivationPolicy> =
        const { std::cell::Cell::new(ActivationPolicy::Regular) };
    static EXITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// `exit()` was called from the teardown of an owner that is still closing.
    static EXIT_DEFERRED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    #[cfg(test)]
    static TERMINATE_HOOK: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    #[cfg(test)]
    static RELEASE_WINDOW_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    #[cfg(test)]
    static RELEASE_TRAY_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn trigger_exit() {
    #[cfg(test)]
    {
        let hook = TERMINATE_HOOK.with(|slot| slot.borrow().clone());
        if let Some(hook) = hook {
            hook();
            return;
        }
    }
    crate::appearance::uninstall();
    if let Ok(app) = bindings::Microsoft::UI::Xaml::Application::Current() {
        let _ = app.Exit();
    }
}

pub(crate) struct RetainedWindow {
    id: u64,
    /// Issue #254: the final most-derived Rust `Window` owner (`Rc<dyn WindowExt>`, obtained via
    /// `__self_weak` at construction time) — the application layer is the strong lifetime
    /// authority for this until native close is observed. `InnerWindow` itself stores only the
    /// matching `Weak`. Retaining this (rather than only the native XAML `Window`, as before)
    /// keeps the whole Rust-side component tree — including `TreeHost`'s callback registry —
    /// alive for as long as the native window is shown.
    owner: Rc<dyn elwindui_core::ui::WindowExt>,
}

pub(crate) struct RetainedTrayIcon {
    id: u64,
    owner: Rc<dyn elwindui_core::ui::TrayIconExt>,
}

// Hosting `Application` itself (composing it, registering `XamlControlsResources` into
// `Application.Resources`, receiving `OnLaunched`) lives in `cpp/app_host.cpp`, a small
// C++/WinRT shim built by `build.rs` via `cc` — not here. `windows-rs` has no support for
// WinRT "composable class" aggregation (subclassing a WinRT runtime class like `Application`);
// two from-scratch Rust attempts were tried (a `#[windows_core::implement]`-based one, and a
// from-scratch manual COM aggregation with correct outer->inner `QueryInterface` forwarding —
// see `git log` for `composed_application.rs`, since removed) and both left
// `Application.Resources` reproducibly broken (`Error 0x80004002 in
// ifactory->QueryInterface(Microsoft.UI.Xaml.Media.AcrylicBrush)`), ruling out COM identity as
// the cause. `ApplicationT<App>` — cppwinrt's own, real, widely-used composable-class support —
// does not hit this. Everything past `Application` construction/resources (window creation,
// controls, layout, rendering, event routing) stays in Rust; `cpp/app_host.cpp` calls back into
// it through nothing but the one C ABI function below. See microsoft/windows-rs#3404 and
// `cpp/app_host.cpp`'s own doc comment for the full investigation.
unsafe extern "C" {
    /// Native ABI generation anchor exported by `cpp/app_host.cpp` (Issue #294). Referencing it
    /// makes a stale prebuilt native library from another ABI generation fail at link time. See
    /// that definition for the bump rules.
    fn elwindui_winui3_native_abi_v5();
    fn elwindui_winui3_run(startup: extern "C" fn());
}

/// The C ABI entry point `cpp/app_host.cpp`'s `App::OnLaunched` calls, once, after
/// `Application.Resources` already has `XamlControlsResources` merged in and before any
/// `Window`/control is constructed. Configures `DispatcherShutdownMode::OnExplicitShutdown` so
/// closing a transient `Window` or tray popup never causes WinUI 3 to terminate a tray-only
/// application behind `exit_if_idle()`'s back (Issue #413), installs the task executor (needs a
/// live `DispatcherQueue`, which only exists once `Microsoft.UI.Xaml.Application::Start` has
/// actually started running — same requirement the old pure-Rust callback had), then runs the
/// user's `startup`.
extern "C" fn startup_trampoline() {
    trace_startup_phase("application_callback");
    bindings::Microsoft::UI::Xaml::Application::Current()
        .and_then(|app| {
            app.SetDispatcherShutdownMode(
                bindings::Microsoft::UI::Xaml::DispatcherShutdownMode::OnExplicitShutdown,
            )
        })
        .expect("Microsoft.UI.Xaml.Application::SetDispatcherShutdownMode(OnExplicitShutdown)");
    let queue = bindings::Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread()
        .expect("Microsoft.UI.Dispatching.DispatcherQueue::GetForCurrentThread");
    elwindui_core::task::set_current(LocalExecutor::new(WinUI3Dispatcher { queue }));

    STARTUP.with(|slot| {
        if let Some(startup) = slot.borrow_mut().take() {
            startup();
        }
    });
}

pub(crate) fn trace_startup_phase(stage: &str) {
    if !startup_trace_enabled() {
        return;
    }
    if let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        eprintln!(
            "[perf] startup_phase stage={stage} unix_ms={}",
            now.as_millis()
        );
    }
}

pub(crate) fn startup_trace_enabled() -> bool {
    std::env::var_os("ELWINDUI_STARTUP_TRACE").is_some()
        || std::env::var_os("ELWINDUI_PERF_TRACE").is_some()
}

/// Issue #254: becomes the application-layer strong lifetime authority for `owner` (the final
/// most-derived generated/backend `Window`) until native close is observed via `xaml`'s `Closed`
/// event. The `Closed` closure captures only the numeric `id`, never `owner` itself — so this
/// registry, not any native callback, is what keeps `owner` alive.
pub(crate) fn retain_window(
    owner: Rc<dyn elwindui_core::ui::WindowExt>,
    xaml: &bindings::Microsoft::UI::Xaml::Window,
) -> u64 {
    let id = NEXT_WINDOW_ID.with(|next| {
        let id = next.get();
        next.set(id.wrapping_add(1));
        id
    });
    let closed = windows::Foundation::TypedEventHandler::new(move |_, _| {
        release_window(id);
        Ok(())
    });
    xaml.Closed(&closed)
        .expect("Window::Closed event registration");
    WINDOWS.with(|windows| {
        windows.borrow_mut().push(RetainedWindow { id, owner });
    });
    id
}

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

fn exit_if_idle() {
    if EXITING.with(std::cell::Cell::get)
        || (EXIT_DEFERRED.with(std::cell::Cell::get) && application_menu_is_closing())
    {
        return;
    }
    let is_empty = WINDOWS.with(|windows| windows.borrow().is_empty())
        && TRAYS.with(|trays| trays.borrow().is_empty());
    if is_empty {
        EXIT_DEFERRED.with(|flag| flag.set(false));
        trigger_exit();
    }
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

    if EXIT_DEFERRED.with(std::cell::Cell::get) {
        exit_if_idle();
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

/// Issue #254 §2.4/§2.7: the removed `RetainedWindow` (and the `Rc<dyn WindowExt>` owner it
/// holds) is dropped only after `WINDOWS`'s `RefCell` borrow has ended, and registry emptiness is
/// re-checked with a fresh borrow afterward — owner destruction can synchronously re-enter Window
/// logic, which must never observe `WINDOWS` still mutably borrowed.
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

    exit_if_idle();
}

pub(crate) fn release_tray_icon(id: u64) {
    #[cfg(test)]
    RELEASE_TRAY_CALLS.with(|calls| calls.set(calls.get() + 1));

    let removed = TRAYS.with(|trays| {
        let mut trays = trays.borrow_mut();
        let index = trays.iter().position(|entry| entry.id == id);
        index.map(|index| trays.remove(index))
    });
    drop(removed);

    exit_if_idle();
}

/// Cleanly closes every retained `TrayIcon`, `Window` and `ApplicationMenu` (removing all
/// `Shell_NotifyIconW` entries so no ghost icons remain) and exits the WinUI 3 application loop.
pub fn exit() {
    if EXITING.with(|flag| flag.replace(true)) {
        return;
    }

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
                    // `release_tray_icon` exits strictly after teardown completes.
                    deferred_tray_ids.push(id);
                } else {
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
        // Re-arm `exit_if_idle()` so the last `release_tray_icon` or `release_application_menu`
        // exits once the closing owner finishes its popup, host teardown, and native disposal.
        EXIT_DEFERRED.with(|flag| flag.set(true));
        EXITING.with(|flag| flag.set(false));
    } else {
        trigger_exit();
        EXITING.with(|flag| flag.set(false));
    }
}

/// Records the process-wide [`ActivationPolicy`]. On Windows, taskbar presence is per-window (zero
/// open windows and `IsShownInSwitchers = false` tray popups already omit taskbar entries), so no
/// OS call is required.
pub fn set_activation_policy(policy: ActivationPolicy) {
    ACTIVATION_POLICY.with(|slot| slot.set(policy));
}

/// Returns the last [`ActivationPolicy`] configured on this UI thread.
pub fn activation_policy() -> ActivationPolicy {
    ACTIVATION_POLICY.with(std::cell::Cell::get)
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
    EXITING.with(|flag| flag.set(false));
    EXIT_DEFERRED.with(|flag| flag.set(false));
    TERMINATE_HOOK.with(|slot| *slot.borrow_mut() = None);
}

#[cfg(test)]
pub(crate) fn retained_window_count_for_test() -> usize {
    WINDOWS.with(|windows| windows.borrow().len())
}

#[cfg(test)]
pub(crate) fn release_window_call_count_for_test() -> usize {
    RELEASE_WINDOW_CALLS.with(std::cell::Cell::get)
}

#[cfg(test)]
fn retain_window_for_unit_test(owner: Rc<dyn elwindui_core::ui::WindowExt>) -> u64 {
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

/// Runs `startup` from the C++/WinRT shim's `App::OnLaunched` (via `startup_trampoline`), then
/// lets `Microsoft.UI.Xaml.Application::Start` (called from `cpp/app_host.cpp`) own the native
/// message loop.
pub fn run<F>(startup: F)
where
    F: FnOnce() + 'static,
{
    STARTUP.with(|slot| {
        assert!(
            slot.borrow().is_none(),
            "elwindui::application::run may only be called once"
        );
        *slot.borrow_mut() = Some(Box::new(startup));
    });
    // No ambient Environment entry needed (CI-6 of #80): every generated component's `mount()`
    // calls `elwindui_core::environment::application_environment()` directly, a plain deterministic
    // function call reachable from `startup()` and from any later event callback alike. See
    // `docs/design/runtime/theme_environment_design.md`'s "Application boundary" and
    // `elwindui-backend-appkit`'s `app::run` for the mirrored AppKit shape.
    unsafe {
        elwindui_winui3_native_abi_v5();
        elwindui_winui3_run(startup_trampoline);
    }
}

/// Uses the real peer, which touches nothing native while there is no menu bar.
#[cfg(test)]
mod application_menu_tests {
    use elwindui_core::ui::native::{
        ApplicationMenuPeer, MenuBarPeer, NativePeerFactory, clear_native_peer_factory,
        register_native_peer_factory,
    };
    use elwindui_core::ui::{ApplicationMenu, ApplicationMenuExt, Window};
    use std::cell::Cell;
    use std::rc::{Rc, Weak};

    fn shown() -> Weak<ApplicationMenu> {
        let menu = ApplicationMenu::new();
        menu.show();
        Rc::downgrade(&menu)
    }

    fn count_terminations() -> Rc<Cell<usize>> {
        super::reset_window_lifecycle_test_state();
        register_native_peer_factory(Rc::new(crate::native_ui::WinUi3PeerFactory));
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
        let (first, second) = (shown(), shown());
        assert!(first.upgrade().is_some() && second.upgrade().is_some());
        super::exit();
        assert!(first.upgrade().is_none() && second.upgrade().is_none());
        assert_eq!(terminations.get(), 1);
        clear_native_peer_factory();
        super::reset_window_lifecycle_test_state();
    }

    #[test]
    fn an_application_menu_does_not_keep_the_application_running() {
        let terminations = count_terminations();
        let menu = shown();
        let window = super::retain_window_for_unit_test(Window::new());
        super::release_window(window);
        assert_eq!(terminations.get(), 1);
        assert!(menu.upgrade().is_some());
        super::reset_window_lifecycle_test_state();
        clear_native_peer_factory();
    }
}

#[cfg(test)]
mod tray_exit_drain_tests {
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
            "winui3-exit-drain-test"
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

    #[test]
    fn reentrant_exit_during_popup_unmount_and_tray_unmount_preserves_full_teardown_order() {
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

            factory.peers.borrow()[0].fire_primary();
            let log_host = Rc::clone(&log);
            tray1.__close_with_host_teardown(Box::new(move || {
                log_host.borrow_mut().push("tray1:on_unmount".into());
            }));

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

            let log_host = Rc::clone(&log);
            tray1.__close_with_host_teardown(Box::new(move || {
                log_host.borrow_mut().push("tray1:on_unmount_begin".into());
                super::exit();
                log_host.borrow_mut().push("tray1:on_unmount_end".into());
            }));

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

    #[test]
    fn tray_retained_survives_transient_window_close_and_exits_when_last_owner_closes() {
        // 1. With a retained TrayIcon, opening/closing transient Windows must not trigger exit.
        {
            super::reset_window_lifecycle_test_state();
            let _guard = Guard;
            let terminate_calls = Rc::new(Cell::new(0usize));
            let terminate_calls_hook = Rc::clone(&terminate_calls);
            super::TERMINATE_HOOK.with(|slot| {
                *slot.borrow_mut() = Some(Rc::new(move || {
                    terminate_calls_hook.set(terminate_calls_hook.get() + 1);
                }));
            });

            let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            let factory = Rc::new(RetainingFactory {
                names: RefCell::new(vec!["tray1"]),
                peers: RefCell::new(Vec::new()),
                log: Rc::clone(&log),
            });
            register_native_peer_factory(Rc::clone(&factory) as Rc<dyn NativePeerFactory>);

            let tray = TrayIcon::new();
            tray.show();

            for _ in 0..2 {
                let transient: Rc<dyn elwindui_core::ui::WindowExt> =
                    elwindui_core::ui::Window::new();
                let window_id = super::retain_window_for_unit_test(transient);
                assert_eq!(super::retained_window_count_for_test(), 1);
                super::release_window(window_id);
                assert_eq!(super::retained_window_count_for_test(), 0);
                assert_eq!(
                    terminate_calls.get(),
                    0,
                    "closing a transient Window while a TrayIcon is retained must not trigger exit"
                );
            }

            tray.close();
            assert_eq!(
                terminate_calls.get(),
                1,
                "closing the final TrayIcon when WINDOWS is empty must trigger exit once"
            );
        }

        // 2. Without any TrayIcon, closing the final retained Window triggers exit once.
        {
            super::reset_window_lifecycle_test_state();
            let _guard = Guard;
            let terminate_calls = Rc::new(Cell::new(0usize));
            let terminate_calls_hook = Rc::clone(&terminate_calls);
            super::TERMINATE_HOOK.with(|slot| {
                *slot.borrow_mut() = Some(Rc::new(move || {
                    terminate_calls_hook.set(terminate_calls_hook.get() + 1);
                }));
            });

            let main_window: Rc<dyn elwindui_core::ui::WindowExt> =
                elwindui_core::ui::Window::new();
            let window_id = super::retain_window_for_unit_test(main_window);
            assert_eq!(super::retained_window_count_for_test(), 1);
            super::release_window(window_id);
            assert_eq!(super::retained_window_count_for_test(), 0);
            assert_eq!(
                terminate_calls.get(),
                1,
                "closing the final Window with no TrayIcon must trigger exit once"
            );
        }

        // 3. Explicit application::exit() drains both retained TrayIcons and Windows before exiting.
        {
            super::reset_window_lifecycle_test_state();
            let _guard = Guard;
            let terminate_calls = Rc::new(Cell::new(0usize));
            let terminate_calls_hook = Rc::clone(&terminate_calls);
            super::TERMINATE_HOOK.with(|slot| {
                *slot.borrow_mut() = Some(Rc::new(move || {
                    terminate_calls_hook.set(terminate_calls_hook.get() + 1);
                }));
            });

            let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            let factory = Rc::new(RetainingFactory {
                names: RefCell::new(vec!["tray1"]),
                peers: RefCell::new(Vec::new()),
                log: Rc::clone(&log),
            });
            register_native_peer_factory(Rc::clone(&factory) as Rc<dyn NativePeerFactory>);

            let tray = TrayIcon::new();
            tray.show();
            let window: Rc<dyn elwindui_core::ui::WindowExt> = elwindui_core::ui::Window::new();
            let _ = super::retain_window_for_unit_test(window);

            super::exit();
            assert_eq!(super::retained_window_count_for_test(), 0);
            assert_eq!(
                *log.borrow(),
                vec!["tray1:peer_close", "tray1:retention_release"]
            );
            assert_eq!(
                terminate_calls.get(),
                1,
                "application::exit() must trigger exit once after draining trays and windows"
            );
        }
    }
}
