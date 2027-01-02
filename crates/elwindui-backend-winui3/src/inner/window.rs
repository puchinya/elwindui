//! The XAML `Window` and its content-host wiring.

use super::InnerMenuBar;
use super::backdrop::{WinUI3SurfaceKind, apply_xaml_window_backdrop};
use super::menu::structural;
use crate::bindings;
use crate::bindings::Microsoft::UI::Xaml::Controls::Canvas;
use crate::bindings::Microsoft::UI::Xaml::{
    Window as XamlWindow, WindowEventArgs, WindowSizeChangedEventArgs,
};
use crate::ffi::{
    UiCallbackRegistryOwner, invoke_ui_bool_event_callback, invoke_ui_bounds_event_callback,
    invoke_ui_event_callback, invoke_ui_size_event_callback,
};
use crate::host::{TreeHost, TreeHostViewport};
use elwindui_core::base::Rect;
use elwindui_core::ui::SurfaceBackdrop;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use windows::Graphics::PointInt32;
use windows::core::HSTRING;
use windows::core::Interface;

/// Issue #225: the single place that decides content-host (and, when a menu bar is present,
/// menu-wrapper) sizing from a Window-logical `width`/`height` — shared by
/// `InnerWindow::sync_content_host_to_window_bounds` (bootstrap: before the first `set_tree`, and
/// right after `Activate()`) and the `Window.SizeChanged` handler registered once in `new()`
/// (ongoing resize), so there is exactly one sizing authority rather than two independently
/// computed ones. A non-positive width or negative height is treated as "not yet a real viewport"
/// (e.g. a transient pre-activation `Bounds` of `0x0`) and left unapplied rather than promoted
/// into a permanent `0x0` viewport for `TreeHost::relayout_static`.
fn apply_window_viewport(
    content_host: &TreeHost,
    menu_wrapper: &RefCell<Option<Canvas>>,
    top_inset: &Cell<f64>,
    width: f64,
    height: f64,
) {
    if !(width > 0.0) || !(height >= 0.0) {
        return;
    }
    if let Some(wrapper) = menu_wrapper.borrow().as_ref() {
        let _ = wrapper.SetWidth(width);
        let _ = wrapper.SetHeight(height);
        if let Ok(children) = wrapper.Children() {
            if let Ok(first) = children.GetAt(0) {
                if let Ok(header) = first.cast::<bindings::Microsoft::UI::Xaml::FrameworkElement>()
                {
                    let _ = header.SetWidth(width);
                }
            }
        }
    }
    let content_height = (height - top_inset.get()).max(0.0);
    let _ = content_host.set_viewport(TreeHostViewport {
        width: Some(width),
        height: Some(content_height),
    });
}

/// PR #165 review remediation, A1/T22-T24: pure decision logic for a native `AppWindow.Closing`
/// event, extracted so it is unit-testable without any real WinRT/native window machinery — this
/// crate is `#![cfg(target_os = "windows")]`-gated in its entirety, so a test exercising the real
/// `TypedEventHandler` closure below cannot run outside a Windows environment, but this pure
/// function can be verified anywhere. `try_register_closing_handler`'s closure is a thin wrapper
/// around this and `should_veto_native_close`, below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeCloseDecision {
    /// Let the native close proceed unmodified: either this is the framework's own close
    /// (`framework_initiated_close` — already being handled through `InnerWindow::close()`, T24),
    /// or no close-request handler is installed at all (e.g. `Created`/`Unmounted` state — T21 —
    /// nothing to route through).
    AllowNativeDefault,
    /// A close-request handler is installed and this is a genuine external close attempt —
    /// invoke it; its return value (T22/T23) decides the final outcome via
    /// `should_veto_native_close`.
    InvokeHandler,
}

pub(crate) fn decide_native_close(
    framework_initiated: bool,
    handler_installed: bool,
) -> NativeCloseDecision {
    if framework_initiated || !handler_installed {
        NativeCloseDecision::AllowNativeDefault
    } else {
        NativeCloseDecision::InvokeHandler
    }
}

/// Whether the original native close attempt should be vetoed
/// (`AppWindowClosingEventArgs::SetCancel(true)`), given the close-request handler's own return
/// value. `true` (T22): the framework accepted the close request and is now handling it through
/// its own lifecycle — veto the native attempt. `false` (T23): the generated owner is already
/// gone — allow the native default close to proceed (cancelling here would strand the native
/// window open with no framework owner left to ever close it).
pub(crate) fn should_veto_native_close(handler_result: bool) -> bool {
    handler_result
}

fn clone_bounds_changed_handler(
    handlers: &RefCell<Option<Rc<dyn Fn(Rect)>>>,
) -> Option<Rc<dyn Fn(Rect)>> {
    handlers.borrow().clone()
}

