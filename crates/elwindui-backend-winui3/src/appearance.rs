//! Native light/dark appearance (`theme_environment_spec.md` §6a, Issue #370).
//!
//! The application environment's `appearance` is applied as `FrameworkElement.RequestedTheme` to
//! every registered theme root: each window's root content and each windowed popup's child (a
//! `Popup` outside the visual tree does not inherit its owner's theme). Menu flyouts and tooltips
//! forward their placement target's theme themselves, so they need no root of their own.
//!
//! Only `RequestedTheme` is set; this never changes visual-tree structure.
//!
//! It also provides `platform_prefers_dark()`: the effective appearance is the forced
//! `appearance`, or the OS app mode under `System`. Self-drawn chrome is told about every change,
//! whether `appearance` changed or the OS app mode changed (`UISettings::ColorValuesChanged`,
//! raised on a worker thread and marshalled back through the UI thread's `DispatcherQueue`).

use crate::bindings::Microsoft::UI::Xaml::{ElementTheme, FrameworkElement};
use elwindui_core::reactive::Subscription;
use elwindui_core::theme::Appearance;
use std::cell::{Cell, RefCell};
use windows::core::{Interface, Weak};

thread_local! {
    static CURRENT: Cell<Appearance> = const { Cell::new(Appearance::System) };
    static ROOTS: RefCell<Vec<Weak<FrameworkElement>>> = const { RefCell::new(Vec::new()) };
    static SUBSCRIPTION: RefCell<Option<Subscription>> = const { RefCell::new(None) };
    static OS_WATCH: RefCell<Option<OsWatch>> = const { RefCell::new(None) };
}

/// The live `UISettings` whose `ColorValuesChanged` reports OS app-mode changes, and its token.
struct OsWatch {
    settings: windows::UI::ViewManagement::UISettings,
    token: i64,
}

/// The `RequestedTheme` for `appearance`. `System` maps to `Default`, which inherits the
/// application/system theme exactly like an element with no local value.
pub(crate) fn element_theme(appearance: Appearance) -> ElementTheme {
    match appearance {
        Appearance::System => ElementTheme::Default,
        Appearance::Light => ElementTheme::Light,
        Appearance::Dark => ElementTheme::Dark,
    }
}

/// Whether the effective appearance is dark: the forced value, or the OS app mode (`os_dark`)
/// under `System`.
fn effective_dark(appearance: Appearance, os_dark: Option<bool>) -> Option<bool> {
    match appearance {
        Appearance::System => os_dark,
        Appearance::Light => Some(false),
        Appearance::Dark => Some(true),
    }
}

/// Whether the OS app mode is dark, read from the system background color.
fn os_prefers_dark() -> Option<bool> {
    let settings = windows::UI::ViewManagement::UISettings::new().ok()?;
    let background = settings
        .GetColorValue(windows::UI::ViewManagement::UIColorType::Background)
        .ok()?;
    let sum = u32::from(background.R) + u32::from(background.G) + u32::from(background.B);
    Some(sum < 3 * 128)
}

/// Starts following the application environment's `appearance` and provides the effective
/// appearance to self-drawn chrome. Idempotent.
pub(crate) fn install() {
    if SUBSCRIPTION.with_borrow(Option::is_some) {
        return;
    }
    elwindui_core::theme::set_platform_appearance_provider(Some(std::rc::Rc::new(|| {
        effective_dark(CURRENT.get(), os_prefers_dark())
    })));
    let subscription =
        elwindui_core::theme::observe_application_appearance(std::rc::Rc::new(apply_all));
    SUBSCRIPTION.set(Some(subscription));
}

/// Stops following the application environment and the OS, and forgets every root.
pub(crate) fn uninstall() {
    let subscription = SUBSCRIPTION.take();
    drop(subscription);
    if let Some(watch) = OS_WATCH.take() {
        let _ = watch.settings.RemoveColorValuesChanged(watch.token);
    }
    ROOTS.with_borrow_mut(Vec::clear);
}

/// Starts watching the OS app mode once a UI-thread `DispatcherQueue` exists (the first window).
fn ensure_os_watch() {
    if OS_WATCH.with_borrow(Option::is_some) || SUBSCRIPTION.with_borrow(Option::is_none) {
        return;
    }
    let Ok(queue) =
        crate::bindings::Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread()
    else {
        return;
    };
    let Ok(settings) = windows::UI::ViewManagement::UISettings::new() else {
        return;
    };
    // Raised on a worker thread: touch nothing here but the queue, and publish on the UI thread.
    let handler = windows::Foundation::TypedEventHandler::new(move |_, _| {
        let _ = queue.TryEnqueue(
            &crate::bindings::Microsoft::UI::Dispatching::DispatcherQueueHandler::new(|| {
                if SUBSCRIPTION.with_borrow(Option::is_some) {
                    elwindui_core::theme::notify_platform_appearance_changed();
                }
                Ok(())
            }),
        );
        Ok(())
    });
    if let Ok(token) = settings.ColorValuesChanged(&handler) {
        OS_WATCH.set(Some(OsWatch { settings, token }));
    }
}

