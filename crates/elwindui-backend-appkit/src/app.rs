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
    static ACTIVATION_POLICY: Cell<ActivationPolicy> = const { Cell::new(ActivationPolicy::Regular) };
    static APP_LOOP_RUNNING: Cell<bool> = const { Cell::new(false) };
    #[cfg(test)]
    static RELEASE_WINDOW_CALLS: Cell<usize> = const { Cell::new(0) };
    #[cfg(test)]
    static RELEASE_TRAY_CALLS: Cell<usize> = const { Cell::new(0) };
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

    let should_terminate = WINDOWS.with(|windows| windows.borrow().is_empty())
        && TRAYS.with(|trays| trays.borrow().is_empty())
        && APP_LOOP_RUNNING.with(Cell::get);
    if should_terminate {
        APP_LOOP_RUNNING.with(|running| running.set(false));
        NSApplication::sharedApplication(mtm()).terminate(None);
    }
}

/// Cleanly closes every retained `TrayIcon` and `Window` (disposing all native status items so no
/// ghost icons remain) and terminates the AppKit application loop.
pub fn exit() {
    // Prevent individual close callbacks from terminating mid-drain before every tray item and
    // window has been torn down.
    let was_running = APP_LOOP_RUNNING.with(|running| running.replace(false));

    let mut deferred_tray_ids = Vec::new();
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
            if tray.as_ui_element().__has_pending_close() {
                // In-flight popup unwind will finish `popup:on_unmount -> tray:on_unmount ->
                // peer:close` and release this tray cleanly; do not force-remove or terminate yet.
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

    let has_pending_trays = TRAYS.with(|trays| !trays.borrow().is_empty());
    if has_pending_trays {
        // Restore `APP_LOOP_RUNNING` so `release_tray_icon` terminates the app once the final
        // deferred tray finishes unwinding its popup and releasing retention.
        if was_running {
            APP_LOOP_RUNNING.with(|running| running.set(true));
        }
    } else if was_running {
        NSApplication::sharedApplication(mtm()).terminate(None);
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
}

pub(crate) fn should_terminate_after_last_window_closed_policy() -> bool {
    TRAYS.with(|trays| trays.borrow().is_empty())
}

#[cfg(test)]
pub(crate) fn reset_window_lifecycle_test_state() {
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