pub(crate) struct InnerWindow {
    /// Issue #254: `Weak` only — the application-layer registry (`crate::app::WINDOWS`) is the
    /// strong lifetime authority for the final owner once `show()` has retained it; this must
    /// never become a strong reference, or the owner/`InnerWindow`/native-window chain would form
    /// a cycle no drop could ever break.
    owner: Weak<dyn elwindui_core::ui::WindowExt>,
    xaml: XamlWindow,
    /// Issue #225: `Rc`-wrapped so the `Window.SizeChanged` handler registered in `new()` can hold
    /// only a `Weak<TreeHost>` — never a strong back-reference to this `InnerWindow`/`Window`,
    /// which the native `Window` itself owns the handler's lifetime alongside.
    content_host: Rc<TreeHost>,
    /// Issue #225: the current menu-bar wrapping `Canvas` (`set_menu_bar`), if any — `None` for
    /// the plain no-menu-bar case. Shared with the `Window.SizeChanged` handler via `Rc` so a
    /// menu bar set after construction is still picked up by the one already-registered handler.
    menu_wrapper: Rc<RefCell<Option<Canvas>>>,
    /// Issue #225: vertical space `set_menu_bar` reserves above the content host (`0.0` when no
    /// menu bar is set). Shared with the `Window.SizeChanged` handler for the same reason as
    /// `menu_wrapper`.
    top_inset: Rc<Cell<f64>>,
    /// Whether `menu_wrapper` holds a menu bar (a floating title uses the same wrapper).
    has_menu_bar: Cell<bool>,
    /// Set by `Window.Closed`: `Window.Content` can no longer be changed.
    native_closed: Rc<Cell<bool>>,
    retained: Cell<bool>,
    always_on_top: Cell<bool>,
    floating_title: RefCell<Option<bindings::Microsoft::UI::Xaml::Controls::TextBlock>>,
    floating_title_window: RefCell<Option<Rc<bindings::Microsoft::UI::Windowing::AppWindow>>>,
    floating_title_subscriptions: RefCell<Vec<elwindui_core::reactive::Subscription>>,
    /// Issue #162 §3.19-§3.23: the common Window close callback a native close affordance
    /// (`AppWindow.Closing`, below) routes through — `Weak<GeneratedWindow>`-capturing, never
    /// `Rc` (acyclic ownership). Wrapped in its own `Rc` so `try_register_closing_handler` can
    /// clone a handle into the event closure without needing a stable reference back to this
    /// `InnerWindow` itself (this struct is embedded by value inside the generated component's
    /// own `base` field, never `Rc`-wrapped on its own).
    close_request_handler: Rc<RefCell<Option<Rc<dyn Fn() -> bool>>>>,
    callback_owner: UiCallbackRegistryOwner,
    /// Issue #162 §3.22: `AppWindow` may not exist yet when `new()` runs (before the window has
    /// ever been shown) — `true` once `AppWindow.Closing` has actually been registered, so `show`
    /// only retries when construction's own best-effort attempt didn't already succeed.
    closing_registered: Cell<bool>,
    /// Issue #162 §3.22 (final requirement): set for the duration of the framework's own
    /// `self.xaml.Close()` call (`close`, below — the tail of the common generated Window close
    /// lifecycle) — `AppWindow.Closing` fires for *any* close, including this one, and the
    /// registered handler (which shares this same `Rc<Cell<bool>>`, for the same "not `Rc`-
    /// wrapped, needs an independently clonable handle" reason `close_request_handler` is
    /// already `Rc`-wrapped) must not treat that as a second, independent user close request.
    framework_initiated_close: Rc<Cell<bool>>,
    bounds_changed_handler: Rc<RefCell<Option<Rc<dyn Fn(Rect)>>>>,
    bounds_changed_registered: Cell<bool>,
    /// Bounds edges requested while no `AppWindow` was available (PR #318 review). Applied in one
    /// `MoveAndResize` as soon as one is, at the latest by `show()`.
    pending_bounds: PendingBounds,
}

impl InnerWindow {
    pub(crate) fn new(owner: Weak<dyn elwindui_core::ui::WindowExt>) -> Self {
        crate::app::trace_startup_phase("window_create_begin");
        let xaml = XamlWindow::new().expect("Window::new");
        let content_host = Rc::new(TreeHost::new());
        let _ = xaml.SetContent(&content_host.as_element());
        crate::appearance::register_root(&content_host.as_element());
        apply_xaml_window_backdrop(
            &xaml,
            &content_host,
            SurfaceBackdrop::System,
            WinUI3SurfaceKind::Window,
        );
        let menu_wrapper: Rc<RefCell<Option<Canvas>>> = Rc::new(RefCell::new(None));
        let top_inset = Rc::new(Cell::new(0.0f64));
        let callback_owner = UiCallbackRegistryOwner::default();

        // Issue #225 (PR #227 post-merge review): the single top-level Window sizing authority —
        // registered once, for the Window's own life, regardless of whether/when a menu bar is
        // later attached. The generated `Window.SizeChanged` delegate (`TypedEventHandler<
        // IInspectable, WindowSizeChangedEventArgs>`) requires `Send`, which an `Rc`-holding
        // closure is not — same reason every other native handler in this crate goes through
        // `crate::ffi`'s numeric-key indirection instead of capturing `Rc` state directly. Unlike
        // PR #227's original version, this goes through `callback_owner.register_size` (not the
        // raw `register_ui_size_event_callback`) so the id is tracked and removed when
        // `callback_owner` — moved into `self` below — drops with this `InnerWindow`; previously
        // the TLS entry (and its captured `menu_wrapper`/`top_inset`/`Weak<TreeHost>` state)
        // outlived the `Window` indefinitely. The `Rc`-capturing logic below (upgrading
        // `Weak<TreeHost>`, reading `menu_wrapper`/`top_inset`) lives in the plain Rust
        // closure handed to `register_size` — never a strong reference back to this
        // `InnerWindow`/`Window`, so it safely no-ops once the content host has actually been
        // dropped, rather than keeping it (or, transitively, this Window) alive.
        {
            let content_host_weak = Rc::downgrade(&content_host);
            let menu_wrapper = Rc::clone(&menu_wrapper);
            let top_inset = Rc::clone(&top_inset);
            let callback_id = callback_owner.register_size(Rc::new(move |width, height| {
                let Some(content_host) = Weak::upgrade(&content_host_weak) else {
                    return;
                };
                apply_window_viewport(&content_host, &menu_wrapper, &top_inset, width, height);
            }));
            let handler = windows::Foundation::TypedEventHandler::new(
                move |_sender, args: windows::core::Ref<'_, WindowSizeChangedEventArgs>| {
                    if let Some(args) = args.as_ref() {
                        if let Ok(size) = args.Size() {
                            invoke_ui_size_event_callback(
                                callback_id,
                                size.Width as f64,
                                size.Height as f64,
                            );
                        }
                    }
                    Ok(())
                },
            );
            let _ = xaml.SizeChanged(&handler);
        }

