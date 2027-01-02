//! AppKit backend — the concrete widget surface `elwindui-codegen` targets on macOS.
//! See docs/design/backends/appkit_backend_design.md.
//!
//! Layering — dependencies run one way only, `native_ui -> inner -> host -> render -> ffi`:
//!
//! | module      | owns |
//! |-------------|------|
//! | `native_ui` | the public façade: one `#[class]` per builtin, implementing the matching
//! |             | `elwindui_core::ui` `*Ext` trait by delegating to its `inner` twin |
//! | `inner`     | raw per-control plumbing, `Inner`-prefixed |
//! | `host`      | the tree host view: layout/render driving, native event -> core input |
//! | `render`    | drawing only — knows nothing about `UIElement`, focus or any control |
//! | `ffi`       | the toolkit seam: the erased native handle (`AnyView`) |
//! | `app`       | dispatcher, app delegate, event-loop entry |
//! | `platform`  | OS services that are not UI elements (file dialogs) |
//!
//! `elwindui-backend-winui3` mirrors this file-for-file; keep the two in step.

#![cfg(target_os = "macos")]
// `#[elwindui_macros::class]`'s `__elwindui_inherit_*!` chain mechanism needs a same-crate
// macro-to-macro reference (`$crate::the_macro!`) to also work cross-crate, which currently
// requires this lint disabled — see `crates/elwindui-macros/src/class.rs`'s own doc comment on
// `inherit_macro_self_ref_path` for the full explanation, and `docs/specs/macro_class_spec.md`.
// Every crate using `#[class]` with a same-crate `inherits` chain needs this same line.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

/// Performs process-wide AppKit setup required before creating views.
///
/// AppKit performs this lazily when the application object is created, so this is intentionally
/// idempotent and has one piece of eager work: registering this crate's
/// `elwindui_core::graphics::TextBackend` so `TextBlock::measure_override` (and every
/// `NativeControl::sync_text_style` call) gets real font metrics instead of the core-only
/// deterministic fallback (`DummyTextBackend`). Runs on the main thread — this same guarantee is
/// what every subsequent `measure_text`/`default_text_style` call (always during a main-thread
/// layout pass) relies on to call `NSFont`/`NSFontDescriptor` APIs without its own `mtm()` check.
pub fn init() -> Result<(), std::convert::Infallible> {
    elwindui_core::graphics::set_text_backend(std::rc::Rc::new(render::AppKitTextBackend));
    // Native controls are Core-owned Components whose peers this backend creates
    // (`docs/design/runtime/native_peer_design.md`); register the factory for this UI thread.
    elwindui_core::ui::native::register_native_peer_factory(std::rc::Rc::new(
        native_ui::AppKitPeerFactory,
    ));
    // Self-drawn accent chrome falls back to the system control accent when the app Theme leaves
    // `Primary` unset (`docs/specs/docking_spec.md`). Queried on demand so theme refreshes see
    // accent changes.
    // Self-drawn chrome left at the platform foreground picks its palette from the effective app
    // appearance, which also drives the dynamic label color that foreground is drawn in (#347).
    elwindui_core::theme::set_platform_appearance_provider(Some(std::rc::Rc::new(|| {
        use objc2_app_kit::{NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication};
        let mtm = crate::ffi::mtm();
        let appearance = NSApplication::sharedApplication(mtm).effectiveAppearance();
        let names = unsafe {
            objc2_foundation::NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua])
        };
        let best = appearance.bestMatchFromAppearancesWithNames(&names)?;
        Some(unsafe { best.isEqualToString(NSAppearanceNameDarkAqua) })
    })));
    install_native_appearance();
    elwindui_core::theme::set_platform_accent_provider(Some(std::rc::Rc::new(|| {
        use objc2_app_kit::{NSColor, NSColorSpace};
        #[allow(unused_unsafe)]
        let rgba = unsafe {
            let accent = NSColor::controlAccentColor();
            let srgb = accent.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
            (
                srgb.redComponent(),
                srgb.greenComponent(),
                srgb.blueComponent(),
                srgb.alphaComponent(),
            )
        };
        let channel = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        Some(elwindui_core::graphics::Color::rgba(
            channel(rgba.0 as f64),
            channel(rgba.1 as f64),
            channel(rgba.2 as f64),
            channel(rgba.3 as f64),
        ))
    })));
    Ok(())
}

mod app;
#[cfg(feature = "render-stats")]
pub mod diagnostics;
#[doc(hidden)]
pub mod env;
mod ffi;
mod host;
mod inner;
#[cfg(all(feature = "native-peer-regression", target_os = "macos"))]
mod native_peer_regression;
mod native_ui;
pub mod platform;
mod render;

#[cfg(test)]
mod testsupport;

pub use inner::{AppKitPopupHandle, AppKitPopupHost};
pub use native_ui::*;

// `elwindui-codegen`'s generated code references `elwindui::backend::AnyView` directly (see
// `inner::AnyView`'s own doc comment), so it needs to stay reachable at this crate's own root even
// though the rest of `inner` is private.
pub use ffi::AnyView;

/// Re-exported so `elwindui`'s own facade can expose `application::{run, exit, ActivationPolicy,
/// set_activation_policy, activation_policy}` uniformly across backends. See `app`'s module doc.
pub mod application {
    pub use crate::app::{activation_policy, exit, run, set_activation_policy};
    pub use elwindui_core::application::ActivationPolicy;
}

