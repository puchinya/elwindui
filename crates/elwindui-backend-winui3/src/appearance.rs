//! Native light/dark appearance (`theme_environment_spec.md` §6a, Issue #370).
//!
//! The application environment's `appearance` is applied as `FrameworkElement.RequestedTheme` to
//! every registered theme root: each window's root content and each windowed popup's child (a
//! `Popup` outside the visual tree does not inherit its owner's theme). Menu flyouts and tooltips
//! forward their placement target's theme themselves, so they need no root of their own.
//!
//! Only `RequestedTheme` is set; this never changes visual-tree structure.

use crate::bindings::Microsoft::UI::Xaml::{ElementTheme, FrameworkElement};
use elwindui_core::reactive::Subscription;
use elwindui_core::theme::Appearance;
use std::cell::{Cell, RefCell};
use windows::core::{Interface, Weak};

thread_local! {
    static CURRENT: Cell<Appearance> = const { Cell::new(Appearance::System) };
    static ROOTS: RefCell<Vec<Weak<FrameworkElement>>> = const { RefCell::new(Vec::new()) };
    static SUBSCRIPTION: RefCell<Option<Subscription>> = const { RefCell::new(None) };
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

/// Starts following the application environment's `appearance`. Idempotent.
pub(crate) fn install() {
    if SUBSCRIPTION.with_borrow(Option::is_some) {
        return;
    }
    let subscription =
        elwindui_core::theme::observe_application_appearance(std::rc::Rc::new(apply_all));
    SUBSCRIPTION.set(Some(subscription));
}

/// Stops following the application environment and forgets every root.
pub(crate) fn uninstall() {
    let subscription = SUBSCRIPTION.take();
    drop(subscription);
    ROOTS.with_borrow_mut(Vec::clear);
}

/// Registers `root` as a theme root and gives it the current appearance immediately.
pub(crate) fn register_root(root: &impl Interface) {
    let Ok(element) = root.cast::<FrameworkElement>() else {
        return;
    };
    apply(&element, CURRENT.get());
    if let Ok(weak) = element.downgrade() {
        ROOTS.with_borrow_mut(|roots| {
            roots.retain(|root| root.upgrade().is_some());
            roots.push(weak);
        });
    }
}

fn apply(element: &FrameworkElement, appearance: Appearance) {
    let current = element.RequestedTheme().ok();
    if let Some(theme) = target_theme(appearance, current, os_prefers_dark) {
        let _ = element.SetRequestedTheme(theme);
    }
}

/// The `RequestedTheme` to write for `appearance` on an element whose current value is `current`,
/// or `None` to leave it untouched.
///
/// `System` never writes to an element still at `Default`, so an unthemed app gets no local value.
/// Returning a forced element to `Default` does not make WinUI re-resolve its theme resources (Windows
/// host E2E NAT-07, PR #372), so a forced element is given the concrete theme matching the OS app
/// mode instead.
fn target_theme(
    appearance: Appearance,
    current: Option<ElementTheme>,
    os_prefers_dark: impl Fn() -> Option<bool>,
) -> Option<ElementTheme> {
    let wanted = match appearance {
        Appearance::System => match current {
            None | Some(ElementTheme::Default) => return None,
            Some(_) => match os_prefers_dark() {
                Some(true) => ElementTheme::Dark,
                Some(false) => ElementTheme::Light,
                None => ElementTheme::Default,
            },
        },
        forced => element_theme(forced),
    };
    (current != Some(wanted)).then_some(wanted)
}

/// Whether the OS app mode is dark, read from the system background color.
fn os_prefers_dark() -> Option<bool> {
    let settings = windows::UI::ViewManagement::UISettings::new().ok()?;
    let background = settings
        .GetColorValue(windows::UI::ViewManagement::UIColorType::Background)
        .ok()?;
    let luminance = u32::from(background.R) + u32::from(background.G) + u32::from(background.B);
    Some(luminance < 3 * 128)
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
    fn system_leaves_an_unforced_element_alone() {
        let never = || -> Option<bool> { panic!("the OS mode must not be queried") };
        assert_eq!(
            target_theme(Appearance::System, Some(ElementTheme::Default), never),
            None
        );
        assert_eq!(target_theme(Appearance::System, None, never), None);
    }

    #[test]
    fn system_restores_a_forced_element_to_the_os_mode() {
        let dark_os = || Some(true);
        let light_os = || Some(false);
        assert_eq!(
            target_theme(Appearance::System, Some(ElementTheme::Light), dark_os),
            Some(ElementTheme::Dark)
        );
        assert_eq!(
            target_theme(Appearance::System, Some(ElementTheme::Dark), light_os),
            Some(ElementTheme::Light)
        );
        // Already matching the OS mode: nothing to write.
        assert_eq!(
            target_theme(Appearance::System, Some(ElementTheme::Dark), dark_os),
            None
        );
        // Unknown OS mode: fall back to Default.
        assert_eq!(
            target_theme(Appearance::System, Some(ElementTheme::Light), || None),
            Some(ElementTheme::Default)
        );
    }

    #[test]
    fn forced_appearances_write_only_on_change() {
        let never = || -> Option<bool> { panic!("the OS mode must not be queried") };
        assert_eq!(
            target_theme(Appearance::Light, Some(ElementTheme::Default), never),
            Some(ElementTheme::Light)
        );
        assert_eq!(
            target_theme(Appearance::Dark, Some(ElementTheme::Dark), never),
            None
        );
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
