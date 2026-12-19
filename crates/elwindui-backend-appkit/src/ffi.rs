//! The Objective-C seam: the `MainThreadMarker` accessor and the erased native-view handle
//! (`AnyView`) every other layer passes around instead of a concrete `NSView` subclass.
//!
//! `AnyView` is re-exported at the crate root because `elwindui-codegen` generates references to
//! `elwindui::backend::AnyView` directly — that path must stay stable.

use elwindui_core::base::AsAny;
use elwindui_core::graphics::{Brush, CascadedTextStyle, Color, ComputedTextStyle, TextBackend};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSButton, NSControl, NSPopUpButton, NSScrollView, NSSecureTextField, NSSlider, NSStackView,
    NSSwitch, NSTextField, NSTextView, NSView,
};
use objc2_foundation::{NSRect, NSString};
use std::cell::Cell;
use std::rc::Rc;

pub(crate) fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("elwindui-backend-appkit must run on the main thread")
}

/// The one flat foreground color a handle can actually apply through a plain (non-attributed)
/// `NSColor` setter — same gradient/image degrade as `render::text::foreground_ns_color` (a
/// `Brush::Solid` is exact, anything else falls back to a representative flat color).
fn materialized_text_style(style: &CascadedTextStyle) -> ComputedTextStyle {
    style.materialize(&crate::render::AppKitTextBackend.default_text_style())
}

fn flat_foreground_nscolor(style: &CascadedTextStyle) -> Retained<objc2_app_kit::NSColor> {
    let Some(foreground) = style.foreground.as_ref() else {
        return objc2_app_kit::NSColor::labelColor();
    };
    let color = match foreground {
        Brush::Solid(color) => *color,
        other => crate::render::first_gradient_stop_color(other).unwrap_or(Color::black()),
    };
    objc2_app_kit::NSColor::colorWithSRGBRed_green_blue_alpha(
        color.r as f64 / 255.0,
        color.g as f64 / 255.0,
        color.b as f64 / 255.0,
        color.a as f64 / 255.0,
    )
}

/// The capability a type needs to be usable as an `AnyView` — implemented once per raw native view
/// type (`Retained<NSScrollView>`/`Retained<NSButton>`/`Retained<NSStackView>`) instead of matched
/// on centrally, so a future native leaf only needs its own `impl AppKitHandle`, never a change to
/// `AnyView` itself or to any `match` over it.
pub(crate) trait AppKitHandle: AsAny {
    fn as_nsview(&self) -> Retained<NSView>;

    /// Deliberately a no-op: a real AppKit native control (`NSButton`/`NSTextField`/`NSTextView`/
    /// `NSTabView`/...) has no supported way to take an arbitrary background color without
    /// abandoning native rendering. Forcing `wantsLayer(true)` on these system-drawn controls to
    /// paint a custom `CALayer` background corrupts their own internal Cocoa-managed drawing —
    /// observed as the control's whole content silently disappearing after a later redraw/
    /// appearance-invalidation pass, not merely the wrong color. Native controls on this backend
    /// therefore always keep the system's own Light/Dark-following background; only non-native,
    /// ElwindUI-painted elements (`Window`/layout backgrounds, `Rectangle`, ...) apply an explicit
    /// `Brush` background.
    fn apply_background(&self, _background: Option<&Brush>) {}

    /// Pushes a resolved text style onto the real widget this handle wraps. No-op by default — a
    /// handle with no text of its own (`NSStackView`) simply inherits its font for any *content* it
    /// hosts, not for itself. Called from `NativeControl::sync_text_style`
    /// (`native_ui/control.rs`), itself pulled from `measure_override` — see that method's own doc
    /// comment for why this is pull-based rather than pushed from the storage side.
    fn apply_text_style(&self, _style: &CascadedTextStyle) {}

    /// Whether this handle actually has somewhere to put a text style — used so a font-incapable
    /// native leaf can be told apart from one that silently ignored the request (指示書 §17: never
    /// treat "discarded" as "applied").
    fn supports_text_style(&self) -> bool {
        false
    }
}