/// Runs the executable AppKit main-thread regression for `TrayIcon`, ownerless `NSPanel` tray
/// popups, `Window`-owned popup focus compatibility, native/custom menus, icon/tooltip updates,
/// and `Window` + `TrayIcon` lifecycle coexistence (Issue #401).
#[cfg(all(feature = "tray-regression", target_os = "macos"))]
#[doc(hidden)]
pub fn run_tray_runtime_regression() {
    use elwindui_core::application::ActivationPolicy;
    use elwindui_core::base::{Point, Rect, Size};
    use elwindui_core::graphics::{AlphaMode, BitmapImage, IconSource, ImageSource, SystemIcon};
    use elwindui_core::input::{
        FocusState, MouseButton, PointerEventArgs, RawPointerEvent, RawPointerEventKind,
    };
    use elwindui_core::ui::popup::{
        ContextMenuPresentation, ContextMenuService, PopupAnchor, PopupDismissPolicy,
        PopupFocusPolicy, PopupRequest,
    };
    use elwindui_core::ui::{
        LayoutExt, Menu, MenuExt, MenuItem, MenuItemExt, Rectangle, ScrollView, ScrollViewExt,
        ShapeExt, SurfaceBackdrop, TextBlock, TextBox, TextBoxExt, TrayIcon, TrayIconExt,
        UIElementExt, VerticalLayout, ViewFactory, Window, WindowExt,
    };
    use objc2::rc::Retained;
    use objc2::{ClassType, DefinedClass, msg_send};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSPanel, NSPopUpMenuWindowLevel,
        NSScrollView, NSTextField, NSView, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask,
    };
    use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
    use objc2_foundation::{NSObjectProtocol, NSString};
    use std::cell::Cell;
    use std::rc::Rc;

    fn drain_main_queue() {
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.05, false);
    }

    fn first_responder_is_within(window: &NSWindow, target: &NSView) -> bool {
        let mut current: Option<Retained<NSView>> = window
            .firstResponder()
            .and_then(|responder| responder.downcast::<NSView>().ok());
        while let Some(candidate) = current {
            if std::ptr::eq::<NSView>(&*candidate, target) {
                return true;
            }
            current = unsafe { candidate.superview() };
        }
        false
    }

    fn native_view<T: objc2::Message>(el: &Rc<impl UIElementExt + 'static>) -> Retained<T> {
        let any_view = el
            .try_as_native_control()
            .expect("native control handle")
            .downcast_ref::<ffi::AnyView>()
            .expect("AnyView")
            .clone();
        unsafe { Retained::cast_unchecked::<T>(any_view.as_nsview()) }
    }

    fn type_into_first_responder(window: &NSWindow, text: &str) {
        let responder = window
            .firstResponder()
            .expect("first responder must be active for typing");
        let ns_text = NSString::from_str(text);
        unsafe {
            let _: () = msg_send![&*responder, insertText: &*ns_text];
        }
    }

    let _ = init();
    application::run(|| {
        let mtm = crate::ffi::mtm();
        let ns_app = NSApplication::sharedApplication(mtm);

        // 1. ActivationPolicy live toggle on NSApplication.
        application::set_activation_policy(ActivationPolicy::Accessory);
        assert_eq!(
            application::activation_policy(),
            ActivationPolicy::Accessory
        );
        assert_eq!(
            ns_app.activationPolicy(),
            NSApplicationActivationPolicy::Accessory
        );
        application::set_activation_policy(ActivationPolicy::Regular);
        assert_eq!(application::activation_policy(), ActivationPolicy::Regular);
        assert_eq!(
            ns_app.activationPolicy(),
            NSApplicationActivationPolicy::Regular
        );
        application::set_activation_policy(ActivationPolicy::Accessory);

        // 2. Ownerless tray popup uses true `NSPanel` + `NonactivatingPanel` + Space/fullscreen
        //    `collectionBehavior`, accepts key focus, preserves focused `TextBox`/field editor
        //    across live backdrop transitions, and dismisses cleanly on `cancelOperation:` (Esc).
        let tray_popup_unmounts = Rc::new(Cell::new(0usize));
        let tray_popup_field = TextBox::new();
        tray_popup_field.set_text("Tray");
        tray_popup_field.set_width(180.0);
        tray_popup_field.set_height(28.0);
        let u = Rc::clone(&tray_popup_unmounts);
        tray_popup_field.add_unmount_hook(Box::new(move || u.set(u.get() + 1)));
        let tray_surface = inner::popup::InnerPopupSurface::show_with_exclusion(
            PopupRequest {
                content: Rc::clone(&tray_popup_field) as Rc<dyn UIElementExt>,
                position: Point { x: 200.0, y: 40.0 },
                size: Size {
                    width: 240.0,
                    height: 120.0,
                },
                anchor: PopupAnchor::Rect(Rect {
                    x: 200.0,
                    y: 0.0,
                    width: 24.0,
                    height: 24.0,
                }),
                work_area: Rect {
                    x: 0.0,
                    y: 24.0,
                    width: 1440.0,
                    height: 876.0,
                },
                focus_policy: PopupFocusPolicy::None,
                dismiss_policy: PopupDismissPolicy::LightDismiss,
                backdrop: SurfaceBackdrop::System,
                teardown_scope: None,
            },
            None,
            None,
        );
        {
            let win = tray_surface.window_for_regression();
            let glass_expected = inner::backdrop::runtime_glass_effect_class().is_some();
            assert!(
                win.isKindOfClass(NSPanel::class()),
                "ownerless tray popup must be an NSPanel"
            );
            assert!(
                !win.isOpaque() && win.hasShadow(),
                "default tray popup must be non-opaque with shadow"
            );
            let assert_rounded_layer = |view: &objc2_app_kit::NSView, context: &str| {
                assert!(
                    view.wantsLayer(),
                    "{context}: popup backdrop view must be layer-backed"
                );
                let layer = view
                    .layer()
                    .expect("popup backdrop view must have a CALayer");
                assert!(
                    (layer.cornerRadius() - inner::backdrop::POPUP_CORNER_RADIUS).abs() < 0.01,
                    "{context}: expected layer cornerRadius={}, got {}",
                    inner::backdrop::POPUP_CORNER_RADIUS,
                    layer.cornerRadius()
                );
                assert!(
                    layer.masksToBounds(),
                    "{context}: popup backdrop CALayer must mask to bounds so key NSPanel shadow rim is rounded"
                );
                let expected_curve = unsafe { objc2_quartz_core::kCACornerCurveContinuous };
                assert_eq!(
                    layer.cornerCurve().to_string(),
                    expected_curve.to_string(),
                    "{context}: popup backdrop CALayer must use kCACornerCurveContinuous"
                );
            };
            let default_view = win.contentView().expect("tray popup contentView");
            if glass_expected {
                let glass_cls = inner::backdrop::runtime_glass_effect_class().unwrap();
                assert!(
                    default_view.isKindOfClass(glass_cls),
                    "macOS 26+ tray popup default must host NSGlassEffectView"
                );
                let corner_radius: f64 = unsafe { msg_send![&*default_view, cornerRadius] };
                assert!(
                    (corner_radius - inner::backdrop::POPUP_CORNER_RADIUS).abs() < 0.01,
                    "tray popup glass view must apply rounded corners, got {corner_radius}"
                );
                assert_rounded_layer(&default_view, "default Glass tray popup");
            } else {
                assert!(
                    default_view.isKindOfClass(objc2_app_kit::NSVisualEffectView::class()),
                    "pre-macOS-26 tray popup default must host NSVisualEffectView"
                );
                assert_rounded_layer(&default_view, "default VisualEffect tray popup");
            }

            // Force initial layout so the tray popup's native `NSTextField` island is attached.
            for _ in 0..2 {
                if let Some(cv) = win.contentView() {
                    cv.setNeedsLayout(true);
                    cv.layoutSubtreeIfNeeded();
                }
            }
            let tray_field_ns: Retained<NSTextField> = native_view(&tray_popup_field);
            assert!(
                tray_popup_field.focus(),
                "tray popup TextBox must accept focus"
            );
            drain_main_queue();
            assert!(
                first_responder_is_within(win, &tray_field_ns),
                "tray popup TextBox/field editor must be firstResponder before backdrop switch"
            );
            assert_ne!(tray_popup_field.focus_state(), FocusState::Unfocused);

            // Live backdrop transitions on the open tray NSPanel must preserve focus and typing.
            for (mode, suffix) in [
                (SurfaceBackdrop::Translucent, "1"),
                (SurfaceBackdrop::Solid, "2"),
                (SurfaceBackdrop::Transparent, "3"),
                (SurfaceBackdrop::System, "4"),
            ] {
                tray_surface.set_backdrop(mode);
                drain_main_queue();
                let cv = win.contentView().expect("tray popup contentView");
                match mode {
                    SurfaceBackdrop::Translucent => {
                        assert!(cv.isKindOfClass(objc2_app_kit::NSVisualEffectView::class()));
                        assert_rounded_layer(&cv, "Translucent tray popup");
                        assert!(win.hasShadow());
                    }
                    SurfaceBackdrop::Solid => {
                        assert!(
                            cv.downcast_ref::<inner::backdrop::SolidPopupContainerView>()
                                .is_some(),
                            "Solid tray popup must host rounded SolidPopupContainerView"
                        );
                        assert!(win.hasShadow());
                    }
                    SurfaceBackdrop::Transparent => {
                        assert!(!win.isOpaque() && !win.hasShadow());
                    }
                    SurfaceBackdrop::System | SurfaceBackdrop::Glass => {
                        if glass_expected {
                            let glass_cls = inner::backdrop::runtime_glass_effect_class().unwrap();
                            assert!(cv.isKindOfClass(glass_cls));
                            assert_rounded_layer(&cv, "cycled Glass tray popup");
                        }
                        assert!(win.hasShadow());
                    }
                }
                assert!(
                    first_responder_is_within(win, &tray_field_ns),
                    "tray popup TextBox/field editor must remain firstResponder after {mode:?}"
                );
                assert_ne!(
                    tray_popup_field.focus_state(),
                    FocusState::Unfocused,
                    "tray popup Core focus must remain active after {mode:?}"
                );
                type_into_first_responder(win, suffix);
            }
            assert!(
                tray_field_ns.stringValue().to_string().ends_with("1234"),
                "typing must continue into tray popup TextBox across backdrop switches, got {:?}",
                tray_field_ns.stringValue().to_string()
            );
            assert!(
                win.canBecomeKeyWindow(),
                "ownerless tray NSPanel must allow key window focus for Escape and controls"
            );
            assert!(
                win.styleMask()
                    .contains(NSWindowStyleMask::NonactivatingPanel),
                "ownerless tray NSPanel must set NonactivatingPanel"
            );
            assert!(
                !win.hidesOnDeactivate(),
                "ownerless tray NSPanel must set hidesOnDeactivate(false)"
            );
            assert_eq!(
                win.level(),
                NSPopUpMenuWindowLevel,
                "ownerless tray NSPanel must float at NSPopUpMenuWindowLevel"
            );
            let behavior = win.collectionBehavior();
            assert!(
                behavior.contains(NSWindowCollectionBehavior::CanJoinAllSpaces),
                "tray NSPanel must join active Spaces"
            );
            assert!(
                behavior.contains(NSWindowCollectionBehavior::FullScreenAuxiliary),
                "tray NSPanel must appear over fullscreen menu bar"
            );
            assert!(
                behavior.contains(NSWindowCollectionBehavior::Transient),
                "tray NSPanel must be Transient"
            );
            // Trigger Escape via AppKit `cancelOperation:` responder path.
            unsafe {
                let _: () =
                    msg_send![win, cancelOperation: std::ptr::null::<objc2::runtime::AnyObject>()];
            }
        }
        assert!(
            !tray_surface.is_open(),
            "cancelOperation: (Escape) must dismiss ownerless tray popup"
        );
        assert_eq!(
            tray_popup_unmounts.get(),
            1,
            "Escape dismissal must unmount tray popup subtree exactly once"
        );

        // 3. Existing `Window`-owned popup focus regression + live Window/Popup backdrop switching
        //    with focused `TextBox` (field editor) preservation and nested `ScrollView` `TreeHost`
        //    pointer-gesture preservation vs real detach cancellation.
        let owner_win = Window::new();
        owner_win.set_title("Focus Regression Owner");
        let owner_layout = VerticalLayout::new();
        let focus_field = TextBox::new();
        focus_field.set_text("Keep");
        focus_field.set_width(220.0);
        focus_field.set_height(28.0);
        let focus_got = Rc::new(Cell::new(0usize));
        let focus_lost = Rc::new(Cell::new(0usize));
        {
            let got = Rc::clone(&focus_got);
            focus_field.register_routed_handler::<()>(
                "on_got_focus",
                Box::new(move |_, _| got.set(got.get() + 1)),
            );
            let lost = Rc::clone(&focus_lost);
            focus_field.register_routed_handler::<()>(
                "on_lost_focus",
                Box::new(move |_, _| lost.set(lost.get() + 1)),
            );
        }
        let scroll = ScrollView::new();
        scroll.set_width(240.0);
        scroll.set_height(120.0);
        let nested_target = Rectangle::new();
        nested_target.set_width(200.0);
        nested_target.set_height(80.0);
        nested_target.set_fill(Some(
            elwindui_core::graphics::Color::rgb(200, 200, 200).into(),
        ));
        let nested_pressed = Rc::new(Cell::new(0usize));
        let nested_canceled = Rc::new(Cell::new(0usize));
        {
            let p = Rc::clone(&nested_pressed);
            nested_target.register_routed_handler::<PointerEventArgs>(
                "on_pointer_pressed",
                Box::new(move |_, _| p.set(p.get() + 1)),
            );
            let c = Rc::clone(&nested_canceled);
            nested_target.register_routed_handler::<PointerEventArgs>(
                "on_pointer_canceled",
                Box::new(move |_, _| c.set(c.get() + 1)),
            );
        }
        scroll.set_content(Rc::clone(&nested_target) as Rc<dyn UIElementExt>);
        owner_layout
            .children()
            .add(Rc::clone(&focus_field) as Rc<dyn UIElementExt>);
        owner_layout
            .children()
            .add(Rc::clone(&scroll) as Rc<dyn UIElementExt>);
        owner_win.set_content(owner_layout as Rc<dyn UIElementExt>);
        owner_win.show();
        let owner_ns = {
            let ns_windows = ns_app.windows();
            (0..ns_windows.count())
                .map(|i| ns_windows.objectAtIndex(i))
                .find(|w| w.title().to_string() == "Focus Regression Owner")
                .expect("owner NSWindow must exist")
        };
        {
            let glass_expected = inner::backdrop::runtime_glass_effect_class().is_some();
            let assert_window_glass_unmasked = |view: &objc2_app_kit::NSView, context: &str| {
                let corner_radius: f64 = unsafe { msg_send![view, cornerRadius] };
                assert!(
                    corner_radius.abs() < 0.01,
                    "{context}: Window NSGlassEffectView must keep cornerRadius == 0.0, got {corner_radius}"
                );
                if let Some(layer) = view.layer() {
                    assert!(
                        layer.cornerRadius().abs() < 0.01,
                        "{context}: Window NSGlassEffectView CALayer must not apply 12pt popup cornerRadius, got {}",
                        layer.cornerRadius()
                    );
                    assert!(
                        !layer.masksToBounds(),
                        "{context}: Window NSGlassEffectView CALayer must not apply popup masksToBounds"
                    );
                }
            };
            let initial_view = owner_ns.contentView().expect("window contentView");
            if glass_expected {
                let glass_cls = inner::backdrop::runtime_glass_effect_class().unwrap();
                assert!(
                    initial_view.isKindOfClass(glass_cls),
                    "macOS 26+ Window default must host NSGlassEffectView"
                );
                assert_window_glass_unmasked(&initial_view, "initial System Window");
            } else {
                assert!(
                    initial_view.isKindOfClass(objc2_app_kit::NSVisualEffectView::class()),
                    "pre-macOS-26 Window default must host NSVisualEffectView"
                );
                if let Some(layer) = initial_view.layer() {
                    assert!(
                        layer.cornerRadius().abs() < 0.01,
                        "initial Window NSVisualEffectView CALayer must not apply popup cornerRadius, got {}",
                        layer.cornerRadius()
                    );
                }
            }
            assert!(!owner_ns.isOpaque());

            // Force layout on both the top-level host and the ScrollView's nested TreeHost.
            let scroll_ns: Retained<NSScrollView> = native_view(&scroll);
            for _ in 0..3 {
                if let Some(cv) = owner_ns.contentView() {
                    cv.setNeedsLayout(true);
                    cv.layoutSubtreeIfNeeded();
                }
                if let Some(doc) = scroll_ns.documentView() {
                    doc.setNeedsLayout(true);
                    doc.layoutSubtreeIfNeeded();
                }
            }
            let focus_field_ns: Retained<NSTextField> = native_view(&focus_field);
            let nested_host = scroll_ns
                .documentView()
                .expect("ScrollView documentView")
                .downcast::<host::TreeHost>()
                .expect("ScrollView documentView is a nested TreeHost");

            // Focus the native TextBox and start an active pointer press inside the nested ScrollView TreeHost.
            assert!(
                focus_field.focus(),
                "Window TextBox must accept focus before backdrop switches"
            );
            drain_main_queue();
            assert!(first_responder_is_within(&owner_ns, &focus_field_ns));
            assert_eq!(
                (focus_got.get(), focus_lost.get()),
                (1, 0),
                "initial TextBox focus fires got_focus once"
            );

            let nested_tree = nested_host
                .ivars()
                .tree
                .borrow()
                .clone()
                .expect("nested TreeHost has tree");
            nested_host.ivars().pointer.handle(
                &nested_tree,
                &nested_host.ivars().keyboard.focus,
                RawPointerEvent {
                    kind: RawPointerEventKind::Pressed(MouseButton::Left),
                    position: Point { x: 20.0, y: 20.0 },
                    screen_position: Some(Point { x: 20.0, y: 20.0 }),
                    modifiers: Default::default(),
                    timestamp_ms: 1.0,
                },
            );
            assert_eq!(nested_pressed.get(), 1);
            assert_eq!(nested_canceled.get(), 0);

            for (mode, expect_opaque, suffix) in [
                (SurfaceBackdrop::Translucent, false, "A"),
                (SurfaceBackdrop::Solid, true, "B"),
                (SurfaceBackdrop::Transparent, false, "C"),
                (SurfaceBackdrop::Glass, false, "D"),
                (SurfaceBackdrop::System, false, "E"),
            ] {
                owner_win.set_backdrop(mode);
                drain_main_queue();
                assert_eq!(
                    owner_ns.isOpaque(),
                    expect_opaque,
                    "unexpected Window isOpaque for {mode:?}"
                );
                let content_view = owner_ns.contentView().expect("window contentView");
                match mode {
                    SurfaceBackdrop::Translucent => assert!(
                        content_view.isKindOfClass(objc2_app_kit::NSVisualEffectView::class())
                    ),
                    SurfaceBackdrop::Solid | SurfaceBackdrop::Transparent => {
                        assert!(content_view.downcast_ref::<host::TreeHost>().is_some());
                    }
                    SurfaceBackdrop::Glass | SurfaceBackdrop::System if glass_expected => {
                        let glass_cls = inner::backdrop::runtime_glass_effect_class().unwrap();
                        assert!(content_view.isKindOfClass(glass_cls));
                        assert_window_glass_unmasked(
                            &content_view,
                            &format!("cycled {mode:?} Window"),
                        );
                    }
                    SurfaceBackdrop::Glass | SurfaceBackdrop::System => {
                        assert!(
                            content_view.isKindOfClass(objc2_app_kit::NSVisualEffectView::class())
                        );
                        if let Some(layer) = content_view.layer() {
                            assert!(
                                layer.cornerRadius().abs() < 0.01,
                                "cycled {mode:?} Window NSVisualEffectView CALayer must not apply popup cornerRadius, got {}",
                                layer.cornerRadius()
                            );
                        }
                    }
                }
                assert!(
                    content_view.frame().size.width > 0.0 && content_view.frame().size.height > 0.0,
                    "Window contentView must keep non-zero frame after {mode:?}"
                );
                assert!(
                    first_responder_is_within(&owner_ns, &focus_field_ns),
                    "Window TextBox/field editor must stay firstResponder after {mode:?}"
                );
                assert_ne!(
                    focus_field.focus_state(),
                    FocusState::Unfocused,
                    "Window TextBox Core focus must remain active after {mode:?}"
                );
                assert_eq!(
                    (focus_got.get(), focus_lost.get()),
                    (1, 0),
                    "backdrop switch to {mode:?} must not emit spurious focus events"
                );
                assert_eq!(
                    nested_canceled.get(),
                    0,
                    "nested ScrollView TreeHost pointer capture must survive backdrop switch to {mode:?}"
                );
                type_into_first_responder(&owner_ns, suffix);
            }
            assert!(
                focus_field_ns.stringValue().to_string().ends_with("ABCDE"),
                "typing must continue into Window TextBox across all backdrop switches, got {:?}",
                focus_field_ns.stringValue().to_string()
            );

            // Real detach (removing the nested TreeHost from its window) MUST still cancel the
            // active pointer gesture (suppression is scoped only to same-window reparenting).
            nested_host.removeFromSuperview();
            assert_eq!(
                nested_canceled.get(),
                1,
                "real detach of nested TreeHost must cancel its active pointer gesture"
            );
        }
        let win_popup_unmounts = Rc::new(Cell::new(0usize));
        let win_popup_root = TextBlock::new();
        let u2 = Rc::clone(&win_popup_unmounts);
        win_popup_root.add_unmount_hook(Box::new(move || u2.set(u2.get() + 1)));
        let win_popup_surface = inner::popup::InnerPopupSurface::show_with_exclusion(
            PopupRequest {
                content: win_popup_root as Rc<dyn UIElementExt>,
                position: Point { x: 100.0, y: 100.0 },
                size: Size {
                    width: 180.0,
                    height: 80.0,
                },
                anchor: PopupAnchor::Point(Point { x: 100.0, y: 100.0 }),
                work_area: Rect {
                    x: 0.0,
                    y: 24.0,
                    width: 1440.0,
                    height: 876.0,
                },
                focus_policy: PopupFocusPolicy::None,
                dismiss_policy: PopupDismissPolicy::LightDismiss,
                backdrop: SurfaceBackdrop::System,
                teardown_scope: None,
            },
            Some(&owner_ns),
            None,
        );
        {
            let win = win_popup_surface.window_for_regression();
            let glass_expected = inner::backdrop::runtime_glass_effect_class().is_some();
            assert!(
                !win.isKindOfClass(NSPanel::class()),
                "Window-owned popup must remain a plain NSWindow"
            );
            assert!(
                !win.canBecomeKeyWindow(),
                "Window-owned popup must preserve canBecomeKeyWindow == false focus contract"
            );
            assert!(
                !win.canBecomeMainWindow(),
                "a popup must not change the displayed menu bar (Issue #326)"
            );
            let default_view = win.contentView().expect("window popup contentView");
            if glass_expected {
                let glass_cls = inner::backdrop::runtime_glass_effect_class().unwrap();
                assert!(
                    default_view.isKindOfClass(glass_cls),
                    "macOS 26+ Window-owned popup default must host NSGlassEffectView"
                );
            }
            win_popup_surface.set_backdrop(SurfaceBackdrop::Translucent);
            assert!(
                win.contentView()
                    .expect("contentView")
                    .isKindOfClass(objc2_app_kit::NSVisualEffectView::class())
            );
            win_popup_surface.set_backdrop(SurfaceBackdrop::Transparent);
            assert!(!win.hasShadow());
            win_popup_surface.set_backdrop(SurfaceBackdrop::Solid);
            assert!(win.hasShadow());
        }
        win_popup_surface.close();
        assert_eq!(win_popup_unmounts.get(), 1);

        // 4. Live `TrayIcon`: dynamic icon/tooltip updates, native menu action, custom menu,
        //    popup open/close, and Window + TrayIcon coexistence.
        let tray = TrayIcon::new();
        tray.set_icon(Some(IconSource::System(SystemIcon::Settings)));
        tray.set_tooltip("Initial Tip");

        let menu = Menu::new();
        let menu_hits = Rc::new(Cell::new(0usize));
        let item = MenuItem::new();
        item.set_text("Tray Native Item");
        item.set_icon(Some(IconSource::System(SystemIcon::Add)));
        let hits = Rc::clone(&menu_hits);
        item.set_on_select(Box::new(move || hits.set(hits.get() + 1)));
        menu.items().add(Rc::clone(&item) as Rc<dyn MenuItemExt>);
        tray.set_menu(Some(Rc::clone(&menu) as Rc<dyn MenuExt>));

        let custom_popup_unmounts = Rc::new(Cell::new(0usize));
        let u3 = Rc::clone(&custom_popup_unmounts);
        tray.set_popup(Some(ViewFactory::new(move |_| {
            let tb = TextBlock::new();
            let u = Rc::clone(&u3);
            tb.add_unmount_hook(Box::new(move || u.set(u.get() + 1)));
            Some(tb as Rc<dyn UIElementExt>)
        })));

        tray.show();
        assert_eq!(app::retained_tray_count_for_test(), 1);

        // Verify live `NSStatusBarButton` reflects dynamic icon & tooltip updates and clearing.
        let status_item = {
            let peer = tray.__tray_icon_peer();
            // Access via `inner::InnerTrayIcon::status_item_for_regression` through a helper peer check:
            let _ = peer;
            // Read via `InnerTrayIcon` directly on a companion instance below + verify live updates on `tray`.
            let _ = tray.icon();
            tray.tooltip()
        };
        assert_eq!(status_item.as_deref(), Some("Initial Tip"));

        // Dynamic raster icon + tooltip update + clear on live peer.
        let rgba = vec![255u8; 16 * 16 * 4];
        let bmp = BitmapImage::from_rgba8(16, 16, 16 * 4, rgba, AlphaMode::Premultiplied)
            .expect("valid rgba8 bitmap");
        tray.set_icon(Some(IconSource::Image(ImageSource::Raster(bmp))));
        tray.set_tooltip("Updated Tip");
        assert_eq!(tray.tooltip().as_deref(), Some("Updated Tip"));
        tray.set_tooltip("");
        assert_eq!(tray.tooltip(), None);

        // Native NSMenu item dispatch on live AppKit menu peer.
        let menu_peer = elwindui_core::ui::__menu_peer_of(&*menu);
        let ns_menu = menu_peer
            .as_any()
            .downcast_ref::<native_ui::menu::AppKitMenuPeer>()
            .expect("AppKitMenuPeer")
            .ns();
        let ns_item = ns_menu.itemAtIndex(0).expect("menu item");
        assert!(ns_item.image().is_some(), "menu item icon must be realized");
        ns_menu.performActionForItemAtIndex(0);
        assert_eq!(menu_hits.get(), 1);

        // Custom menu presentation on tray popup host.
        tray.set_menu_presentation(ContextMenuPresentation::Custom);
        let host = tray.__tray_icon_peer().popup_host();
        let custom_menu_handle = ContextMenuService::open_custom_menu(
            host.as_ref(),
            &*menu,
            &PopupAnchor::Rect(Rect {
                x: 400.0,
                y: 0.0,
                width: 24.0,
                height: 24.0,
            }),
            Rect {
                x: 0.0,
                y: 24.0,
                width: 1440.0,
                height: 876.0,
            },
        )
        .expect("custom menu popup handle");
        assert!(custom_menu_handle.is_open());
        custom_menu_handle.close();
        assert!(!custom_menu_handle.is_open());

        // Direct `InnerTrayIcon` button verification (icon + tooltip live reflection).
        let probe_tray = TrayIcon::new();
        let inner_probe = inner::InnerTrayIcon::new(Rc::downgrade(&probe_tray) as _);
        inner_probe.set_icon(Some(IconSource::System(SystemIcon::Refresh)));
        inner_probe.set_tooltip(Some("Probe Tip"));
        inner_probe.show();
        let probe_item = inner_probe
            .status_item_for_regression()
            .expect("NSStatusItem must be created on show");
        let probe_btn = probe_item.button(mtm).expect("NSStatusBarButton");
        assert!(probe_btn.image().is_some());
        assert_eq!(
            probe_btn.toolTip().map(|s| s.to_string()).as_deref(),
            Some("Probe Tip")
        );
        inner_probe.set_tooltip(None);
        assert!(probe_btn.toolTip().is_none());
        inner_probe.close();
        assert!(inner_probe.status_item_for_regression().is_none());

        // Window + TrayIcon coexistence: closing last Window does NOT allow auto-termination while
        // `tray` is retained; closing the last `TrayIcon` triggers clean auto-termination (exit 0).
        assert_eq!(app::retained_window_count_for_test(), 1);
        assert_eq!(app::retained_tray_count_for_test(), 1);
        owner_win.close();
        assert_eq!(app::retained_window_count_for_test(), 0);
        assert!(
            !app::should_terminate_after_last_window_closed_policy(),
            "active TrayIcon must keep app alive after last Window closes"
        );

        eprintln!(
            "tray_runtime_regression: PASS (activation_policy=ok, nspanel=true, \
             collection_behavior=CanJoinAllSpaces|FullScreenAuxiliary|Transient, \
             window_popup_non_key=true, escape_unmounts={}, native_menu_hits={}, \
             custom_menu=ok, dynamic_icon_tooltip=ok, coexistence_keep_alive=ok)",
            tray_popup_unmounts.get(),
            menu_hits.get()
        );

        // Closing the final `TrayIcon` with zero open windows triggers AppKit auto-termination
        // cleanly (exit 0). Schedule `application::exit()` as fallback in case termination is
        // deferred to the run loop.
        tray.close();
        assert_eq!(app::retained_tray_count_for_test(), 0);
        assert!(
            app::should_terminate_after_last_window_closed_policy(),
            "closing last TrayIcon restores auto-termination policy"
        );

        dispatch2::DispatchQueue::main().exec_async(|| {
            application::exit();
        });
    });
}

