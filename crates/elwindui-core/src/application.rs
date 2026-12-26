//! Application-level runtime types shared across all backends.

/// Controls process-wide desktop presence (such as the macOS Dock and app switcher).
///
/// See `docs/specs/platform_spec.md` §3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActivationPolicy {
    /// Normal desktop application shown in the macOS Dock and Cmd+Tab switcher.
    #[default]
    Regular,
    /// Accessory / tray-resident application hidden from the macOS Dock and app switcher.
    ///
    /// Tray icons, tray menus, tray popups, and explicitly opened windows remain usable.
    /// On Windows, where taskbar presence is per-window (zero open windows and
    /// `IsShownInSwitchers = false` tray popups already omit taskbar entries), setting this
    /// policy records the state cleanly with no platform error.
    Accessory,
}
