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
    static ACTIVATION_POLICY: std::cell::Cell<ActivationPolicy> =
        const { std::cell::Cell::new(ActivationPolicy::Regular) };
    static EXITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    #[cfg(test)]
    static RELEASE_WINDOW_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    #[cfg(test)]
    static RELEASE_TRAY_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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
    fn elwindui_winui3_native_abi_v3();
    fn elwindui_winui3_run(startup: extern "C" fn());
}

/// The C ABI entry point `cpp/app_host.cpp`'s `App::OnLaunched` calls, once, after
/// `Application.Resources` already has `XamlControlsResources` merged in and before any
/// `Window`/control is constructed. Installs the task executor (needs a live `DispatcherQueue`,
/// which only exists once `Microsoft.UI.Xaml.Application::Start` has actually started running —
/// same requirement the old pure-Rust callback had), then runs the user's `startup`.
extern "C" fn startup_trampoline() {
    trace_startup_phase("application_callback");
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
    if EXITING.with(std::cell::Cell::get) {
        return;
    }
    let is_empty = WINDOWS.with(|windows| windows.borrow().is_empty())
        && TRAYS.with(|trays| trays.borrow().is_empty());
    if is_empty {
        crate::appearance::uninstall();
        if let Ok(app) = bindings::Microsoft::UI::Xaml::Application::Current() {
            let _ = app.Exit();
        }
    }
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

/// Cleanly closes every retained `TrayIcon` and `Window` (removing all `Shell_NotifyIconW`
/// entries so no ghost icons remain) and exits the WinUI 3 application loop.
pub fn exit() {
    if EXITING.with(|flag| flag.replace(true)) {
        return;
    }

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
                // peer:close` and release this tray cleanly; do not force-remove or exit yet.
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

    let has_pending_trays = TRAYS.with(|trays| !trays.borrow().is_empty());
    if has_pending_trays {
        // Re-arm `exit_if_idle()` so `release_tray_icon` exits once the deferred tray finishes
        // unwinding its popup and releasing retention.
        EXITING.with(|flag| flag.set(false));
    } else {
        crate::appearance::uninstall();
        if let Ok(app) = bindings::Microsoft::UI::Xaml::Application::Current() {
            let _ = app.Exit();
        }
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
    WINDOWS.with(|windows| {
        assert!(
            windows.borrow().is_empty(),
            "window lifecycle test must start without retained windows"
        );
    });
    RELEASE_WINDOW_CALLS.with(|calls| calls.set(0));
}

#[cfg(test)]
pub(crate) fn retained_window_count_for_test() -> usize {
    WINDOWS.with(|windows| windows.borrow().len())
}

#[cfg(test)]
pub(crate) fn release_window_call_count_for_test() -> usize {
    RELEASE_WINDOW_CALLS.with(std::cell::Cell::get)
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
        elwindui_winui3_native_abi_v3();
        elwindui_winui3_run(startup_trampoline);
    }
}