/// Runs the executable AppKit main-thread regression for the native menu-item ownership boundary.
///
/// A Core `MenuItem` added to a Core `Menu` and then dropped by the caller must keep its native
/// `NSMenuItem` and target alive, keep its explicit enabled state, and fire its callback exactly
/// once through the native `NSMenu::performActionForItemAtIndex` path. Hidden from the ordinary
/// backend API; only the focused `menu_lifetime_runtime` example calls it.
#[cfg(all(feature = "menu-lifetime-regression", target_os = "macos"))]
#[doc(hidden)]
pub fn run_menu_lifetime_regression() {
    use elwindui_core::ui::{Menu, MenuExt, MenuItem, MenuItemExt};
    use std::cell::Cell;
    use std::rc::Rc;

    let _ = init();
    application::run(|| {
        let menu = Menu::new();
        let callback_count = Rc::new(Cell::new(0_u32));

        let item = MenuItem::new();
        item.set_text("Lifetime regression");
        item.set_enabled(true);
        let callback_count_for_item = Rc::clone(&callback_count);
        item.set_on_select(Box::new(move || {
            callback_count_for_item.set(callback_count_for_item.get() + 1);
        }));
        menu.items().add(Rc::clone(&item) as Rc<dyn MenuItemExt>);
        drop(item);

        let menu_peer = elwindui_core::ui::__menu_peer_of(&*menu);
        let native_menu = menu_peer
            .as_any()
            .downcast_ref::<native_ui::menu::AppKitMenuPeer>()
            .expect("AppKit menu peer")
            .ns();
        let native_item = native_menu
            .itemAtIndex(0)
            .expect("menu must retain its native item");
        assert!(
            native_item.target().is_some(),
            "native target must remain alive"
        );
        assert!(
            native_item.isEnabled(),
            "explicit enabled state must remain authoritative"
        );

        native_menu.performActionForItemAtIndex(0);
        assert_eq!(
            callback_count.get(),
            1,
            "native menu selection must fire exactly once"
        );

        eprintln!(
            "menu_lifetime_runtime: PASS (native_item_retained=true, callback_count={})",
            callback_count.get()
        );
        drop(menu);

        run_menu_single_parent_regression();
        run_displayed_menu_bar_regression();
    });
}

