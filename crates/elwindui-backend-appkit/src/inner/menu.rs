//! `NSMenu`/`NSMenuItem` for both the app menu bar and context menus, plus the target/action
//! trampoline that turns a menu selection into a routed event.

use crate::ffi::mtm;
use elwindui_core::graphics::{IconSource, ImageSource, SystemIcon};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, DefinedClass, Message, define_class, msg_send, sel};
use objc2_app_kit::{NSEventModifierFlags, NSImage, NSMenu, NSMenuItem};
use objc2_foundation::{
    NSObjectProtocol, NSOperatingSystemVersion, NSProcessInfo, NSSize, NSString,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// See docs/specs/ui_spec.md#menu. A single application-wide `NSMenu` (top menu bar
/// item / `File`, `Edit`, ...) entry — composed by the menu item peer (`native_ui::menu`).
#[derive(Clone)]
pub(crate) struct InnerMenuItem {
    ns: Retained<NSMenuItem>,
    target_storage: Rc<RefCell<Option<Retained<MenuItemTarget>>>>,
    /// Semantic `MenuItem.icon` state, kept alongside the native `NSMenuItem.image` it drives
    /// (§2.8 of `docs/design/runtime/icon_source_design.md`) — shared across `Clone`s of this
    /// `InnerMenuItem` so every handle observes the same latest value.
    icon: Rc<RefCell<Option<IconSource>>>,
}

impl InnerMenuItem {
    pub(crate) fn new() -> Self {
        let m = mtm();
        let ns = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                m.alloc::<NSMenuItem>(),
                &NSString::from_str(""),
                None,
                &NSString::from_str(""),
            )
        };
        Self {
            ns,
            target_storage: Rc::new(RefCell::new(None)),
            icon: Rc::new(RefCell::new(None)),
        }
    }

    /// A real `NSMenuItem.title` setter — construction takes no title argument, so this is the
    /// only way a menu item's title is ever actually set.
    pub(crate) fn set_text(&self, text: &str) {
        self.ns.setTitle(&NSString::from_str(text));
    }

    pub(crate) fn set_enabled(&self, enabled: bool) {
        self.ns.setEnabled(enabled);
    }

    /// Applies the `docs/specs/ui_spec.md` `MenuItem.shortcut` grammar (Issue #306): a parsed
    /// shortcut sets the lowercase key as `keyEquivalent` and its modifiers as
    /// `keyEquivalentModifierMask`; anything unsupported (or `""`) installs no accelerator, and an
    /// `NSMenuItem` cannot show arbitrary text in its shortcut column, so nothing is shown either.
    pub(crate) fn set_shortcut(&self, shortcut: &str) {
        let (key, mask) = match parse_shortcut(shortcut) {
            Some(parsed) => (parsed.key.to_string(), parsed.modifiers),
            None => (String::new(), NSEventModifierFlags::Command),
        };
        self.ns.setKeyEquivalentModifierMask(mask);
        self.ns.setKeyEquivalent(&NSString::from_str(&key));
    }

    /// Installs the activation callback, or with `None` detaches the target entirely.
    pub(crate) fn set_on_select(&self, callback: Option<Box<dyn Fn()>>) {
        let Some(callback) = callback else {
            unsafe {
                self.ns.setTarget(None);
                self.ns.setAction(None);
            }
            *self.target_storage.borrow_mut() = None;
            return;
        };
        let target = MenuItemTarget::new(MenuItemTargetIvars { callback });
        unsafe {
            self.ns.setTarget(Some(&target));
            self.ns.setAction(Some(sel!(perform:)));
        }
        *self.target_storage.borrow_mut() = Some(target);
    }

    /// Ordering per `icon_source_design.md` §7: semantic state first, then the live native
    /// reflection — a failed conversion (§2.11) only omits `NSMenuItem.image`, it never rolls
    /// back the semantic state or touches title/enabled/shortcut/target.
    pub(crate) fn set_icon(&self, icon: Option<IconSource>) {
        *self.icon.borrow_mut() = icon.clone();
        let native_image = icon.and_then(|icon| icon_source_to_nsimage(&icon));
        self.ns.setImage(native_image.as_deref());
    }
}

/// 16pt is this Issue's fixed native menu icon size (§2.10 of `icon_source_design.md`); the
/// backing bitmap is rasterized at 2x that so the image stays crisp on Retina displays.
const MENU_ICON_POINT_SIZE: f64 = 16.0;
const MENU_ICON_PIXEL_SIZE: usize = 32;

