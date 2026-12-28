//! Shared macOS surface backdrop controller for [`super::InnerWindow`] and
//! [`super::popup::InnerPopupSurface`] (Issue #405).
//!
//! Resolves [`SurfaceBackdrop`] into one of four concrete AppKit modes:
//! - `Glass`: macOS 26+ Liquid Glass (`NSGlassEffectView`), looked up dynamically at runtime via
//!   the Objective-C runtime + `NSProcessInfo.operatingSystemVersion.majorVersion >= 26` so there
//!   is no hard link dependency on macOS 26 symbols and older macOS versions cleanly fall back.
//! - `VisualEffect`: frosted vibrancy via `NSVisualEffectView` (`UnderWindowBackground` for
//!   `Window`, `Popover` with `Active` state for `Popup`).
//! - `Solid`: opaque system window background (`NSColor::windowBackgroundColor()`).
//! - `Transparent`: blur-free full alpha transparency (`NSColor::clearColor()`).

use crate::ffi::mtm;
use crate::host::TreeHost;
use elwindui_core::ui::SurfaceBackdrop;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::{
    NSAppearanceCustomization, NSAutoresizingMaskOptions, NSColor, NSResponder, NSTextView, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindow,
};
use objc2_foundation::{NSPoint, NSProcessInfo, NSRange, NSRect};
use objc2_quartz_core::kCACornerCurveContinuous;
use std::cell::{Cell, RefCell};

/// Corner radius (points) applied to borderless popup surfaces on macOS (`System`, `Glass`,
/// `Translucent`, and `Solid`).
pub(crate) const POPUP_CORNER_RADIUS: f64 = 12.0;

define_class!(
    /// Layer-backed rounded container for opaque `SurfaceBackdrop::Solid` borderless popups.
    ///
    /// Uses `wantsUpdateLayer = YES` so AppKit refreshes `layer.backgroundColor` from
    /// `NSColor::windowBackgroundColor()` under the view's current `effectiveAppearance` whenever
    /// system or forced Light/Dark appearance changes.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    pub(crate) struct SolidPopupContainerView;

    impl SolidPopupContainerView {
        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> Bool {
            Bool::YES
        }

        #[unsafe(method(updateLayer))]
        fn update_layer(&self) {
            if let Some(layer) = self.layer() {
                let appearance = self.effectiveAppearance();
                let block = block2::StackBlock::new(|| {
                    let cg_color = NSColor::windowBackgroundColor().CGColor();
                    layer.setBackgroundColor(Some(&cg_color));
                });
                appearance.performAsCurrentDrawingAppearance(&block);
                layer.setCornerRadius(POPUP_CORNER_RADIUS);
                layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
                layer.setMasksToBounds(true);
            }
        }
    }
);

fn make_solid_popup_container(frame: NSRect) -> Retained<SolidPopupContainerView> {
    let view: Retained<SolidPopupContainerView> = unsafe {
        let alloc = SolidPopupContainerView::alloc(mtm()).set_ivars(());
        msg_send![super(alloc), initWithFrame: frame]
    };
    view.setWantsLayer(true);
    view.setTranslatesAutoresizingMaskIntoConstraints(true);
    view.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    view.setNeedsDisplay(true);
    view
}

/// Objective-C `NSGlassEffectViewStyleRegular` constant (`NSGlassEffectView.h`).
const NS_GLASS_EFFECT_VIEW_STYLE_REGULAR: isize = 0;

/// Which top-level AppKit surface owns the backdrop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackdropSurfaceKind {
    Window,
    Popup,
}

/// Concrete AppKit backdrop realization selected for a [`SurfaceBackdrop`] request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppKitBackdropMode {
    /// macOS 26+ Liquid Glass (`NSGlassEffectView`).
    Glass,
    /// Frosted-glass vibrancy (`NSVisualEffectView`).
    VisualEffect,
    /// Opaque solid system window background.
    Solid,
    /// Blur-free full alpha transparency (`clearColor`).
    Transparent,
}