/// Issue #326 on AppKit: which menu bar is `NSApplication.mainMenu` while windows and application
/// menus are shown, hidden, closed and dropped, also from inside a native menu action, and that
/// an application menu does not keep the application running.
#[cfg(all(feature = "menu-lifetime-regression", target_os = "macos"))]
fn run_displayed_menu_bar_regression() {
    use elwindui_core::ui::{
        __menu_bar_peer_of, ApplicationMenu, ApplicationMenuExt, ListExt, Menu, MenuBar,
        MenuBarExt, MenuBarItem, MenuBarItemExt, MenuItem, MenuItemExt, Window, WindowExt,
    };
    use objc2::rc::Retained;
    use objc2_app_kit::{
        NSApplication, NSMenu, NSWindow, NSWindowDidBecomeMainNotification,
        NSWindowDidResignMainNotification,
    };
    use objc2_foundation::{NSNotificationCenter, NSNotificationName};
    use std::cell::RefCell;
    use std::rc::{Rc, Weak};

    fn native_window(title: &str) -> Retained<NSWindow> {
        NSApplication::sharedApplication(crate::ffi::mtm())
            .windows()
            .iter()
            .find(|window| window.isVisible() && window.title().to_string() == title)
            .expect("a visible native window with this title")
    }
    /// What AppKit reports when the user clicks a window or switches applications.
    fn notify(name: &NSNotificationName, title: &str) {
        let window = native_window(title);
        unsafe {
            NSNotificationCenter::defaultCenter().postNotificationName_object(name, Some(&window))
        };
    }
    fn native(bar: &MenuBar) -> Retained<NSMenu> {
        __menu_bar_peer_of(bar)
            .as_any()
            .downcast_ref::<native_ui::menu::AppKitMenuBarPeer>()
            .expect("AppKit menu bar peer")
            .inner
            .ns
            .clone()
    }
    fn main_menu() -> Option<Retained<NSMenu>> {
        NSApplication::sharedApplication(crate::ffi::mtm()).mainMenu()
    }
    fn displays(bar: &MenuBar) -> bool {
        main_menu() == Some(native(bar))
    }
    /// A menu bar with one entry, whose command runs `action`.
    fn bar(action: impl Fn() + 'static) -> Rc<MenuBar> {
        let item = MenuItem::new();
        item.set_on_select(Box::new(action));
        let menu = Menu::new();
        menu.add(item);
        let entry = MenuBarItem::new();
        entry.set_submenu(menu);
        let bar = MenuBar::new();
        bar.add(entry);
        bar
    }
    fn select(bar: &NSMenu) {
        let submenu = bar
            .itemAtIndex(1)
            .and_then(|entry| entry.submenu())
            .expect("the entry after the application menu");
        submenu.performActionForItemAtIndex(0);
    }
    fn rejected(action: impl FnOnce()) {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(action))
            .expect_err("a menu in use must be rejected");
    }
    let as_ext = |bar: &Rc<MenuBar>| Some(bar.clone() as Rc<dyn MenuBarExt>);

    // A submenu moves between native entries without AppKit's second-parent exception.
    let (first, second) = (MenuBarItem::new(), MenuBarItem::new());
    let entries = MenuBar::new();
    entries.add(first.clone());
    entries.add(second.clone());
    let entries_ns = native(&entries);
    let submenu_of = |index| {
        entries_ns
            .itemAtIndex(index)
            .and_then(|item| item.submenu())
    };
    let shared = Menu::new();
    first.set_submenu(shared.clone());
    let shared_ns = submenu_of(1).expect("the first entry's submenu");
    rejected(|| second.set_submenu(shared.clone()));
    assert!(submenu_of(1) == Some(shared_ns.clone()) && submenu_of(2).is_none());
    first.set_submenu(Menu::new());
    second.set_submenu(shared.clone());
    assert!(submenu_of(2) == Some(shared_ns.clone()));
    let second_dyn: Rc<dyn MenuBarItemExt> = second.clone();
    assert!(ListExt::remove(&*entries, &second_dyn));
    drop((second, second_dyn));
    first.set_submenu(shared);
    assert!(submenu_of(1) == Some(shared_ns));

    // The front window's menu bar, the application's, then the one already displayed.
    let (bar_a, bar_b, bar_app) = (bar(|| {}), bar(|| {}), bar(|| {}));
    let (a, b, plain) = (Window::new(), Window::new(), Window::new());
    a.set_title("a");
    b.set_title("b");
    plain.set_title("plain");
    let app_menu = ApplicationMenu::new();
    a.set_menu_bar(as_ext(&bar_a));
    b.set_menu_bar(as_ext(&bar_b));
    app_menu.set_menu_bar(as_ext(&bar_app));
    a.show();
    assert!(displays(&bar_a));
    rejected(|| b.set_menu_bar(as_ext(&bar_a)));
    rejected(|| app_menu.set_menu_bar(as_ext(&bar_b)));
    b.show();
    assert!(displays(&bar_b));
    plain.show();
    assert!(
        displays(&bar_b),
        "no candidate keeps the displayed menu bar"
    );
    app_menu.show();
    assert!(displays(&bar_app));
    // Another window comes to the front without `show()`, as by a click.
    let (became, resigned) = unsafe {
        (
            NSWindowDidBecomeMainNotification,
            NSWindowDidResignMainNotification,
        )
    };
    notify(became, "a");
    assert!(displays(&bar_a));
    notify(became, "b");
    assert!(displays(&bar_b));
    // Switching to another application only takes the main status away.
    notify(resigned, "b");
    assert!(displays(&bar_b));
    // A floating Docking pane leaves the menu bar of the window behind it.
    let pane = Window::new();
    pane.set_title("pane");
    pane.__configure_floating_host().expect("floating pane");
    pane.show();
    notify(became, "pane");
    assert!(displays(&bar_b));
    pane.close();
    assert!(displays(&bar_b));
    b.hide();
    notify(became, "a");
    assert!(displays(&bar_a), "the next window after b");
    plain.show();
    assert!(displays(&bar_app));
    app_menu.hide();
    assert!(
        displays(&bar_app),
        "hide() alone leaves nothing else to display"
    );
    app_menu.set_menu_bar(None);
    let standard = main_menu().expect("a standard menu bar");
    assert_eq!(standard.numberOfItems(), 1, "only the application menu");
    app_menu.close();
    app_menu.close();

    // A command that replaces the menu bar it belongs to, then one that closes its window.
    a.set_menu_bar(None);
    let target = Rc::new(RefCell::new(Some(a.clone())));
    let replacement = {
        let target = target.clone();
        bar(move || {
            let window = target.borrow_mut().take().expect("selected once");
            window.close();
        })
    };
    // Only the window owns the bar whose command is running, so the command destroys it.
    let replacing_weak: Rc<RefCell<Weak<MenuBar>>> = Rc::default();
    let replacing = {
        let (target, replacement) = (target.clone(), replacement.clone());
        let itself = replacing_weak.clone();
        bar(move || {
            let window = target.borrow().clone().expect("open");
            window.set_menu_bar(Some(replacement.clone() as Rc<dyn MenuBarExt>));
            assert!(itself.borrow().upgrade().is_none(), "destroyed by itself");
        })
    };
    *replacing_weak.borrow_mut() = Rc::downgrade(&replacing);
    a.set_menu_bar(as_ext(&replacing));
    a.show();
    assert!(displays(&replacing));
    let replacing_ns = native(&replacing);
    drop(replacing);
    select(&replacing_ns);
    assert!(replacing_weak.borrow().upgrade().is_none());
    assert!(displays(&replacement));
    let a_weak = Rc::downgrade(&a);
    drop(a);
    select(&native(&replacement));
    assert!(a_weak.upgrade().is_none(), "the closed window is released");
    assert!(!displays(&replacement));

    // A native close, as from the title bar, frees the menu bar as well.
    b.set_menu_bar(as_ext(&bar_b));
    b.show();
    native_window("b").close();
    plain.set_menu_bar(as_ext(&bar_b));
    plain.show();
    assert!(displays(&bar_b));

    b.close();
    plain.close();

    // The process ends with its last window although an application menu is still shown.
    thread_local! {
        static LAST_WINDOW: RefCell<Option<Rc<Window>>> = const { RefCell::new(None) };
    }
    let window = Window::new();
    window.show();
    LAST_WINDOW.set(Some(window));
    let last = ApplicationMenu::new();
    last.set_menu_bar(as_ext(&bar_a));
    last.show();
    let last_weak = Rc::downgrade(&last);
    drop(last);
    assert!(last_weak.upgrade().is_some(), "retained while shown");
    eprintln!("displayed_menu_bar_runtime: PASS");
    dispatch2::DispatchQueue::main().exec_async(|| {
        let window = LAST_WINDOW.take().expect("still open");
        window.close();
    });
}