fn icon_source_to_nsimage(icon: &IconSource) -> Option<Retained<NSImage>> {
    icon_source_to_nsimage_sized(icon, MENU_ICON_POINT_SIZE, MENU_ICON_PIXEL_SIZE, false)
}

/// Converts an [`IconSource`] to an `NSImage` at the requested logical point / backing pixel size.
///
/// Reuses the crate's existing SF Symbol and raster/vector decode paths so menu items and
/// `TrayIcon` share one icon conversion pipeline (`docs/design/runtime/tray_icon_design.md` §5).
/// When `template_system_icon` is `true`, `IconSource::System` images are marked as AppKit template
/// images so they automatically adapt to light/dark menu bars.
pub(crate) fn icon_source_to_nsimage_sized(
    icon: &IconSource,
    point_size: f64,
    pixel_size: usize,
    template_system_icon: bool,
) -> Option<Retained<NSImage>> {
    match icon {
        IconSource::System(system_icon) => {
            let image = system_icon_nsimage(*system_icon)?;
            if template_system_icon {
                image.setTemplate(true);
            }
            Some(image)
        }
        IconSource::Image(source) => user_image_nsimage_sized(source, point_size, pixel_size),
    }
}

/// Exact mapping fixed by `docs/design/runtime/icon_source_design.md` §2 — every `SystemIcon`
/// variant maps to exactly one SF Symbol name, no wildcard/typo fallback. The `_` arm exists only
/// because `SystemIcon` is `#[non_exhaustive]` (required by the compiler for a match in a
/// downstream crate); it can never fire for any variant that exists today; a variant added to
/// `SystemIcon` without a matching arm here is exactly the "mapping completeness" defect
/// §2.11/§8.9 call out, so it panics loudly instead of silently omitting the icon.
fn sf_symbol_name(icon: SystemIcon) -> &'static str {
    match icon {
        SystemIcon::Add => "plus",
        SystemIcon::Remove => "minus",
        SystemIcon::Delete => "trash",
        SystemIcon::Edit => "pencil",
        SystemIcon::Copy => "doc.on.doc",
        SystemIcon::Cut => "scissors",
        SystemIcon::Paste => "doc.on.clipboard",
        SystemIcon::Undo => "arrow.uturn.backward",
        SystemIcon::Redo => "arrow.uturn.forward",
        SystemIcon::Search => "magnifyingglass",
        SystemIcon::Settings => "gearshape",
        SystemIcon::Refresh => "arrow.clockwise",
        _ => unreachable!("SystemIcon variant not mapped to an SF Symbol name in sf_symbol_name"),
    }
}

/// Minimum macOS version SF Symbols require — `NSImage(systemSymbolName:
/// accessibilityDescription:)` was introduced in macOS 11.0.
const SF_SYMBOL_MIN_MACOS_VERSION: NSOperatingSystemVersion = NSOperatingSystemVersion {
    majorVersion: 11,
    minorVersion: 0,
    patchVersion: 0,
};

/// Pure lexicographic (major, minor, patch) version comparison, factored out of
/// `supports_sf_symbols` below so the actual decision logic can be unit tested without depending
/// on the real running OS (§9.10 of the PR #171 delta remediation contract).
fn version_at_least(version: NSOperatingSystemVersion, minimum: NSOperatingSystemVersion) -> bool {
    (
        version.majorVersion,
        version.minorVersion,
        version.patchVersion,
    ) >= (
        minimum.majorVersion,
        minimum.minorVersion,
        minimum.patchVersion,
    )
}

/// `objc2_app_kit`'s binding for `imageWithSystemSymbolName:accessibilityDescription:` is
/// compiled in unconditionally regardless of the running OS, so calling it on an OS that predates
/// the selector's introduction would send an unrecognized selector to `NSImage`'s class object —
/// undefined Objective-C runtime behavior (typically a crash), not a graceful `None` (PR #171
/// delta remediation §5 — a runtime `respondsToSelector:` probe on the class object was tried
/// here first and empirically found unreliable: it reported `false` even on this machine's
/// current macOS, well past 11.0, while the guarded call itself succeeded immediately afterward.
/// This `NSProcessInfo`-based version comparison replaces it, since it does not depend on that
/// probe at all).
fn supports_sf_symbols() -> bool {
    version_at_least(
        NSProcessInfo::processInfo().operatingSystemVersion(),
        SF_SYMBOL_MIN_MACOS_VERSION,
    )
}

/// A lookup failure (old OS, or — on a supported OS — a symbol name it doesn't recognize) simply
/// omits the icon (§2.11) rather than panicking.
fn system_icon_nsimage(icon: SystemIcon) -> Option<Retained<NSImage>> {
    if !supports_sf_symbols() {
        return None;
    }
    NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(sf_symbol_name(icon)),
        None,
    )
}