        let native_closed = Rc::new(Cell::new(false));
        {
            let native_closed = Rc::clone(&native_closed);
            let callback_id =
                callback_owner.register_event(Rc::new(move || native_closed.set(true)));
            let handler = windows::Foundation::TypedEventHandler::new(
                move |_sender, _args: windows::core::Ref<'_, WindowEventArgs>| {
                    invoke_ui_event_callback(callback_id);
                    Ok(())
                },
            );
            let _ = xaml.Closed(&handler);
        }

        let inner = Self {
            owner,
            xaml,
            content_host,
            menu_wrapper,
            top_inset,
            has_menu_bar: Cell::new(false),
            native_closed,
            retained: Cell::new(false),
            always_on_top: Cell::new(false),
            floating_title: RefCell::new(None),
            floating_title_window: RefCell::new(None),
            floating_title_subscriptions: RefCell::new(Vec::new()),
            close_request_handler: Rc::new(RefCell::new(None)),
            callback_owner,
            closing_registered: Cell::new(false),
            framework_initiated_close: Rc::new(Cell::new(false)),
            pending_bounds: PendingBounds::default(),
            bounds_changed_handler: Rc::new(RefCell::new(None)),
            bounds_changed_registered: Cell::new(false),
        };
        // Best-effort: `AppWindow` is commonly already available by construction time, but isn't
        // guaranteed to be (see `closing_registered`'s own doc comment) — `show()` retries.
        inner.try_register_closing_handler();
        inner.try_register_bounds_changed_handler();
        crate::app::trace_startup_phase("window_create_complete");
        inner
    }

    /// Issue #225: applies the Window's current `Bounds` to the content host (and menu wrapper,
    /// if any) right now, if those bounds already represent a real, initialized viewport. Called
    /// from `set_content` (bounds may already be valid if `Window` was shown before its content
    /// was replaced) and from `show()` immediately after `Activate()`, so the very first Core
    /// layout pass does not have to wait for `Window.SizeChanged` to fire at all — it is still the
    /// mechanism for every *subsequent* resize.
    fn sync_content_host_to_window_bounds(&self) {
        let Ok(bounds) = self.xaml.Bounds() else {
            return;
        };
        apply_window_viewport(
            &self.content_host,
            &self.menu_wrapper,
            &self.top_inset,
            bounds.Width as f64,
            bounds.Height as f64,
        );
    }

    /// Issue #162 §3.22: registers `AppWindow.Closing` at most once. A no-op once already
    /// registered, or while `AppWindow` still isn't available (retried from `show`, below).
    fn try_register_closing_handler(&self) {
        if self.closing_registered.get() {
            return;
        }
        let Some(app_window) = self.app_window() else {
            return;
        };
        let close_request_handler = Rc::clone(&self.close_request_handler);
        let framework_initiated_close = Rc::clone(&self.framework_initiated_close);
        let callback_id = self.callback_owner.register_bool_event(Rc::new(move || {
            let handler = close_request_handler.borrow().clone();
            match decide_native_close(framework_initiated_close.get(), handler.is_some()) {
                NativeCloseDecision::AllowNativeDefault => false,
                NativeCloseDecision::InvokeHandler => {
                    let handler = handler
                        .expect("InvokeHandler is only returned when handler_installed was true");
                    should_veto_native_close(handler())
                }
            }
        }));
        let handler = windows::Foundation::TypedEventHandler::new(
            move |_sender,
                  args: windows::core::Ref<
                '_,
                crate::bindings::Microsoft::UI::Windowing::AppWindowClosingEventArgs,
            >| {
                let Some(args) = args.as_ref() else {
                    return Ok(());
                };
                if invoke_ui_bool_event_callback(callback_id) {
                    let _ = args.SetCancel(true);
                }
                Ok(())
            },
        );
        if app_window.Closing(&handler).is_ok() {
            self.closing_registered.set(true);
        }
    }

    /// Registers the AppWindow geometry notification once the native AppWindow exists. The
    /// callback reads the effective native position and size, so programmatic moves and user
    /// drags share the same model-owned bounds publication path.
    ///
    /// Issue #234: `AppWindow.Changed`'s delegate (`TypedEventHandler<AppWindow,
    /// AppWindowChangedEventArgs>`) requires `Send`, which an `Rc`-holding closure is not — same
    /// reason every other native handler in this crate goes through `crate::ffi`'s numeric-key
    /// indirection (see `UiCallbackRegistryOwner::register_bounds`) instead of capturing `Rc`
    /// state directly, as the previous version of this method did (it could not actually compile
    /// against this crate's pinned `windows`/`windows-core` version).
    fn try_register_bounds_changed_handler(&self) {
        if self.bounds_changed_registered.get() {
            return;
        }
        let Some(app_window) = self.app_window() else {
            return;
        };
        let bounds_changed_handler = Rc::clone(&self.bounds_changed_handler);
        let callback_id = self.callback_owner.register_bounds(Rc::new(
            move |x: f32, y: f32, width: f32, height: f32| {
                let bounds = Rect {
                    x,
                    y,
                    width,
                    height,
                };
                if !bounds.x.is_finite()
                    || !bounds.y.is_finite()
                    || !bounds.width.is_finite()
                    || !bounds.height.is_finite()
                    || bounds.width <= 0.0
                    || bounds.height <= 0.0
                {
                    return;
                }
                // Drop the RefCell borrow before invoking the callback. Docking reconciliation
                // refreshes this handler as part of the same retained-host transaction; keeping
                // the temporary borrow alive through the `if let` body would panic when that
                // refresh calls set_bounds_changed_handler.
                let callback = clone_bounds_changed_handler(&bounds_changed_handler);
                if let Some(callback) = callback {
                    callback(bounds);
                }
            },
        ));
        let handler = windows::Foundation::TypedEventHandler::new(
            move |sender: windows::core::Ref<'_, bindings::Microsoft::UI::Windowing::AppWindow>,
                  args: windows::core::Ref<
                '_,
                bindings::Microsoft::UI::Windowing::AppWindowChangedEventArgs,
            >| {
                let Some(args) = args.as_ref() else {
                    return Ok(());
                };
                let position_changed = args.DidPositionChange().unwrap_or(false);
                let size_changed = args.DidSizeChange().unwrap_or(false);
                if !position_changed && !size_changed {
                    return Ok(());
                }
                let Some(observed_window) = sender.as_ref() else {
                    return Ok(());
                };
                let Some(position) = observed_window.Position().ok() else {
                    return Ok(());
                };
                let Some(size) = observed_window.Size().ok() else {
                    return Ok(());
                };
                invoke_ui_bounds_event_callback(
                    callback_id,
                    position.X as f32,
                    position.Y as f32,
                    size.Width as f32,
                    size.Height as f32,
                );
                Ok(())
            },
        );
        if app_window.Changed(&handler).is_ok() {
            self.bounds_changed_registered.set(true);
        }
    }

    /// Replaces the window's whole content tree — see `TreeHost` for how an `Rc<dyn
    /// UIElement>` (layouts/shapes/text mixed freely with native controls, at any nesting depth)
    /// gets reflected into real XAML elements.
    pub(crate) fn set_content(&self, content: Rc<dyn elwindui_core::ui::UIElementExt>) {
        crate::app::trace_startup_phase("window_content_begin");
        // Issue #225: apply a currently-valid Window viewport (if any) before the tree bootstrap
        // that `set_tree` performs synchronously below — a `Window` shown before its content is
        // replaced already has real `Bounds`, and the new tree should not have to wait for the
        // next `SizeChanged` to get one.
        self.sync_content_host_to_window_bounds();
        self.content_host.set_tree(content);
        crate::app::trace_startup_phase("window_content_complete");
    }

    pub(crate) fn set_backdrop(&self, backdrop: SurfaceBackdrop) {
        apply_xaml_window_backdrop(
            &self.xaml,
            &self.content_host,
            backdrop,
            WinUI3SurfaceKind::Window,
        );
    }

    pub(crate) fn set_always_on_top(&self, always_on_top: bool) {
        self.always_on_top.set(always_on_top);
        self.apply_always_on_top();
    }

    fn apply_always_on_top(&self) {
        use crate::bindings::Microsoft::UI::Windowing::OverlappedPresenter;

        if let Some(presenter) = self
            .app_window()
            .and_then(|window| window.Presenter().ok())
            .and_then(|presenter| presenter.cast::<OverlappedPresenter>().ok())
        {
            let _ = presenter.SetIsAlwaysOnTop(self.always_on_top.get());
        }
    }

    pub(crate) fn set_title(&self, title: &str) {
        let _ = self.xaml.SetTitle(&HSTRING::from(title));
        if let Some(text) = self.floating_title.borrow().as_ref() {
            let _ = text.SetText(&HSTRING::from(title));
        }
    }

    /// Docking integration: a native drag surface above the body, with no OS caption.
    /// The drag callbacks only move the AppWindow; no Core document gesture is involved.
    pub(crate) fn configure_floating_title(&self) -> windows::core::Result<()> {
        use bindings::Microsoft::UI::Windowing::OverlappedPresenter;
        use bindings::Microsoft::UI::Xaml::Controls::Primitives::{
            DragCompletedEventHandler, DragDeltaEventHandler, DragStartedEventHandler, Thumb,
        };
        use bindings::Microsoft::UI::Xaml::Controls::{Grid, TextBlock};
        use bindings::Microsoft::UI::Xaml::Media::SolidColorBrush;
        use bindings::Microsoft::UI::Xaml::{HorizontalAlignment, VerticalAlignment};
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

        if self.floating_title.borrow().is_some() {
            return Ok(());
        }
        let app_window = self.xaml.AppWindow()?;
        let presenter = app_window.Presenter()?.cast::<OverlappedPresenter>()?;
        presenter.SetBorderAndTitleBar(true, false)?;
        let title = Grid::new()?;
        title.SetHeight(32.0)?;
        let thumb = Thumb::new()?;
        thumb.SetBackground(&SolidColorBrush::CreateInstanceWithColor(
            windows::UI::Color {
                A: 0,
                R: 0,
                G: 0,
                B: 0,
            },
        )?)?;
        let text = TextBlock::new()?;
        text.SetText(&self.xaml.Title()?)?;
        text.SetFontSize(16.0)?;
        text.SetFontWeight(bindings::winui_text::FontWeight { Weight: 700 })?;
        text.SetHorizontalAlignment(HorizontalAlignment::Center)?;
        text.SetVerticalAlignment(VerticalAlignment::Center)?;
        text.SetIsHitTestVisible(false)?;
        title.Children()?.Append(&thumb)?;
        title.Children()?.Append(&text)?;

        // AppWindow does not provide IWeakReferenceSource on the acceptance host. Keep its
        // handle in a window-owned Rc; callbacks weakly borrow that holder instead of asking
        // the native object for an unsupported weak-reference interface.
        let app_window: Rc<bindings::Microsoft::UI::Windowing::AppWindow> = Rc::new(app_window);
        let offset = Rc::new(Cell::new(None::<PointInt32>));
        let weak_window = Rc::downgrade(&app_window);
        let press_offset = offset.clone();
        let started_id = self.callback_owner.register_event(Rc::new(move || {
            press_offset.set(None);
            let window: Option<Rc<bindings::Microsoft::UI::Windowing::AppWindow>> =
                weak_window.upgrade();
            if let Some(window) = window {
                let mut cursor = POINT::default();
                // SAFETY: `cursor` is valid writable stack storage for the synchronous call.
                if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
                    let position: windows::core::Result<PointInt32> = window.Position();
                    if let Ok(position) = position {
                        press_offset.set(Some(PointInt32 {
                            X: cursor.x - position.X,
                            Y: cursor.y - position.Y,
                        }));
                    }
                }
            }
        }));
        thumb.DragStarted(&DragStartedEventHandler::new(move |_, _| {
            invoke_ui_event_callback(started_id);
            Ok(())
        }))?;
        let weak_window = Rc::downgrade(&app_window);
        let move_offset = offset.clone();
        let moved_id = self.callback_owner.register_event(Rc::new(move || {
            let window: Option<Rc<bindings::Microsoft::UI::Windowing::AppWindow>> =
                weak_window.upgrade();
            if let (Some(window), Some(offset)) = (window, move_offset.get()) {
                let mut cursor = POINT::default();
                // SAFETY: same synchronous writable output contract as the start callback.
                if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
                    let _: windows::core::Result<()> = window.Move(PointInt32 {
                        X: cursor.x - offset.X,
                        Y: cursor.y - offset.Y,
                    });
                }
            }
        }));
        thumb.DragDelta(&DragDeltaEventHandler::new(move |_, _| {
            invoke_ui_event_callback(moved_id);
            Ok(())
        }))?;
        let completed_id = self.callback_owner.register_event(Rc::new(move || {
            offset.set(None);
        }));
        thumb.DragCompleted(&DragCompletedEventHandler::new(move |_, _| {
            invoke_ui_event_callback(completed_id);
            Ok(())
        }))?;
        let outer = Canvas::new()?;
        outer.Children()?.Append(&title)?;
        outer.Children()?.Append(&self.content_host.as_element())?;
        Canvas::SetTop(&self.content_host.as_element(), 32.0)?;
        self.xaml.SetContent(&outer)?;
        crate::appearance::register_root(&outer);
        self.top_inset.set(32.0);
        *self.menu_wrapper.borrow_mut() = Some(outer);
        *self.floating_title.borrow_mut() = Some(text);
        *self.floating_title_window.borrow_mut() = Some(app_window);
        let weak_title = title.downgrade()?;
        let weak_text = self
            .floating_title
            .borrow()
            .as_ref()
            .expect("installed title")
            .downgrade()?;
        let paint = Rc::new(move || {
            use elwindui_core::{
                environment::application_environment,
                theme::{BrushStyle, ResolvedValue},
            };
            let environment = application_environment();
            if let Some(title) = weak_title.upgrade() {
                if let ResolvedValue::Value(elwindui_core::graphics::Brush::Solid(color)) =
                    BrushStyle::WindowBackground.resolve(&environment)
                {
                    if let Ok(brush) = crate::render::solid_color_brush(color) {
                        let _ = title.SetBackground(&brush);
                    }
                } else if let Ok(property) =
                    crate::bindings::Microsoft::UI::Xaml::Controls::Panel::BackgroundProperty()
                {
                    let _ = title.ClearValue(&property);
                }
            }
            if let Some(text) = weak_text.upgrade() {
                if let ResolvedValue::Value(elwindui_core::graphics::Brush::Solid(color)) =
                    BrushStyle::Foreground.resolve(&environment)
                {
                    if let Ok(brush) = crate::render::solid_color_brush(color) {
                        let _ = text.SetForeground(&brush);
                    }
                } else if let Ok(property) =
                    crate::bindings::Microsoft::UI::Xaml::Controls::TextBlock::ForegroundProperty()
                {
                    let _ = text.ClearValue(&property);
                }
            }
        });
        paint();
        *self.floating_title_subscriptions.borrow_mut() =
            elwindui_core::theme::subscribe_semantic_brushes(
                &elwindui_core::environment::application_environment(),
                paint,
            );
        self.sync_content_host_to_window_bounds();
        Ok(())
    }

    /// Places the XAML `MenuBar` above the content host, or removes it. Both elements live in an
    /// outer `Canvas` only while there is a menu bar; a XAML element has one parent, so they always
    /// leave the previous `Canvas` first (Issue #326).
    ///
    /// Issue #225: a `Canvas` does not stretch its children the way `Window.Content` stretches, so
    /// the outer one is stored in `menu_wrapper` and the reserved height in `top_inset`, and the one
    /// `Window.SizeChanged` handler that `new()` registers sizes everything
    /// (`apply_window_viewport`). `sync_content_host_to_window_bounds` applies the current bounds.
    pub(crate) fn set_menu_bar(&self, menu_bar: Option<&InnerMenuBar>) {
        const MENU_BAR_HEIGHT: f64 = 32.0;
        let detached = self.detach_menu_bar();
        if self.native_closed.get() {
            return;
        }
        structural(detached, "Canvas.Children().Clear");
        let content = self.content_host.as_element();
        let top_inset = if menu_bar.is_some() {
            MENU_BAR_HEIGHT
        } else {
            0.0
        };
        structural(Canvas::SetTop(&content, top_inset), "Canvas.SetTop");
        self.top_inset.set(top_inset);
        if let Some(menu_bar) = menu_bar {
            let outer = structural(Canvas::new(), "Canvas");
            let children = structural(outer.Children(), "Canvas.Children");
            structural(children.Append(&menu_bar.xaml), "Canvas.Children().Append");
            structural(children.Append(&content), "Canvas.Children().Append");
            structural(self.xaml.SetContent(&outer), "Window.SetContent");
            crate::appearance::register_root(&outer);
            *self.menu_wrapper.borrow_mut() = Some(outer);
            self.has_menu_bar.set(true);
        } else {
            structural(self.xaml.SetContent(&content), "Window.SetContent");
        }
        self.sync_content_host_to_window_bounds();
    }

    /// Takes the menu bar and the content host out of the outer `Canvas`, so that the menu bar can
    /// be used by another window. Also valid after the native window has closed. A caller that is
    /// tearing the window down ignores a failure: it may run inside `Drop`, where a panic aborts.
    pub(crate) fn detach_menu_bar(&self) -> windows::core::Result<()> {
        if !self.has_menu_bar.replace(false) {
            return Ok(());
        }
        let outer = self.menu_wrapper.borrow_mut().take();
        match outer {
            Some(outer) => outer.Children()?.Clear(),
            None => Ok(()),
        }
    }

    /// Shows the window and, on the first call, hands the final Window owner to
    /// `crate::app::retain_window` so the application layer becomes its strong lifetime authority
    /// until native close is observed (Issue #254). `retained` is set only after retention
    /// actually succeeds.
    pub(crate) fn show(&self) {
        crate::app::trace_startup_phase("window_show_begin");
        self.apply_always_on_top();
        // Issue #162 §3.22: `AppWindow` is guaranteed to exist by this point (this same method's
        // own `apply_always_on_top`/`app_window()` calls above already rely on that) — retry here
        // in case `new()`'s own best-effort attempt ran too early.
        self.try_register_closing_handler();
        self.try_register_bounds_changed_handler();
        // Before `Activate()`, so the window first appears at its requested place and size.
        self.pending_bounds.flush(&self.bounds_target());
        if !self.retained.get() {
            let owner = self.owner.upgrade().expect(
                "InnerWindow::show: internal invariant violated - final Window owner was already dropped before its first show()",
            );
            crate::app::retain_window(owner, &self.xaml);
            self.retained.set(true);
        }
        let _ = self.xaml.Activate();
        // Retry once more in case the `AppWindow` only became available through `Activate()`.
        self.pending_bounds.flush(&self.bounds_target());
        // Issue #225: `Window.Bounds` is commonly already valid immediately after `Activate()` —
        // apply it now rather than waiting for the first `Window.SizeChanged` to fire, so the
        // first Core layout pass after a fresh `show()` does not have to guess at a `0x0`
        // viewport. `Window.SizeChanged` (registered once, in `new()`) remains the mechanism for
        // every subsequent resize, and covers the case where `Bounds` is not valid yet even here.
        self.sync_content_host_to_window_bounds();
        crate::app::trace_startup_phase("window_show_complete");
    }

    pub(crate) fn activate(&self) {
        let _ = self.xaml.Activate();
    }

    /// Visibility only (CI-8 of #80): `AppWindow.Hide()` (Windows App SDK 1.3+, already available
    /// here via `app_window()` for position/size) is the natural counterpart to `show()`'s
    /// `Activate()` — does not close the window or release `crate::app`'s retain-list entry.
    pub(crate) fn hide(&self) {
        if let Some(app_window) = self.app_window() {
            let _ = app_window.Hide();
        }
    }

    /// Releases the native window (CI-8 of #80). `Window.Close()` fires the native `Closed` event
    /// this same `InnerWindow::show()`/`crate::app::retain_window` already registers a handler for
    /// (`crate::app::release_window`), so closing programmatically here reaches the exact same
    /// retain-list cleanup / possible-app-exit path a user clicking the close box already does —
    /// deliberately reusing that reactive path rather than duplicating its bookkeeping.
    pub(crate) fn close(&self) {
        self.floating_title_subscriptions.borrow_mut().clear();
        self.floating_title_window.borrow_mut().take();
        // Issue #162 §3.22: guards the registered `AppWindow.Closing` handler against treating
        // this framework-initiated close as a second, independent user request (see
        // `framework_initiated_close`'s own doc comment). Cleared unconditionally afterward —
        // `self.xaml.Close()` is itself idempotent/safe to call again later were `close()` ever
        // re-entered, and leaving the flag set would incorrectly suppress a *future*, genuinely
        // new close request.
        self.framework_initiated_close.set(true);
        let _ = self.xaml.Close();
        self.framework_initiated_close.set(false);
    }

    #[cfg(test)]
    pub(crate) fn title_for_test(&self) -> String {
        self.xaml
            .Title()
            .map(|title| title.to_string())
            .unwrap_or_default()
    }

    /// Whether `menu_bar` is displayed above the content host, and the content host is displayed.
    #[cfg(test)]
    pub(crate) fn hosts_for_test(&self, menu_bar: Option<&InnerMenuBar>) -> bool {
        let content = self.xaml.Content().expect("Window.Content");
        let host = self.content_host.as_element();
        let Some(menu_bar) = menu_bar else {
            return content == host.cast().expect("UIElement");
        };
        let children = content
            .cast::<Canvas>()
            .and_then(|outer| outer.Children())
            .expect("the outer Canvas");
        children.Size() == Ok(2)
            && children.GetAt(0) == menu_bar.xaml.cast()
            && children.GetAt(1) == host.cast()
    }

    #[cfg(test)]
    pub(crate) fn is_visible_for_test(&self) -> bool {
        self.app_window()
            .and_then(|window| window.IsVisible().ok())
            .unwrap_or(false)
    }

    /// Issue #162 §3.18: closes this window's own active custom popup/context-menu surface, if
    /// any — the owner-Window-close half of the popup-before-owner-content teardown ordering
    /// (`Window::unmount_override`, `native_ui::window.rs`).
    pub(crate) fn close_active_popup(&self) {
        self.content_host.close_active_popup();
    }

    /// Issue #162 §3.19-§3.23: stores (or clears) the common Window close callback
    /// `try_register_closing_handler`'s own registered `AppWindow.Closing` handler consults.
    pub(crate) fn set_close_request_handler(&self, handler: Option<Rc<dyn Fn() -> bool>>) {
        *self.close_request_handler.borrow_mut() = handler;
    }

    pub(crate) fn set_bounds_changed_handler(&self, handler: Option<Rc<dyn Fn(Rect)>>) {
        *self.bounds_changed_handler.borrow_mut() = handler;
        self.try_register_bounds_changed_handler();
    }

    /// `Window.AppWindow` (Windows App SDK 1.3+) already handles the `WinRT.Interop.WindowNative`/
    /// `Win32Interop.GetWindowIdFromWindow` dance internally, so no manual interop is needed here.
    fn app_window(&self) -> Option<bindings::Microsoft::UI::Windowing::AppWindow> {
        self.xaml.AppWindow().ok()
    }

    /// WinUI3's `AppWindow.Position.X`/`.Y` and `AppWindow.Size.Width`/`.Height` are already
    /// top-left-origin, Y increasing downward — unlike `elwindui-backend-appkit`'s `Window`, no
    /// coordinate conversion is needed here. `None` (no `AppWindow` yet, e.g. before the window has
    /// ever been shown) reads back as `0.0`.
    fn bounds_target(&self) -> AppWindowBounds {
        AppWindowBounds(self.app_window())
    }

    /// `AppWindow.Position.X`/`.Y` and `AppWindow.Size.Width`/`.Height` are already
    /// top-left-origin, Y increasing downward, so no coordinate conversion is needed. Before an
    /// `AppWindow` exists, a getter returns the pending requested value, or `0.0`.
    pub(crate) fn left(&self) -> f32 {
        self.pending_bounds
            .get(BoundsEdge::Left, &self.bounds_target())
    }

    pub(crate) fn set_left(&self, left: f32) {
        self.pending_bounds
            .set(BoundsEdge::Left, left, &self.bounds_target());
    }

    /// Applies a complete native window rectangle as one AppWindow operation. Docking uses
    /// this for retained floating-host reconciliation so WinUI3 does not publish a sequence of
    /// intermediate position/size notifications while the model is being synchronized.
    pub(crate) fn set_bounds(&self, bounds: Rect) {
        self.pending_bounds.set_all(bounds, &self.bounds_target());
    }

    pub(crate) fn top(&self) -> f32 {
        self.pending_bounds
            .get(BoundsEdge::Top, &self.bounds_target())
    }

    pub(crate) fn set_top(&self, top: f32) {
        self.pending_bounds
            .set(BoundsEdge::Top, top, &self.bounds_target());
    }

    pub(crate) fn width(&self) -> f32 {
        self.pending_bounds
            .get(BoundsEdge::Width, &self.bounds_target())
    }

    pub(crate) fn set_width(&self, width: f32) {
        self.pending_bounds
            .set(BoundsEdge::Width, width, &self.bounds_target());
    }

    pub(crate) fn height(&self) -> f32 {
        self.pending_bounds
            .get(BoundsEdge::Height, &self.bounds_target())
    }

    pub(crate) fn set_height(&self, height: f32) {
        self.pending_bounds
            .set(BoundsEdge::Height, height, &self.bounds_target());
    }
}