/// Pure OS-version predicate for macOS Liquid Glass (`NSGlassEffectView`, introduced in macOS 26).
pub(crate) fn is_macos_glass_version(major_version: isize) -> bool {
    major_version >= 26
}

/// Pure decision function mapping a public [`SurfaceBackdrop`] and runtime glass availability to
/// the concrete AppKit mode. Unit-tested independently of the host OS version.
pub(crate) fn resolve_appkit_backdrop_mode(
    requested: SurfaceBackdrop,
    glass_available: bool,
) -> AppKitBackdropMode {
    match requested {
        SurfaceBackdrop::System | SurfaceBackdrop::Glass => {
            if glass_available {
                AppKitBackdropMode::Glass
            } else {
                AppKitBackdropMode::VisualEffect
            }
        }
        SurfaceBackdrop::Translucent => AppKitBackdropMode::VisualEffect,
        SurfaceBackdrop::Solid => AppKitBackdropMode::Solid,
        SurfaceBackdrop::Transparent => AppKitBackdropMode::Transparent,
    }
}

/// Looks up `NSGlassEffectView` dynamically when running on macOS 26 or newer.
pub(crate) fn runtime_glass_effect_class() -> Option<&'static AnyClass> {
    let version = NSProcessInfo::processInfo().operatingSystemVersion();
    if !is_macos_glass_version(version.majorVersion) {
        return None;
    }
    AnyClass::get(c"NSGlassEffectView")
}

/// Snapshot of a first responder inside `content_host` captured before reparenting so editing
/// state (including an `NSTextField`'s field editor and caret/selection range) survives wrapper
/// swaps without losing focus or detaching the field editor.
struct SavedResponder {
    responder: Retained<NSResponder>,
    field_editor_selection: Option<NSRange>,
}

/// Captures `responder` if it lies inside `content_host`, unwrapping an AppKit field editor
/// (`NSTextView` with `isFieldEditor == true`) to its owning `NSControl` delegate plus selection
/// range because AppKit ends editing and detaches the field editor during `removeFromSuperview`.
fn capture_saved_responder(
    responder: Retained<NSResponder>,
    content_host: &TreeHost,
) -> Option<SavedResponder> {
    if !responder_is_inside_host(&responder, content_host) {
        return None;
    }
    if let Some(text_view) = responder.downcast_ref::<NSTextView>() {
        let is_field_editor: bool = unsafe { msg_send![text_view, isFieldEditor] };
        if is_field_editor {
            let selection: NSRange = unsafe { msg_send![text_view, selectedRange] };
            let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![text_view, delegate] };
            if let Some(owner) = delegate.and_then(|d| d.downcast::<NSResponder>().ok()) {
                if responder_is_inside_host(&owner, content_host) {
                    return Some(SavedResponder {
                        responder: owner,
                        field_editor_selection: Some(selection),
                    });
                }
            }
        }
    }
    Some(SavedResponder {
        responder,
        field_editor_selection: None,
    })
}

fn restore_saved_responder(window: &NSWindow, saved: SavedResponder) {
    let current = window.firstResponder();
    let already_same = current
        .as_deref()
        .is_some_and(|c| std::ptr::eq(c as *const NSResponder, &*saved.responder));
    if !already_same {
        window.makeFirstResponder(Some(&saved.responder));
    }
    if let Some(range) = saved.field_editor_selection {
        if let Some(editor) = window
            .firstResponder()
            .and_then(|r| r.downcast::<NSTextView>().ok())
        {
            let is_field_editor: bool = unsafe { msg_send![&*editor, isFieldEditor] };
            if is_field_editor {
                unsafe {
                    let _: () = msg_send![&*editor, setSelectedRange: range];
                }
            }
        }
    }
}