/// Reuses the crate's existing raster/vector decode paths (`render::resolve_cgimage`,
/// `render::rasterize_vector_image_to_cgimage`) rather than a new decoder (§3.7) — a decode/
/// rasterize failure returns `None` here, which `set_icon` above turns into "no icon, item
/// otherwise unaffected" per §2.11. The cache each call builds is intentionally scoped to that one
/// call: menu icons are set rarely (not once per frame), so there is nothing worth keeping an
/// unbounded process-lifetime cache alive for (§6.11).
fn user_image_nsimage_sized(
    source: &ImageSource,
    point_size: f64,
    pixel_size: usize,
) -> Option<Retained<NSImage>> {
    let cg_image = match source {
        ImageSource::Raster(bitmap) => {
            let mut cache = HashMap::new();
            crate::render::resolve_cgimage(bitmap, &mut cache)?
        }
        ImageSource::Vector(vector) => {
            let mut cache = HashMap::new();
            crate::render::rasterize_vector_image_to_cgimage(
                vector,
                vector.view_box(),
                pixel_size,
                pixel_size,
                &mut cache,
            )?
        }
    };
    Some(NSImage::initWithCGImage_size(
        NSImage::alloc(),
        &cg_image,
        NSSize::new(point_size, point_size),
    ))
}

struct MenuItemTargetIvars {
    callback: Box<dyn Fn()>,
}

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[ivars = MenuItemTargetIvars]
    struct MenuItemTarget;

    unsafe impl NSObjectProtocol for MenuItemTarget {}

    impl MenuItemTarget {
        #[unsafe(method(perform:))]
        fn perform(&self, _sender: &AnyObject) {
            // The callback may replace or clear this very target (#316): keep it alive for the
            // whole call.
            let _in_flight: Retained<Self> = self.retain();
            (self.ivars().callback)();
        }
    }
);

impl MenuItemTarget {
    fn new(ivars: MenuItemTargetIvars) -> Retained<Self> {
        let this = Self::alloc().set_ivars(ivars);
        unsafe { msg_send![super(this), init] }
    }
}

/// A dropdown attached to a `MenuBarItem` (or, per 付録M, a right-click context menu — not used
/// that way here, but the same type covers both) — composed by the menu peer (`native_ui::menu`).
#[derive(Clone)]
pub(crate) struct InnerMenu {
    ns: Retained<NSMenu>,
}

impl InnerMenu {
    pub(crate) fn new() -> Self {
        let m = mtm();
        let ns = NSMenu::initWithTitle(m.alloc::<NSMenu>(), &NSString::from_str(""));
        // Context-menu items carry their explicit capability state from DockItem. AppKit's
        // default auto-enabling asks the responder chain to validate the custom `perform:` target
        // and disables every item because that target intentionally exposes no validation method.
        // Keep the explicit `setEnabled` value authoritative for both context and regular menus.
        ns.setAutoenablesItems(false);
        Self { ns }
    }

    pub(crate) fn add_item(&self, item: &InnerMenuItem) {
        self.ns.addItem(&item.ns);
    }
    pub(crate) fn remove_item(&self, item: &InnerMenuItem) {
        self.ns.removeItem(&item.ns);
    }
    pub(crate) fn ns(&self) -> Retained<NSMenu> {
        self.ns.clone()
    }
}

/// One top-level entry in the menu bar (e.g. "File"), holding its dropdown `InnerMenu` — composed
/// by the menu bar item peer (`native_ui::menu`).
#[derive(Clone)]
pub(crate) struct InnerMenuBarItem {
    ns: Retained<NSMenuItem>,
}

impl InnerMenuBarItem {
    pub(crate) fn new() -> Self {
        let m = mtm();
        let ns = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                m.alloc::<NSMenuItem>(),
                &NSString::from_str(""),
                None,
                &NSString::from_str(""),
            )
        };
        Self { ns }
    }

    pub(crate) fn set_text(&self, text: &str) {
        self.ns.setTitle(&NSString::from_str(text));
    }
    /// Replacing or clearing detaches the previous `NSMenu`.
    pub(crate) fn set_submenu(&self, submenu: Option<&InnerMenu>) {
        self.ns.setSubmenu(submenu.map(|submenu| &*submenu.ns));
    }
}

/// A whole top menu bar of a `Window` or `ApplicationMenu`, composed by the menu bar peer
/// (`native_ui::menu`) and displayed by `inner::main_menu`.
#[derive(Clone)]
pub(crate) struct InnerMenuBar {
    pub(crate) ns: Retained<NSMenu>,
}