/// One edge of a window rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoundsEdge {
    Left,
    Top,
    Width,
    Height,
}

/// Where window bounds are read from and written to. `None`/`false` while the native window has
/// no `AppWindow` yet. A trait so the pending-bounds logic is testable without XAML.
trait BoundsTarget {
    fn current(&self) -> Option<Rect>;
    fn move_and_resize(&self, bounds: Rect) -> bool;
}

/// The real target: the XAML window's `AppWindow`, when it has one.
struct AppWindowBounds(Option<bindings::Microsoft::UI::Windowing::AppWindow>);

impl BoundsTarget for AppWindowBounds {
    fn current(&self) -> Option<Rect> {
        let app_window = self.0.as_ref()?;
        let position = app_window.Position().ok()?;
        let size = app_window.Size().ok()?;
        Some(Rect {
            x: position.X as f32,
            y: position.Y as f32,
            width: size.Width as f32,
            height: size.Height as f32,
        })
    }

    fn move_and_resize(&self, bounds: Rect) -> bool {
        let Some(app_window) = self.0.as_ref() else {
            return false;
        };
        app_window
            .MoveAndResize(windows::Graphics::RectInt32 {
                X: bounds.x as i32,
                Y: bounds.y as i32,
                Width: bounds.width as i32,
                Height: bounds.height as i32,
            })
            .is_ok()
    }
}