/// Returns whether `responder` is `content_host` itself or one of its descendant `NSView`s.
fn responder_is_inside_host(responder: &NSResponder, content_host: &TreeHost) -> bool {
    let host_ptr = content_host as *const TreeHost as *const NSView;
    let mut current: Option<Retained<NSView>> =
        responder.downcast_ref::<NSView>().map(Message::retain);
    while let Some(view) = current {
        if std::ptr::eq(Retained::as_ptr(&view), host_ptr) {
            return true;
        }
        current = unsafe { view.superview() };
    }
    false
}

fn make_glass_effect_view(
    class: &'static AnyClass,
    frame: NSRect,
    corner_radius: f64,
) -> Retained<NSView> {
    unsafe {
        let alloc: *mut AnyObject = msg_send![class, alloc];
        let raw: *mut NSView = msg_send![alloc, initWithFrame: frame];
        let view = Retained::from_raw(raw).expect("NSGlassEffectView initWithFrame");
        let _: () = msg_send![&*view, setStyle: NS_GLASS_EFFECT_VIEW_STYLE_REGULAR];
        let _: () = msg_send![&*view, setCornerRadius: corner_radius];
        view.setTranslatesAutoresizingMaskIntoConstraints(true);
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        if corner_radius > 0.0 {
            // `NSGlassEffectView.cornerRadius` rounds the Liquid Glass effect itself, while
            // WindowServer derives a borderless key `NSPanel`'s shadow rim from the content view's
            // backing `CALayer` mask; mirror the continuous corner mask on the layer so no square
            // outer border appears around rounded popups (Issue #410).
            view.setWantsLayer(true);
            if let Some(layer) = view.layer() {
                layer.setCornerRadius(corner_radius);
                layer.setCornerCurve(kCACornerCurveContinuous);
                layer.setMasksToBounds(true);
            }
        }
        view
    }
}

fn make_visual_effect_view(
    frame: NSRect,
    kind: BackdropSurfaceKind,
    corner_radius: f64,
) -> Retained<NSVisualEffectView> {
    let view = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm()), frame);
    view.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    match kind {
        BackdropSurfaceKind::Window => {
            view.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
            view.setState(NSVisualEffectState::FollowsWindowActiveState);
        }
        BackdropSurfaceKind::Popup => {
            view.setMaterial(NSVisualEffectMaterial::Popover);
            view.setState(NSVisualEffectState::Active);
        }
    }
    view.setTranslatesAutoresizingMaskIntoConstraints(true);
    view.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    if corner_radius > 0.0 {
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            layer.setCornerRadius(corner_radius);
            layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
            layer.setMasksToBounds(true);
        }
    }
    view
}

enum BackdropWrapper {
    None,
    Glass(Retained<NSView>),
    VisualEffect(Retained<NSVisualEffectView>),
    SolidPopup(Retained<SolidPopupContainerView>),
}

/// Manages the native AppKit backdrop view hierarchy for a single `NSWindow` + `TreeHost`.
pub(crate) struct SurfaceBackdropController {
    kind: BackdropSurfaceKind,
    current_mode: Cell<Option<AppKitBackdropMode>>,
    wrapper: RefCell<BackdropWrapper>,
}