/// Issue #323 on AppKit: a `MenuItem` that belongs to native `NSMenu` A is rejected by Core
/// before `NSMenu addItem:` could raise its second-parent exception for B, both native menus stay
/// unchanged, and after an explicit `remove` the same `NSMenuItem` moves to B and still fires.
#[cfg(all(feature = "menu-lifetime-regression", target_os = "macos"))]
fn run_menu_single_parent_regression() {
    use elwindui_core::ui::{__menu_peer_of, ListExt, Menu, MenuItem, MenuItemExt};
    use objc2::rc::Retained;
    use objc2_app_kit::{NSMenu, NSMenuItem};
    use std::cell::Cell;
    use std::rc::Rc;

    fn native(menu: &Menu) -> Retained<NSMenu> {
        __menu_peer_of(menu)
            .as_any()
            .downcast_ref::<native_ui::menu::AppKitMenuPeer>()
            .expect("AppKit menu peer")
            .ns()
    }
    fn entries(menu: &NSMenu) -> Vec<Retained<NSMenuItem>> {
        (0..menu.numberOfItems())
            .map(|index| menu.itemAtIndex(index).expect("native entry"))
            .collect()
    }
    fn rejection(action: impl FnOnce()) -> String {
        let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(action))
            .expect_err("adding an item owned by another live Menu must be rejected");
        error
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| error.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()
    }

    let menu_a = Menu::new();
    let menu_b = Menu::new();
    let item = MenuItem::new();
    item.set_text("Shared");
    let selected = Rc::new(Cell::new(0_u32));
    let selected_for_callback = Rc::clone(&selected);
    item.set_on_select(Box::new(move || {
        selected_for_callback.set(selected_for_callback.get() + 1)
    }));
    menu_a.add(item.clone());

    let (native_a, native_b) = (native(&menu_a), native(&menu_b));
    let native_item = entries(&native_a).pop().expect("A holds the native entry");
    assert_eq!(entries(&native_a).len(), 1);
    assert!(entries(&native_b).is_empty());

    for message in [
        rejection(|| menu_b.add(item.clone())),
        rejection(|| ListExt::insert(&*menu_b, 0, item.clone())),
    ] {
        assert!(
            message.contains("this `MenuItem` already belongs to another `Menu`"),
            "Core diagnostic: {message}"
        );
    }
    assert_eq!((menu_a.len(), menu_b.len()), (1, 0));
    let a_after = entries(&native_a);
    assert!(
        a_after.len() == 1 && Retained::as_ptr(&a_after[0]) == Retained::as_ptr(&native_item),
        "A's native entries are unchanged"
    );
    assert!(
        entries(&native_b).is_empty(),
        "nothing was added to B natively"
    );
    native_a.performActionForItemAtIndex(0);
    assert_eq!(selected.get(), 1, "A still activates the item once");

    let item_dyn: Rc<dyn MenuItemExt> = item.clone();
    assert!(ListExt::remove(&*menu_a, &item_dyn));
    menu_b.add(item.clone());
    assert!(entries(&native_a).is_empty(), "A detached the native entry");
    let b_after = entries(&native_b);
    assert!(
        b_after.len() == 1 && Retained::as_ptr(&b_after[0]) == Retained::as_ptr(&native_item),
        "B holds the same NSMenuItem"
    );
    native_b.performActionForItemAtIndex(0);
    assert_eq!(selected.get(), 2, "B activates the moved item once");

    eprintln!(
        "menu_single_parent_runtime: PASS (rejected_add_insert=2, native_unchanged=true, moved_same_nsmenuitem=true, select_count={})",
        selected.get()
    );
}