/// Bounds edges requested before the native window could take them (PR #318 review).
///
/// A setter applies its edge immediately when the target is available, merged with the current
/// native values of the other edges (`Move`/`Resize` semantics). When the target is not
/// available, or the native call fails, the edge is kept pending, merged with any other pending
/// edges, and applied in one `MoveAndResize` by [`Self::flush`]. A getter returns the native
/// value when available and the pending value otherwise, so a value is never silently lost.
///
/// Reentrancy (`native_peer_design.md` §6/§7): `MoveAndResize` can synchronously raise
/// `AppWindow.Changed`, whose handler may request newer bounds. Every request bumps
/// `generation`; a flush clears the pending edges only if no request arrived while its native
/// call was in flight, so a stale success never discards a newer, still-unapplied request.
#[derive(Default)]
struct PendingBounds {
    left: Cell<Option<f32>>,
    top: Cell<Option<f32>>,
    width: Cell<Option<f32>>,
    height: Cell<Option<f32>>,
    generation: Cell<u64>,
}

impl PendingBounds {
    fn cell(&self, edge: BoundsEdge) -> &Cell<Option<f32>> {
        match edge {
            BoundsEdge::Left => &self.left,
            BoundsEdge::Top => &self.top,
            BoundsEdge::Width => &self.width,
            BoundsEdge::Height => &self.height,
        }
    }