impl AppKitHandle for Retained<NSScrollView> {
    fn as_nsview(&self) -> Retained<NSView> {
        Retained::into_super(self.clone())
    }
    fn apply_text_style(&self, style: &CascadedTextStyle) {
        // `ScrollView`'s own document view is `ElwinduiContentRoot` (a nested tree host, not
        // text) — this only actually does anything when the wrapped leaf is `TextArea`'s
        // `NSTextView`, so it's a natural no-op for `ScrollView` itself.
        let Some(document) = self.documentView() else {
            return;
        };
        let Ok(text_view) = document.downcast::<NSTextView>() else {
            return;
        };
        let materialized = materialized_text_style(style);
        text_view.setFont(Some(&crate::render::ns_font(&materialized)));
        text_view.setTextColor(Some(&flat_foreground_nscolor(style)));
        // `character_spacing` isn't applied here: `NSTextView`'s kerning would need a
        // whole-text-storage attribute rewrite (or `typingAttributes`, which only affects text
        // typed *after* this call) rather than a single property setter the way `NSButton`'s
        // attributed-title rebuild works — narrower scope, documented in
        // `docs/design/runtime/text_design.md`, not a silent drop.
    }
    fn supports_text_style(&self) -> bool {
        self.documentView()
            .is_some_and(|d| d.downcast::<NSTextView>().is_ok())
    }
}
/// Covers every widget built on a raw `NSButton`, not just `Button`: `CheckBox`
/// (`NSButtonType::Switch`) and `RadioButton` (`NSButtonType::Radio`) are the same Rust type with
/// a different button type, so they share this one impl too — there is no distinct `Retained<T>`
/// to hang a separate `impl` off, the way `PasswordBox`'s `NSSecureTextField` gets its own.
impl AppKitHandle for Retained<NSButton> {
    fn as_nsview(&self) -> Retained<NSView> {
        let control: Retained<objc2_app_kit::NSControl> = Retained::into_super(self.clone());
        Retained::into_super(control)
    }
    fn apply_text_style(&self, style: &CascadedTextStyle) {
        let materialized = materialized_text_style(style);
        self.setFont(Some(&crate::render::ns_font(&materialized)));
        // A plain `title`/`setFont` pair can't express kerning or an explicit foreground — only
        // an attributed title can. Rebuilding it unconditionally would also silently discard the
        // system's own tinting for special bezel styles, so this only happens when kerning is
        // actually non-zero (the one property a plain title genuinely cannot represent at all).
        if style.character_spacing.is_some_and(|spacing| spacing != 0) || style.foreground.is_some()
        {
            let plain = self.title().to_string();
            let attributed = crate::render::attributed_string(
                &plain,
                &materialized,
                style.foreground.as_ref(),
                elwindui_core::ui::TextAlignment::Left,
                elwindui_core::graphics::TextWrapping::NoWrap,
            );
            self.setAttributedTitle(&attributed);
        } else {
            let plain = self.title();
            self.setTitle(&plain);
        }
    }
    fn supports_text_style(&self) -> bool {
        true
    }
}
impl AppKitHandle for Retained<NSPopUpButton> {
    fn as_nsview(&self) -> Retained<NSView> {
        let button: Retained<NSButton> = Retained::into_super(self.clone());
        let control: Retained<objc2_app_kit::NSControl> = Retained::into_super(button);
        Retained::into_super(control)
    }
    // No `apply_text_style` override — `Dropdown` has no `#[text_style]` prop of its own (F.5);
    // its displayed title is driven entirely by whichever `DropdownItem` is selected, not by an
    // app-set text/font the way `Button`'s title is.
}
impl AppKitHandle for Retained<NSStackView> {
    fn as_nsview(&self) -> Retained<NSView> {
        Retained::into_super(self.clone())
    }
}
impl AppKitHandle for Retained<NSSwitch> {
    fn as_nsview(&self) -> Retained<NSView> {
        let control: Retained<objc2_app_kit::NSControl> = Retained::into_super(self.clone());
        Retained::into_super(control)
    }
    // `NSSwitch` has no title/text of its own (see `ToggleSwitch`'s own doc comment), so it never
    // overrides `apply_text_style`/`supports_text_style` — the trait's defaults (no-op, `false`)
    // are exactly right.
}
impl AppKitHandle for Retained<NSSlider> {
    fn as_nsview(&self) -> Retained<NSView> {
        let control: Retained<objc2_app_kit::NSControl> = Retained::into_super(self.clone());
        Retained::into_super(control)
    }
    // `NSSlider` has no title/text of its own (see `Slider`'s own doc comment), so it never
    // overrides `apply_text_style`/`supports_text_style` — the trait's defaults (no-op, `false`)
    // are exactly right.
}
impl AppKitHandle for Retained<NSTextField> {
    fn as_nsview(&self) -> Retained<NSView> {
        let control: Retained<objc2_app_kit::NSControl> = Retained::into_super(self.clone());
        Retained::into_super(control)
    }
    fn apply_text_style(&self, style: &CascadedTextStyle) {
        let materialized = materialized_text_style(style);
        self.setFont(Some(&crate::render::ns_font(&materialized)));
        self.setTextColor(Some(&flat_foreground_nscolor(style)));
        // Same narrower scope as `NSTextView` above: kerning isn't applied to an editable
        // `NSTextField`'s plain `stringValue` (an `attributedStringValue` rewrite would fight with
        // in-place editing) — documented, not silently dropped.
    }
    fn supports_text_style(&self) -> bool {
        true
    }
}
impl AppKitHandle for Retained<NSSecureTextField> {
    fn as_nsview(&self) -> Retained<NSView> {
        let text_field: Retained<NSTextField> = Retained::into_super(self.clone());
        let control: Retained<objc2_app_kit::NSControl> = Retained::into_super(text_field);
        Retained::into_super(control)
    }
    fn apply_text_style(&self, style: &CascadedTextStyle) {
        let materialized = materialized_text_style(style);
        let text_field: Retained<NSTextField> = Retained::into_super(self.clone());
        // NSSecureTextField renders its password mask using internal glyphs. Applying an
        // arbitrary fallback family can replace those glyphs with missing-glyph boxes, so retain
        // AppKit's system font cascade while preserving size, weight, and width.
        text_field.setFont(Some(&crate::render::secure_text_font(&materialized)));
        text_field.setTextColor(Some(&flat_foreground_nscolor(style)));
        // Like TextBox, character spacing is deliberately unsupported for editable secure text.
    }
    fn supports_text_style(&self) -> bool {
        true
    }
}