/// Runs the executable AppKit main-thread regression for the native input, menu, TabView and
/// Dropdown peers (Issue #313 PRs #319/#320, verified on macOS for Issue #316). Hidden from the
/// ordinary backend API; only the focused `native_peer_runtime` example calls it.
#[cfg(all(feature = "native-peer-regression", target_os = "macos"))]
#[doc(hidden)]
pub fn run_native_peer_regression() {
    let _ = init();
    application::run(|| {
        native_peer_regression::run_all();
        dispatch2::DispatchQueue::main().exec_async(|| {
            objc2_app_kit::NSApplication::sharedApplication(crate::ffi::mtm()).terminate(None);
        });
    });
}

/// Runs the executable AppKit main-thread regression for inactive-host accessibility semantics.
///
/// This is intentionally hidden from the ordinary backend API. It exists so the focused
/// `accessibility_active_host_regression` example can enter AppKit through `application::run`,
/// which is the supported way to make `TreeHost`'s `MainThreadOnly` contract executable.
#[cfg(all(feature = "accessibility-regression", target_os = "macos"))]
#[doc(hidden)]
pub fn run_accessibility_active_host_regression() {
    use elwindui_core::accessibility::{AccessibilityAction, AccessibilityRole};
    use elwindui_core::ui::{ButtonExt, UIElementExt, VerticalLayout};
    use objc2::DefinedClass;
    use objc2_app_kit::NSApplication;
    use std::rc::Rc;

    application::run(|| {
        let actual_button = elwindui_core::ui::Button::new();
        actual_button.set_text("disabled-setter-test");
        actual_button.set_enabled(false);
        let actual_button_id = actual_button.as_ui_element().accessibility_id();
        let actual_button_node: Rc<dyn UIElementExt> = actual_button.clone();
        let actual_button_runtime = elwindui_core::accessibility::AccessibilityRuntime::new();
        let disabled_snapshot = actual_button_runtime.rebuild(&actual_button_node);
        assert!(disabled_snapshot.roots[0].semantics.state.disabled);
        assert!(
            !actual_button_runtime.dispatch_action(actual_button_id, AccessibilityAction::Activate)
        );
        actual_button.set_enabled(true);
        let enabled_snapshot = actual_button_runtime.rebuild(&actual_button_node);
        assert!(!enabled_snapshot.roots[0].semantics.state.disabled);

        let host = host::TreeHost::new();
        let root = VerticalLayout::new();
        root.set_accessibility_role(AccessibilityRole::Button);
        root.set_accessibility_label("inactive-host-test");
        let root_id = root.accessibility_id();
        let root_node: Rc<dyn UIElementExt> = root.clone();
        host.set_tree(root_node);

        let active_snapshot = host.ivars().accessibility_runtime.snapshot();
        assert_eq!(active_snapshot.roots.len(), 1, "active host semantic root");
        assert_eq!(active_snapshot.roots[0].id, root_id);
        assert_eq!(
            host.accessibility_children_count_for_regression(),
            1,
            "active host AX children"
        );

        let stale_element = host.accessibility_element_for(root_id);
        host.set_active(false);
        assert!(
            host.ivars()
                .accessibility_runtime
                .snapshot()
                .roots
                .is_empty(),
            "inactive host snapshot must be empty"
        );
        assert_eq!(
            host.accessibility_children_count_for_regression(),
            0,
            "inactive host AX children must be empty"
        );
        assert!(
            !host
                .ivars()
                .accessibility_runtime
                .dispatch_action(root_id, AccessibilityAction::Activate),
            "stale runtime owner must reject actions"
        );
        let stale_press: bool =
            unsafe { objc2::msg_send![&*stale_element, accessibilityPerformPress] };
        assert!(
            !stale_press,
            "stale synthetic AX element must reject actions"
        );

        root.set_accessibility_label("mutated-while-inactive");
        host.rebuild_accessibility();
        assert!(
            host.ivars()
                .accessibility_runtime
                .snapshot()
                .roots
                .is_empty(),
            "inactive invalidation must not repopulate semantics"
        );

        host.set_active(true);
        let reactivated_snapshot = host.ivars().accessibility_runtime.snapshot();
        assert_eq!(
            reactivated_snapshot.roots.len(),
            1,
            "reactivated semantic root"
        );
        assert_eq!(reactivated_snapshot.roots[0].id, root_id);
        assert_eq!(
            reactivated_snapshot.roots[0].semantics.label.as_deref(),
            Some("mutated-while-inactive")
        );

        eprintln!(
            "accessibility-active-host-regression PASS active=1 inactive=0 stale_action=0 reactivated=1 enabled_setter=PASS id={}",
            root_id.raw()
        );
        dispatch2::DispatchQueue::main().exec_async(|| {
            NSApplication::sharedApplication(crate::ffi::mtm()).terminate(None);
        });
    });
}