    fn is_empty(&self) -> bool {
        [&self.left, &self.top, &self.width, &self.height]
            .iter()
            .all(|cell| cell.get().is_none())
    }

    fn get(&self, edge: BoundsEdge, target: &dyn BoundsTarget) -> f32 {
        if let Some(pending) = self.cell(edge).get() {
            return pending;
        }
        target
            .current()
            .map(|bounds| match edge {
                BoundsEdge::Left => bounds.x,
                BoundsEdge::Top => bounds.y,
                BoundsEdge::Width => bounds.width,
                BoundsEdge::Height => bounds.height,
            })
            .unwrap_or(0.0)
    }

    fn bump(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
    }

    fn set(&self, edge: BoundsEdge, value: f32, target: &dyn BoundsTarget) {
        self.cell(edge).set(Some(value));
        self.bump();
        self.flush(target);
    }

    fn set_all(&self, bounds: Rect, target: &dyn BoundsTarget) {
        self.bump();
        self.left.set(Some(bounds.x));
        self.top.set(Some(bounds.y));
        self.width.set(Some(bounds.width));
        self.height.set(Some(bounds.height));
        self.flush(target);
    }

    /// Applies every pending edge in one native operation once the target is available. Keeps
    /// them pending if it is not, if the native call fails, or if a newer request re-entered
    /// while the call was in flight (that request is then flushed on the next attempt).
    fn flush(&self, target: &dyn BoundsTarget) {
        if self.is_empty() {
            return;
        }
        let generation = self.generation.get();
        let Some(current) = target.current() else {
            return;
        };
        let merged = Rect {
            x: self.left.get().unwrap_or(current.x),
            y: self.top.get().unwrap_or(current.y),
            width: self.width.get().unwrap_or(current.width),
            height: self.height.get().unwrap_or(current.height),
        };
        if target.move_and_resize(merged) && self.generation.get() == generation {
            for cell in [&self.left, &self.top, &self.width, &self.height] {
                cell.set(None);
            }
        }
    }
}