impl InnerMenuBar {
    pub(crate) fn new() -> Self {
        let m = mtm();
        let ns = NSMenu::initWithTitle(m.alloc::<NSMenu>(), &NSString::from_str(""));

        // macOS convention: `mainMenu`'s *first* item is always displayed as the bold app name
        // (whatever title it's given is ignored/overridden by the OS) and its submenu is "the app
        // menu". Without one, the DSL's first real top-level item (e.g. "File") gets silently
        // absorbed into that slot instead of showing up as its own menu — so this app-menu slot,
        // with at minimum a working Quit item, is provided here rather than asked of the DSL
        // author, since it's a platform detail of `NSApp.mainMenu`, not something 付録X's
        // `MenuBar`/`MenuBarItem` DSL shape should need to know about.
        let app_menu_item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                m.alloc::<NSMenuItem>(),
                &NSString::from_str(""),
                None,
                &NSString::from_str(""),
            )
        };
        let app_menu = NSMenu::initWithTitle(m.alloc::<NSMenu>(), &NSString::from_str(""));
        let quit_item = unsafe {
            // No target: leaving it nil dispatches through the responder chain to
            // `NSApplication`, which implements `terminate:` itself — the standard way to wire a
            // Quit item without the app needing to be its own `NSApplicationDelegate`.
            NSMenuItem::initWithTitle_action_keyEquivalent(
                m.alloc::<NSMenuItem>(),
                &NSString::from_str("Quit"),
                Some(sel!(terminate:)),
                &NSString::from_str("q"),
            )
        };
        app_menu.addItem(&quit_item);
        app_menu_item.setSubmenu(Some(&app_menu));
        ns.addItem(&app_menu_item);
        Self { ns }
    }

    pub(crate) fn add_item(&self, item: &InnerMenuBarItem) {
        self.ns.addItem(&item.ns);
    }
    pub(crate) fn remove_item(&self, item: &InnerMenuBarItem) {
        self.ns.removeItem(&item.ns);
    }
}

/// A `MenuItem.shortcut` the grammar accepts: modifiers plus one lowercase ASCII letter or digit.
#[derive(Debug, PartialEq, Eq)]
struct ParsedShortcut {
    modifiers: NSEventModifierFlags,
    key: char,
}

/// `docs/specs/ui_spec.md` `MenuItem.shortcut` grammar, as realized on macOS — the same grammar as
/// WinUI3's `parse_shortcut`:
///
/// - a single ASCII letter or digit (`"s"`) is the platform primary modifier plus that key — Cmd
///   here, Ctrl on Windows;
/// - otherwise `Modifier+...+Key`, case-insensitive, where each modifier is `Cmd`/`Command`/`Ctrl`/
///   `Control` (all the primary modifier, Cmd on macOS), `Shift`, or `Alt`/`Option`, and `Key` is a
///   single ASCII letter or digit.
///
/// Anything else (unknown modifier, multi-character key, empty part) is unsupported: `None`. The
/// key is lowercase because AppKit reads an uppercase `keyEquivalent` as an implicit Shift; Shift
/// is expressed only through the modifier mask.
fn parse_shortcut(shortcut: &str) -> Option<ParsedShortcut> {
    let parts: Vec<&str> = shortcut.split('+').map(str::trim).collect();
    let (key_part, modifier_parts) = parts.split_last()?;
    let mut key_chars = key_part.chars();
    let key = key_chars.next()?;
    if key_chars.next().is_some() || !key.is_ascii_alphanumeric() {
        return None;
    }
    let mut modifiers = NSEventModifierFlags::empty();
    if modifier_parts.is_empty() {
        modifiers = NSEventModifierFlags::Command;
    }
    for part in modifier_parts {
        modifiers |= match part.to_ascii_lowercase().as_str() {
            "cmd" | "command" | "ctrl" | "control" => NSEventModifierFlags::Command,
            "shift" => NSEventModifierFlags::Shift,
            "alt" | "option" => NSEventModifierFlags::Option,
            _ => return None,
        };
    }
    Some(ParsedShortcut {
        modifiers,
        key: key.to_ascii_lowercase(),
    })
}

#[cfg(test)]
mod shortcut_tests {
    use super::{ParsedShortcut, parse_shortcut};
    use objc2_app_kit::NSEventModifierFlags as M;

    fn parsed(modifiers: M, key: char) -> Option<ParsedShortcut> {
        Some(ParsedShortcut { modifiers, key })
    }