impl SurfaceBackdropController {
    pub(crate) fn new(kind: BackdropSurfaceKind) -> Self {
        Self {
            kind,
            current_mode: Cell::new(None),
            wrapper: RefCell::new(BackdropWrapper::None),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn applied_mode(&self) -> Option<AppKitBackdropMode> {
        self.current_mode.get()
    }

    fn corner_radius(&self) -> f64 {
        match self.kind {
            BackdropSurfaceKind::Window => 0.0,
            BackdropSurfaceKind::Popup => POPUP_CORNER_RADIUS,
        }
    }

    /// Applies `requested` to `window` and `content_host`, reparenting `content_host` only when
    /// the wrapper kind actually changes and preserving responder/layout/shadow state across
    /// transitions.
    pub(crate) fn apply(
        &self,
        window: &NSWindow,
        content_host: &TreeHost,
        requested: SurfaceBackdrop,
    ) {
        let glass_class = runtime_glass_effect_class();
        let mode = resolve_appkit_backdrop_mode(requested, glass_class.is_some());
        let previous_mode = self.current_mode.get();
        if previous_mode == Some(mode) {
            return;
        }

        let needs_reparent = match (self.kind, previous_mode, mode) {
            (
                BackdropSurfaceKind::Window,
                Some(AppKitBackdropMode::Solid),
                AppKitBackdropMode::Transparent,
            )
            | (
                BackdropSurfaceKind::Window,
                Some(AppKitBackdropMode::Transparent),
                AppKitBackdropMode::Solid,
            ) => false,
            _ => true,
        };

        let saved_responder = if needs_reparent {
            window
                .firstResponder()
                .and_then(|r| capture_saved_responder(r, content_host))
        } else {
            None
        };

        let client = window.contentRectForFrameRect(window.frame());
        let bounds = NSRect::new(NSPoint::new(0.0, 0.0), client.size);
        let corner_radius = self.corner_radius();

        if needs_reparent {
            crate::host::with_same_window_reparent(window, || {
                let old_wrapper =
                    std::mem::replace(&mut *self.wrapper.borrow_mut(), BackdropWrapper::None);
                if let BackdropWrapper::Glass(old_glass) = &old_wrapper {
                    unsafe {
                        let _: () = msg_send![&**old_glass, setContentView: None::<&NSView>];
                    }
                }
                content_host.removeFromSuperview();
                content_host.setTranslatesAutoresizingMaskIntoConstraints(true);
                content_host.setAutoresizingMask(
                    NSAutoresizingMaskOptions::ViewWidthSizable
                        | NSAutoresizingMaskOptions::ViewHeightSizable,
                );
                content_host.setFrame(bounds);

                match mode {
                    AppKitBackdropMode::Glass => {
                        let class =
                            glass_class.expect("Glass mode requires NSGlassEffectView class");
                        let glass = make_glass_effect_view(class, bounds, corner_radius);
                        unsafe {
                            let host_as_view: &NSView = content_host;
                            let _: () = msg_send![&*glass, setContentView: Some(host_as_view)];
                        }
                        window.setContentView(Some(&glass));
                        *self.wrapper.borrow_mut() = BackdropWrapper::Glass(glass);
                    }
                    AppKitBackdropMode::VisualEffect => {
                        let effect = make_visual_effect_view(bounds, self.kind, corner_radius);
                        effect.addSubview(content_host);
                        window.setContentView(Some(&effect));
                        *self.wrapper.borrow_mut() = BackdropWrapper::VisualEffect(effect);
                    }
                    AppKitBackdropMode::Solid if self.kind == BackdropSurfaceKind::Popup => {
                        let solid = make_solid_popup_container(bounds);
                        solid.addSubview(content_host);
                        window.setContentView(Some(&solid));
                        *self.wrapper.borrow_mut() = BackdropWrapper::SolidPopup(solid);
                    }
                    AppKitBackdropMode::Solid | AppKitBackdropMode::Transparent => {
                        window.setContentView(Some(content_host));
                    }
                }
                drop(old_wrapper);

                // Restore responder inside the same-window reparent guard so `ElwinduiWindow` does
                // not emit transient focus-loss / focus-gain noise while the wrapper swaps.
                if let Some(saved) = saved_responder {
                    restore_saved_responder(window, saved);
                }
            });
        }

        match mode {
            AppKitBackdropMode::Glass | AppKitBackdropMode::VisualEffect => {
                window.setOpaque(false);
                window.setBackgroundColor(Some(&NSColor::clearColor()));
                window.setHasShadow(true);
            }
            AppKitBackdropMode::Solid => match self.kind {
                BackdropSurfaceKind::Window => {
                    window.setOpaque(true);
                    window.setBackgroundColor(Some(&NSColor::windowBackgroundColor()));
                    window.setHasShadow(true);
                }
                BackdropSurfaceKind::Popup => {
                    // The rounded `SolidPopupContainerView` paints the opaque background inside
                    // its 12pt rounded layer; keep the NSWindow itself non-opaque with clearColor
                    // so the four corners are cleanly rounded with a matching rounded shadow.
                    window.setOpaque(false);
                    window.setBackgroundColor(Some(&NSColor::clearColor()));
                    window.setHasShadow(true);
                }
            },
            AppKitBackdropMode::Transparent => {
                window.setOpaque(false);
                window.setBackgroundColor(Some(&NSColor::clearColor()));
                if self.kind == BackdropSurfaceKind::Popup {
                    window.setHasShadow(false);
                }
            }
        }

        self.current_mode.set(Some(mode));
        self.sync_frames(window, content_host);
        window.invalidateShadow();
    }

    /// Synchronizes the backdrop wrapper (if any) and `content_host` frames to `window`'s current
    /// content rect.
    pub(crate) fn sync_frames(&self, window: &NSWindow, content_host: &TreeHost) {
        let client = window.contentRectForFrameRect(window.frame());
        let bounds = NSRect::new(NSPoint::new(0.0, 0.0), client.size);
        match &*self.wrapper.borrow() {
            BackdropWrapper::None => {
                content_host.setFrame(bounds);
            }
            BackdropWrapper::Glass(glass) => {
                glass.setFrame(bounds);
                content_host.setFrame(bounds);
            }
            BackdropWrapper::VisualEffect(effect) => {
                effect.setFrame(bounds);
                content_host.setFrame(bounds);
            }
            BackdropWrapper::SolidPopup(solid) => {
                solid.setFrame(bounds);
                content_host.setFrame(bounds);
            }
        }
        content_host.setNeedsLayout(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_glass_version_requires_macos_26_or_newer() {
        assert!(!is_macos_glass_version(13));
        assert!(!is_macos_glass_version(14));
        assert!(!is_macos_glass_version(15));
        assert!(!is_macos_glass_version(25));
        assert!(is_macos_glass_version(26));
        assert!(is_macos_glass_version(27));
    }

    #[test]
    fn resolve_backdrop_mode_selects_glass_when_available_and_falls_back_cleanly() {
        assert_eq!(
            resolve_appkit_backdrop_mode(SurfaceBackdrop::System, true),
            AppKitBackdropMode::Glass
        );
        assert_eq!(
            resolve_appkit_backdrop_mode(SurfaceBackdrop::Glass, true),
            AppKitBackdropMode::Glass
        );
        assert_eq!(
            resolve_appkit_backdrop_mode(SurfaceBackdrop::Translucent, true),
            AppKitBackdropMode::VisualEffect
        );
        assert_eq!(
            resolve_appkit_backdrop_mode(SurfaceBackdrop::Solid, true),
            AppKitBackdropMode::Solid
        );
        assert_eq!(
            resolve_appkit_backdrop_mode(SurfaceBackdrop::Transparent, true),
            AppKitBackdropMode::Transparent
        );

        // Older macOS / unavailable NSGlassEffectView falls back to NSVisualEffectView.
        assert_eq!(
            resolve_appkit_backdrop_mode(SurfaceBackdrop::System, false),
            AppKitBackdropMode::VisualEffect
        );
        assert_eq!(
            resolve_appkit_backdrop_mode(SurfaceBackdrop::Glass, false),
            AppKitBackdropMode::VisualEffect
        );
        assert_eq!(
            resolve_appkit_backdrop_mode(SurfaceBackdrop::Translucent, false),
            AppKitBackdropMode::VisualEffect
        );
        assert_eq!(
            resolve_appkit_backdrop_mode(SurfaceBackdrop::Solid, false),
            AppKitBackdropMode::Solid
        );
        assert_eq!(
            resolve_appkit_backdrop_mode(SurfaceBackdrop::Transparent, false),
            AppKitBackdropMode::Transparent
        );
    }
}