#[cfg(test)]
mod pending_bounds_tests {
    use super::*;

    /// A target that becomes available on demand and records native writes.
    struct FakeTarget {
        available: Cell<bool>,
        fail_writes: Cell<bool>,
        bounds: Cell<Rect>,
        writes: RefCell<Vec<Rect>>,
        /// Runs once, inside the next native write, like a synchronous `AppWindow.Changed`.
        reenter: RefCell<Option<Box<dyn FnOnce()>>>,
    }

    impl FakeTarget {
        fn new() -> Self {
            Self {
                available: Cell::new(false),
                fail_writes: Cell::new(false),
                bounds: Cell::new(rect(0.0, 0.0, 0.0, 0.0)),
                writes: RefCell::new(Vec::new()),
                reenter: RefCell::new(None),
            }
        }
    }

    impl BoundsTarget for FakeTarget {
        fn current(&self) -> Option<Rect> {
            self.available.get().then(|| self.bounds.get())
        }
        fn move_and_resize(&self, bounds: Rect) -> bool {
            if !self.available.get() || self.fail_writes.get() {
                return false;
            }
            // The outer write reaches the native window, then the native change event re-enters.
            self.writes.borrow_mut().push(bounds);
            self.bounds.set(bounds);
            let reenter = self.reenter.borrow_mut().take();
            if let Some(reenter) = reenter {
                reenter();
            }
            true
        }
    }

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn edges_set_before_the_app_window_exists_are_applied_once_it_does() {
        let target = FakeTarget::new();
        target.bounds.set(rect(10.0, 20.0, 800.0, 600.0));
        let pending = PendingBounds::default();
        pending.set(BoundsEdge::Left, 150.0, &target);
        pending.set(BoundsEdge::Top, 160.0, &target);
        pending.set(BoundsEdge::Width, 400.0, &target);
        // Nothing reached the native window, and nothing was lost: getters report the request.
        assert!(target.writes.borrow().is_empty());
        assert_eq!(pending.get(BoundsEdge::Left, &target), 150.0);
        assert_eq!(pending.get(BoundsEdge::Height, &target), 0.0);

        // Unavailable -> available: one MoveAndResize, merged with the native height.
        target.available.set(true);
        pending.flush(&target);
        assert_eq!(
            target.writes.borrow().as_slice(),
            [rect(150.0, 160.0, 400.0, 600.0)]
        );
        assert!(pending.is_empty());
        assert_eq!(pending.get(BoundsEdge::Width, &target), 400.0);

        // Nothing pending: a later flush (for example the post-Activate retry) writes nothing.
        pending.flush(&target);
        assert_eq!(target.writes.borrow().len(), 1);
    }