    #[test]
    fn the_grammar_maps_to_appkit_modifiers_and_a_lowercase_key() {
        assert_eq!(parse_shortcut("s"), parsed(M::Command, 's'));
        assert_eq!(parse_shortcut("S"), parsed(M::Command, 's'));
        assert_eq!(parse_shortcut("7"), parsed(M::Command, '7'));
        assert_eq!(parse_shortcut("Cmd+S"), parsed(M::Command, 's'));
        assert_eq!(parse_shortcut("ctrl+x"), parsed(M::Command, 'x'));
        assert_eq!(
            parse_shortcut("Command+Shift+S"),
            parsed(M::Command | M::Shift, 's')
        );
        assert_eq!(parse_shortcut("Alt+1"), parsed(M::Option, '1'));
        assert_eq!(
            parse_shortcut("Option+Shift+z"),
            parsed(M::Option | M::Shift, 'z')
        );
        assert_eq!(
            parse_shortcut(" Cmd + Shift + S "),
            parsed(M::Command | M::Shift, 's')
        );
    }

    #[test]
    fn anything_else_is_unsupported() {
        for unsupported in [
            "",
            "F5",
            "Cmd+F5",
            "Cmd+Foo",
            "Hyper+S",
            "Cmd+",
            "+S",
            "Cmd++S",
            "Cmd+Shift",
            "Cmd+-",
            "é",
            "Cmd+é",
        ] {
            assert_eq!(parse_shortcut(unsupported), None, "{unsupported:?}");
        }
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;

    /// §8.9: every `SystemIcon` variant maps to exactly one SF Symbol name, matching
    /// `docs/design/runtime/icon_source_design.md` §2's table exactly, no variant omitted. Pure
    /// logic only (no `NSMenuItem`/`NSImage` construction, so no main-thread requirement) —
    /// runtime `NSMenuItem.image` set/replace/clear coverage lives in the `controls-demo` AppKit
    /// runtime check instead, since `MainThreadMarker` is unavailable inside `cargo test`'s
    /// worker threads (§8.10's own escape hatch).
    #[test]
    fn every_system_icon_variant_maps_to_its_documented_sf_symbol_name() {
        let expected: &[(SystemIcon, &str)] = &[
            (SystemIcon::Add, "plus"),
            (SystemIcon::Remove, "minus"),
            (SystemIcon::Delete, "trash"),
            (SystemIcon::Edit, "pencil"),
            (SystemIcon::Copy, "doc.on.doc"),
            (SystemIcon::Cut, "scissors"),
            (SystemIcon::Paste, "doc.on.clipboard"),
            (SystemIcon::Undo, "arrow.uturn.backward"),
            (SystemIcon::Redo, "arrow.uturn.forward"),
            (SystemIcon::Search, "magnifyingglass"),
            (SystemIcon::Settings, "gearshape"),
            (SystemIcon::Refresh, "arrow.clockwise"),
        ];
        assert_eq!(expected.len(), 12, "must cover every SystemIcon variant");
        for (icon, symbol_name) in expected {
            assert_eq!(
                sf_symbol_name(*icon),
                *symbol_name,
                "{icon:?} must map to SF Symbol {symbol_name:?}"
            );
        }
    }

    /// §9.10 of the PR #171 delta remediation contract: the pure OS-version decision logic
    /// `supports_sf_symbols` relies on, exercised directly rather than by invoking an unavailable
    /// selector — no `NSMenuItem`/`NSImage` construction, no main-thread requirement.
    #[test]
    fn version_at_least_matches_the_documented_sf_symbol_threshold_cases() {
        let v = |major: isize, minor: isize, patch: isize| NSOperatingSystemVersion {
            majorVersion: major,
            minorVersion: minor,
            patchVersion: patch,
        };
        // 10.x -> false
        assert!(!version_at_least(v(10, 15, 7), SF_SYMBOL_MIN_MACOS_VERSION));
        assert!(!version_at_least(
            v(10, 999, 999),
            SF_SYMBOL_MIN_MACOS_VERSION
        ));
        // 11.x -> true (including the exact threshold)
        assert!(version_at_least(v(11, 0, 0), SF_SYMBOL_MIN_MACOS_VERSION));
        assert!(version_at_least(v(11, 3, 1), SF_SYMBOL_MIN_MACOS_VERSION));
        // newer -> true
        assert!(version_at_least(v(14, 4, 1), SF_SYMBOL_MIN_MACOS_VERSION));
        assert!(version_at_least(v(26, 6, 2), SF_SYMBOL_MIN_MACOS_VERSION));
    }
}