/// Everything the generated code can pass as a `Window`/`TabView` child. An `Rc<dyn AppKitHandle>`
/// (not a closed `enum`) so adding a new native leaf never requires touching this type — see
/// `AppKitHandle`'s own doc comment. Re-exported at the crate root (`lib.rs`) since
/// `elwindui-codegen`'s generated code references `elwindui::backend::AnyView` directly.
#[derive(Clone)]
pub struct AnyView {
    handle: Rc<dyn AppKitHandle>,
    /// Shared by every clone, so the host checks the same measurement the owner's peer made.
    measurement: Rc<Cell<Measurement>>,
}

/// The last natural size this view reported to Core (Issue #393).
#[derive(Clone, Copy, Default)]
struct Measurement {
    size: Option<elwindui_core::base::Size>,
    /// The fitting size read for `size`; they differ when `settled_from` supplied `size`.
    reading: elwindui_core::base::Size,
    /// The window backing scale at which `size` was compared with the view's size after its own
    /// AppKit layout. A view outside the host while the scale changes (a deselected tab page) is
    /// thereby compared again once it is back.
    checked_scale: Option<f64>,
    /// The latest provisional reading and the size it settled to. AppKit returns to that reading
    /// when the view leaves its window (a deselected tab page), where it cannot settle; reporting
    /// the settled size then avoids measuring every control twice when the page comes back.
    settled_from: Option<(elwindui_core::base::Size, elwindui_core::base::Size)>,
}

#[cfg(feature = "native-peer-regression")]
thread_local! {
    static FITTING_SIZE_QUERIES: Cell<u32> = const { Cell::new(0) };
}

/// How many native fitting sizes were read since the last call (native peer regression).
#[cfg(feature = "native-peer-regression")]
pub(crate) fn take_fitting_size_queries() -> u32 {
    FITTING_SIZE_QUERIES.take()
}

impl AnyView {
    /// Stable identity of the retained native handle. Reusing its container across relayouts is
    /// essential: AppKit resigns a control that is temporarily removed from its superview.
    pub(crate) fn identity(&self) -> usize {
        Rc::as_ptr(&self.handle) as *const () as usize
    }

    pub(crate) fn as_nsview(&self) -> Retained<NSView> {
        self.handle.as_nsview()
    }

    /// Forwards to the wrapped handle's own `AppKitHandle::apply_text_style` — called by
    /// `NativeControl::sync_text_style` (`native_ui/control.rs`).
    pub(crate) fn apply_text_style(&self, style: &CascadedTextStyle) {
        self.handle.apply_text_style(style);
    }

    /// Forwards to the wrapped handle's own `AppKitHandle::supports_text_style`.
    pub(crate) fn supports_text_style(&self) -> bool {
        self.handle.supports_text_style()
    }

    /// Applies an explicit background or restores the native toolkit default.
    pub(crate) fn apply_background(&self, background: Option<&Brush>) {
        self.handle.apply_background(background);
    }