    #[test]
    fn an_available_target_is_written_immediately() {
        let target = FakeTarget::new();
        target.available.set(true);
        target.bounds.set(rect(10.0, 20.0, 800.0, 600.0));
        let pending = PendingBounds::default();
        pending.set(BoundsEdge::Top, 5.0, &target);
        pending.set_all(rect(1.0, 2.0, 3.0, 4.0), &target);
        assert_eq!(
            target.writes.borrow().as_slice(),
            [rect(10.0, 5.0, 800.0, 600.0), rect(1.0, 2.0, 3.0, 4.0)]
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn a_stale_flush_success_keeps_a_newer_reentrant_request_pending() {
        let target = Rc::new(FakeTarget::new());
        target.available.set(true);
        target.bounds.set(rect(0.0, 0.0, 800.0, 600.0));
        let pending = Rc::new(PendingBounds::default());
        // While A's MoveAndResize is in flight, the change handler requests B, and B's own
        // native write fails (for example the window is mid-transition).
        {
            let pending = pending.clone();
            let inner_target = target.clone();
            *target.reenter.borrow_mut() = Some(Box::new(move || {
                inner_target.fail_writes.set(true);
                pending.set(BoundsEdge::Width, 500.0, inner_target.as_ref());
                inner_target.fail_writes.set(false);
            }));
        }
        pending.set_all(rect(10.0, 20.0, 300.0, 200.0), target.as_ref());
        // A reached the native window and succeeded, but B is newer and was not applied: it must
        // survive A's stale success.
        assert_eq!(
            target.writes.borrow().as_slice(),
            [rect(10.0, 20.0, 300.0, 200.0)]
        );
        assert!(!pending.is_empty(), "B must stay pending");
        assert_eq!(pending.get(BoundsEdge::Width, target.as_ref()), 500.0);

        // The next flush (for example the show() retry) applies B.
        pending.flush(target.as_ref());
        assert_eq!(
            target.writes.borrow().last().copied(),
            Some(rect(10.0, 20.0, 500.0, 200.0))
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn a_failed_native_write_stays_pending_and_is_retried() {
        let target = FakeTarget::new();
        target.available.set(true);
        target.fail_writes.set(true);
        target.bounds.set(rect(0.0, 0.0, 800.0, 600.0));
        let pending = PendingBounds::default();
        pending.set(BoundsEdge::Width, 320.0, &target);
        assert!(!pending.is_empty());
        assert_eq!(pending.get(BoundsEdge::Width, &target), 320.0);
        target.fail_writes.set(false);
        pending.flush(&target);
        assert_eq!(
            target.writes.borrow().as_slice(),
            [rect(0.0, 0.0, 320.0, 600.0)]
        );
    }
}

#[cfg(test)]
mod native_close_decision_tests {
    use super::*;

    /// T24: a framework-initiated close (the framework's own `InnerWindow::close()` in progress)
    /// always allows the native default, regardless of whether a handler is installed — the
    /// reentrancy guard takes priority over handler dispatch.
    #[test]
    fn framework_initiated_close_allows_native_default_even_with_handler_installed() {
        assert_eq!(
            decide_native_close(true, true),
            NativeCloseDecision::AllowNativeDefault
        );
        assert_eq!(
            decide_native_close(true, false),
            NativeCloseDecision::AllowNativeDefault
        );
    }

    /// T21: no close-request handler installed (e.g. the generated owner never reached
    /// `mount_override`, or already cleared it in `unmount_override`) allows the native default.
    #[test]
    fn no_handler_installed_allows_native_default() {
        assert_eq!(
            decide_native_close(false, false),
            NativeCloseDecision::AllowNativeDefault
        );
    }

    /// A genuine external close attempt with a handler installed must invoke it.
    #[test]
    fn external_close_with_handler_installed_invokes_handler() {
        assert_eq!(
            decide_native_close(false, true),
            NativeCloseDecision::InvokeHandler
        );
    }

    /// T22: the handler returning `true` (framework accepted and is handling the close) vetoes
    /// the original native close attempt.
    #[test]
    fn handler_accepting_the_close_vetoes_the_native_attempt() {
        assert!(should_veto_native_close(true));
    }

    /// T23: the handler returning `false` (generated owner already gone) allows the native
    /// default close to proceed — this is the exact case A1 originally got wrong (cancelling
    /// unconditionally regardless of the handler's return value).
    #[test]
    fn handler_declining_the_close_allows_native_default() {
        assert!(!should_veto_native_close(false));
    }

    #[test]
    fn bounds_callback_can_replace_handler_during_delivery() {
        let handlers: Rc<RefCell<Option<Rc<dyn Fn(Rect)>>>> = Rc::new(RefCell::new(None));
        let handlers_for_callback = Rc::clone(&handlers);
        *handlers.borrow_mut() = Some(Rc::new(move |_| {
            *handlers_for_callback.borrow_mut() = None;
        }));

        let callback = clone_bounds_changed_handler(&handlers).expect("handler should be cloned");
        callback(Rect {
            x: 10.0,
            y: 20.0,
            width: 300.0,
            height: 200.0,
        });

        assert!(handlers.borrow().is_none());
    }
}