thread_local! {
    /// Keeps `NSApp.appearance` following the application environment's `appearance`
    /// (`theme_environment_spec.md` §6a, Issue #370) for the main thread's lifetime.
    static NATIVE_APPEARANCE: std::cell::RefCell<Option<elwindui_core::reactive::Subscription>> =
        const { std::cell::RefCell::new(None) };
    /// The `AppleInterfaceThemeChangedNotification` observer token, kept for the process.
    static SYSTEM_APPEARANCE_OBSERVER: std::cell::RefCell<Option<objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>>> =
        const { std::cell::RefCell::new(None) };
}

/// Maps the application environment's `appearance` to `NSApp.appearance`: `System` clears it
/// (`nil`, follow the system), `Light` / `Dark` select Aqua / DarkAqua. Idempotent.
fn install_native_appearance() {
    if NATIVE_APPEARANCE.with_borrow(Option::is_some) {
        return;
    }
    let subscription =
        elwindui_core::theme::observe_application_appearance(std::rc::Rc::new(|appearance| {
            use elwindui_core::theme::Appearance;
            use objc2_app_kit::{
                NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
            };
            let name = match appearance {
                Appearance::System => None,
                Appearance::Light => Some(unsafe { NSAppearanceNameAqua }),
                Appearance::Dark => Some(unsafe { NSAppearanceNameDarkAqua }),
            };
            let native = name.and_then(NSAppearance::appearanceNamed);
            let app = NSApplication::sharedApplication(crate::ffi::mtm());
            app.setAppearance(native.as_deref());
            // Self-drawn chrome follows the new effective appearance (Issue #370).
            elwindui_core::theme::notify_platform_appearance_changed();
        }));
    NATIVE_APPEARANCE.set(Some(subscription));
    observe_system_appearance();
}

/// Tells self-drawn chrome about OS appearance changes (`AppleInterfaceThemeChangedNotification`,
/// delivered on the main queue). The observer lives for the process.
fn observe_system_appearance() {
    use objc2_foundation::{NSDistributedNotificationCenter, NSOperationQueue, NSString};
    if SYSTEM_APPEARANCE_OBSERVER.with_borrow(Option::is_some) {
        return;
    }
    let name = NSString::from_str("AppleInterfaceThemeChangedNotification");
    let block = block2::RcBlock::new(|_notification| {
        elwindui_core::theme::notify_platform_appearance_changed();
    });
    let observer = unsafe {
        NSDistributedNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(&name),
            None,
            Some(&NSOperationQueue::mainQueue()),
            &block,
        )
    };
    SYSTEM_APPEARANCE_OBSERVER.set(Some(observer));
}