    /// Sets (or, with `None`, removes) this control's hover tooltip.
    ///
    /// Not an `AppKitHandle` method: `toolTip` lives on `NSView` itself, so one implementation on
    /// the base view covers every wrapped widget and no per-handle `impl` needs to know about it.
    pub(crate) fn set_tooltip(&self, tooltip: Option<&str>) {
        let value = tooltip.map(NSString::from_str);
        self.as_nsview().setToolTip(value.as_deref());
    }

    /// Lets every native leaf's `measure_override` (in `native_ui.rs::NativeControl`) measure any
    /// wrapped widget uniformly through the base `NSView` API (`fittingSize`) regardless of which
    /// concrete widget it wraps.
    pub(crate) fn measure(
        &self,
        _available: elwindui_core::base::Size,
    ) -> elwindui_core::base::Size {
        let reading = self.fitting_size();
        let previous = self.measurement.get();
        let size = match previous.settled_from {
            Some((provisional, settled)) if provisional == reading => settled,
            _ => reading,
        };
        self.measurement.set(Measurement {
            size: Some(size),
            reading,
            checked_scale: None,
            ..previous
        });
        size
    }

    fn fitting_size(&self) -> elwindui_core::base::Size {
        #[cfg(feature = "native-peer-regression")]
        FITTING_SIZE_QUERIES.with(|count| count.set(count.get() + 1));
        let fitting = self.as_nsview().fittingSize();
        elwindui_core::base::Size {
            width: fitting.width as f32,
            height: fitting.height as f32,
        }
    }

    /// Whether the size last reported to Core turned out to be provisional (Issue #393).
    ///
    /// AppKit rounds a control's fitting size for the window's backing scale only once the
    /// control's own `layout` has run in that window, and a content change makes the value
    /// provisional again. This runs that layout and compares. Each measurement is checked once per
    /// backing scale; one made outside a window stays unchecked until there is a window. Only an
    /// `NSControl` has a content-driven size; laying out a native container here could run a nested
    /// `TreeHost`.
    pub(crate) fn measurement_settled_differently(&self) -> bool {
        let measurement = self.measurement.get();
        let Some(measured) = measurement.size else {
            return false;
        };
        let view = self.as_nsview();
        if view.downcast_ref::<NSControl>().is_none() {
            return false;
        }
        let Some(scale) = view.window().map(|window| window.backingScaleFactor()) else {
            return false;
        };
        if measurement.checked_scale == Some(scale) {
            return false;
        }
        view.layoutSubtreeIfNeeded();
        let settled = self.fitting_size();
        self.measurement.set(Measurement {
            checked_scale: Some(scale),
            // Keyed by the actual reading, so a wrong guess made by `measure` is replaced too.
            settled_from: if settled != measured {
                Some((measurement.reading, settled))
            } else {
                measurement.settled_from
            },
            ..measurement
        });
        settled != measured
    }

    /// Whether the size Core holds is the one this view has now, settled in its window. False for a
    /// view whose content changed since it was measured.
    pub(crate) fn holds_settled_size(&self) -> bool {
        let Some(size) = self.measurement.get().size else {
            return false;
        };
        let view = self.as_nsview();
        if view.downcast_ref::<NSControl>().is_none() || view.window().is_none() {
            return false;
        }
        view.layoutSubtreeIfNeeded();
        self.fitting_size() == size
    }

    /// Records the provisional reading AppKit returns to outside a window for a view that held its
    /// settled size until now. Without it, content that was read at its settled size at once (a
    /// change made while shown) would be measured differently once it is detached.
    pub(crate) fn remember_detached_reading(&self) {
        let measurement = self.measurement.get();
        let Some(size) = measurement.size else {
            return;
        };
        if self.as_nsview().window().is_some() {
            return;
        }
        self.measurement.set(Measurement {
            settled_from: Some((self.fitting_size(), size)),
            ..measurement
        });
    }

    /// Positions this native leaf via plain `NSView.setFrame` — called directly by `TreeHost`'s
    /// own render loop below, after `layout_root` and RenderTree reconciliation have produced its
    /// retained native command.
    pub(crate) fn arrange(&mut self, final_rect: elwindui_core::base::Rect) {
        self.as_nsview().setFrame(NSRect::new(
            objc2_foundation::NSPoint::new(final_rect.x as f64, final_rect.y as f64),
            objc2_foundation::NSSize::new(final_rect.width as f64, final_rect.height as f64),
        ));
    }
}

impl<T: AppKitHandle + 'static> From<T> for AnyView {
    fn from(v: T) -> Self {
        AnyView {
            handle: Rc::new(v),
            measurement: Rc::default(),
        }
    }
}