/// Registers `root` as a theme root and gives it the current appearance immediately.
pub(crate) fn register_root(root: &impl Interface) {
    let Ok(element) = root.cast::<FrameworkElement>() else {
        return;
    };
    ensure_os_watch();
    apply(&element, CURRENT.get());
    if let Ok(weak) = element.downgrade() {
        ROOTS.with_borrow_mut(|roots| {
            roots.retain(|root| root.upgrade().is_some());
            roots.push(weak);
        });
    }
}

fn apply(element: &FrameworkElement, appearance: Appearance) {
    let theme = element_theme(appearance);
    if element.RequestedTheme().ok() != Some(theme) {
        let _ = element.SetRequestedTheme(theme);
    }
}

fn apply_all(appearance: Appearance) {
    CURRENT.set(appearance);
    // Upgrade first and release the borrow: setting `RequestedTheme` raises `ActualThemeChanged`
    // synchronously, and a handler may register another root.
    let live: Vec<FrameworkElement> = ROOTS.with_borrow_mut(|roots| {
        roots.retain(|root| root.upgrade().is_some());
        roots.iter().filter_map(Weak::upgrade).collect()
    });
    apply_until_superseded(&live, appearance, || CURRENT.get(), apply);
    // Self-drawn chrome follows the new effective appearance (a no-op when it is unchanged).
    if CURRENT.get() == appearance {
        elwindui_core::theme::notify_platform_appearance_changed();
    }
}

/// Applies `appearance` to each root in order, stopping as soon as `current()` no longer equals
/// it: a nested change raised from a root's `ActualThemeChanged` has already applied the newer
/// value to every root, and this outer pass must not overwrite it with its older value.
fn apply_until_superseded<T>(
    roots: &[T],
    appearance: Appearance,
    current: impl Fn() -> Appearance,
    apply: impl Fn(&T, Appearance),
) {
    for root in roots {
        if current() != appearance {
            return;
        }
        apply(root, appearance);
    }
}

#[cfg(test)]
pub(crate) fn current_for_test() -> Appearance {
    CURRENT.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_maps_to_element_theme() {
        assert_eq!(element_theme(Appearance::System), ElementTheme::Default);
        assert_eq!(element_theme(Appearance::Light), ElementTheme::Light);
        assert_eq!(element_theme(Appearance::Dark), ElementTheme::Dark);
    }

    #[test]
    fn effective_appearance_is_the_forced_value_or_the_os_mode() {
        assert_eq!(effective_dark(Appearance::Light, Some(true)), Some(false));
        assert_eq!(effective_dark(Appearance::Dark, Some(false)), Some(true));
        assert_eq!(effective_dark(Appearance::System, Some(true)), Some(true));
        assert_eq!(effective_dark(Appearance::System, Some(false)), Some(false));
        assert_eq!(effective_dark(Appearance::System, None), None);
    }

    #[test]
    fn an_appearance_change_publishes_the_effective_appearance() {
        use elwindui_core::theme::{AppearanceEnvironment, PlatformAppearanceKey};
        let environment = elwindui_core::environment::application_environment();
        install();
        environment.set::<AppearanceEnvironment>(Appearance::Dark);
        assert_eq!(environment.get::<PlatformAppearanceKey>(), Some(true));
        environment.set::<AppearanceEnvironment>(Appearance::Light);
        assert_eq!(environment.get::<PlatformAppearanceKey>(), Some(false));
        uninstall();
        environment.clear::<AppearanceEnvironment>();
        elwindui_core::theme::set_platform_appearance_provider(None);
    }

    #[test]
    fn a_nested_change_is_not_overwritten_by_the_outer_pass() {
        let current = Cell::new(Appearance::Light);
        let applied = RefCell::new(vec![Appearance::System; 3]);
        let apply = |index: &usize, appearance: Appearance| {
            applied.borrow_mut()[*index] = appearance;
            // Root 0's theme-change handler switches to Dark, which re-applies every root.
            if *index == 0 && appearance == Appearance::Light {
                current.set(Appearance::Dark);
                for root in 0..3 {
                    applied.borrow_mut()[root] = Appearance::Dark;
                }
            }
        };
        apply_until_superseded(&[0, 1, 2], Appearance::Light, || current.get(), apply);
        assert_eq!(*applied.borrow(), vec![Appearance::Dark; 3]);
    }

    #[test]
    fn install_follows_the_application_environment_until_uninstalled() {
        use elwindui_core::theme::AppearanceEnvironment;
        let environment = elwindui_core::environment::application_environment();
        install();
        install();
        environment.set::<AppearanceEnvironment>(Appearance::Dark);
        assert_eq!(current_for_test(), Appearance::Dark);
        uninstall();
        environment.set::<AppearanceEnvironment>(Appearance::Light);
        assert_eq!(current_for_test(), Appearance::Dark);
        environment.clear::<AppearanceEnvironment>();
    }
}
