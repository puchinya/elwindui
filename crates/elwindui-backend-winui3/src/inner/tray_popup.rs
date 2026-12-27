//! Independent frameless WinUI 3 `Window` popup host for `TrayIcon`.
//!
//! Unlike `InnerPopupSurface` (which wraps `Microsoft.UI.Xaml.Controls.Primitives.Popup` and
//! requires an active parent `Window`'s `XamlRoot`), a tray popup must be able to open when zero
//! application windows are visible. Hosting `TreeHost` inside an independent frameless,
//! always-on-top `AppWindow` (`IsShownInSwitchers = false`) keeps full ElwindUI layout, rendering,
//! native controls, reactive bindings, and `PopupDismissAction` working identically with zero open
//! main windows.

use crate::bindings::Microsoft::UI::Windowing::OverlappedPresenter;
use crate::bindings::Microsoft::UI::Xaml::Input::{
    KeyboardAccelerator, KeyboardAcceleratorInvokedEventArgs,
};
use crate::bindings::Microsoft::UI::Xaml::{
    SizeChangedEventHandler, Window as XamlWindow, WindowActivatedEventArgs, WindowActivationState,
};
use crate::ffi::{UiCallbackRegistryOwner, invoke_ui_event_callback};
use crate::host::{TreeHost, TreeHostViewport};
use elwindui_core::base::{Rect, Size};
use elwindui_core::ui::popup::{
    PopupAnchor, PopupDismissPolicy, PopupFocusPolicy, PopupHost, PopupPlacement, PopupRequest,
    PopupSurfaceHandle, calculate_popup_placement,
};
use elwindui_core::ui::{UIElementExt, unmount_subtree};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::{PointInt32, RectInt32, SizeInt32};
use windows::System::VirtualKey;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
use windows::core::Interface;

/// Records a light-dismiss caused by clicking the owning tray icon's own physical rect so the
/// immediately following `Shell_NotifyIconW` click message toggles closed instead of reopening.
#[derive(Default)]
pub(crate) struct TrayToggleSuppressor {
    suppressed_at: Cell<Option<Instant>>,
}

impl TrayToggleSuppressor {
    pub(crate) fn mark_suppressed(&self) {
        self.suppressed_at.set(Some(Instant::now()));
    }

    pub(crate) fn clear(&self) {
        self.suppressed_at.set(None);
    }

    pub(crate) fn take_if_recent(&self) -> bool {
        let Some(when) = self.suppressed_at.take() else {
            return false;
        };
        when.elapsed().as_millis() <= 400
    }
}

pub(crate) struct InnerTrayPopupSurface {
    xaml: XamlWindow,
    content_host: TreeHost,
    content: RefCell<Option<Rc<dyn UIElementExt>>>,
    is_open: Cell<bool>,
    callback_owner: UiCallbackRegistryOwner,
    anchor: PopupAnchor,
    work_area: Rect,
    scale: f64,
    placed_size: Cell<Size>,
    tray_physical_rect: Rc<dyn Fn() -> Option<RECT>>,
    suppressor: Rc<TrayToggleSuppressor>,
}

impl InnerTrayPopupSurface {
    pub(crate) fn show(
        request: PopupRequest,
        scale: f64,
        tray_physical_rect: Rc<dyn Fn() -> Option<RECT>>,
        suppressor: Rc<TrayToggleSuppressor>,
    ) -> Option<Rc<Self>> {
        suppressor.clear();
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let xaml = XamlWindow::new().ok()?;
        let app_window = xaml.AppWindow().ok()?;
        let _ = app_window.SetIsShownInSwitchers(false);
        if let Ok(presenter) = app_window
            .Presenter()
            .and_then(|p| p.cast::<OverlappedPresenter>())
        {
            let _ = presenter.SetBorderAndTitleBar(false, false);
            let _ = presenter.SetIsResizable(false);
            let _ = presenter.SetIsMaximizable(false);
            let _ = presenter.SetIsMinimizable(false);
            let _ = presenter.SetIsAlwaysOnTop(true);
        }

        let content_host = TreeHost::new();
        content_host
            .set_viewport(TreeHostViewport {
                width: None,
                height: None,
            })
            .ok()?;
        let canvas = content_host.canvas();
        let uie: crate::bindings::Microsoft::UI::Xaml::UIElement = canvas.cast().ok()?;
        xaml.SetContent(&uie).ok()?;
        crate::appearance::register_root(&uie);

        let initial_rect = RectInt32 {
            X: (request.position.x as f64 * scale).round() as i32,
            Y: (request.position.y as f64 * scale).round() as i32,
            Width: (request.size.width.max(1.0) as f64 * scale)
                .round()
                .max(1.0) as i32,
            Height: (request.size.height.max(1.0) as f64 * scale)
                .round()
                .max(1.0) as i32,
        };
        let _ = app_window.MoveAndResize(initial_rect);

        let surface = Rc::new(Self {
            xaml,
            content_host,
            content: RefCell::new(None),
            is_open: Cell::new(true),
            callback_owner: UiCallbackRegistryOwner::default(),
            anchor: request.anchor.clone(),
            work_area: request.work_area,
            scale,
            placed_size: Cell::new(request.size),
            tray_physical_rect,
            suppressor,
        });

        // Closed event: ensures teardown if the OS closes the window externally.
        let weak_surface = Rc::downgrade(&surface);
        let closed_id = surface.callback_owner.register_event(Rc::new(move || {
            if let Some(s) = weak_surface.upgrade() {
                s.on_native_closed();
            }
        }));
        surface
            .xaml
            .Closed(&TypedEventHandler::new(move |_, _| {
                invoke_ui_event_callback(closed_id);
                Ok(())
            }))
            .ok()?;

        // Light-dismiss on deactivation and Escape.
        if request.dismiss_policy == PopupDismissPolicy::LightDismiss {
            let weak_surface = Rc::downgrade(&surface);
            let deactivate_id = surface.callback_owner.register_event(Rc::new(move || {
                if let Some(s) = weak_surface.upgrade() {
                    s.on_deactivated();
                }
            }));
            surface
                .xaml
                .Activated(&TypedEventHandler::new(
                    move |_, args: windows::core::Ref<'_, WindowActivatedEventArgs>| {
                        if let Some(args) = args.as_ref() {
                            if args.WindowActivationState().ok()
                                == Some(WindowActivationState::Deactivated)
                            {
                                invoke_ui_event_callback(deactivate_id);
                            }
                        }
                        Ok(())
                    },
                ))
                .ok()?;

            if let Ok(esc) = KeyboardAccelerator::new() {
                let _ = esc.SetKey(VirtualKey::Escape);
                let weak_surface = Rc::downgrade(&surface);
                let esc_id = surface.callback_owner.register_event(Rc::new(move || {
                    if let Some(s) = weak_surface.upgrade() {
                        s.close();
                    }
                }));
                let _ = esc.Invoked(&TypedEventHandler::new(
                    move |_, args: windows::core::Ref<'_, KeyboardAcceleratorInvokedEventArgs>| {
                        if let Some(args) = args.as_ref() {
                            let _ = args.SetHandled(true);
                        }
                        invoke_ui_event_callback(esc_id);
                        Ok(())
                    },
                ));
                if let Ok(accelerators) = uie.KeyboardAccelerators() {
                    let _ = accelerators.Append(&esc);
                }
            }
        }

        // Re-place when native children realize their final natural size.
        let weak_surface = Rc::downgrade(&surface);
        let resize_id = surface.callback_owner.register_event(Rc::new(move || {
            if let Some(s) = weak_surface.upgrade() {
                s.replace_for_realized_size();
            }
        }));
        surface
            .content_host
            .canvas()
            .SizeChanged(&SizeChangedEventHandler::new(move |_, _| {
                invoke_ui_event_callback(resize_id);
                Ok(())
            }))
            .ok()?;

        surface.xaml.Activate().ok()?;

        // Synchronous `Closed` / `Deactivated` may have fired during `Activate()`. Content is
        // still unattached, so returning `None` hands single-unmount ownership cleanly to Core.
        if !surface.is_open.get() {
            return None;
        }

        // Structural setup succeeded: attach and retain `request.content`.
        *surface.content.borrow_mut() = Some(Rc::clone(&request.content));
        surface.content_host.set_tree(Rc::clone(&request.content));
        if !surface.is_open.get() {
            return None;
        }

        if request.focus_policy == PopupFocusPolicy::Root {
            surface.content_host.focus_element(&request.content);
        }
        if !surface.is_open.get() {
            return None;
        }

        Some(surface)
    }

    fn on_deactivated(&self) {
        if !self.is_open.get() {
            return;
        }
        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
            if let Some(rect) = (self.tray_physical_rect)() {
                if cursor.x >= rect.left
                    && cursor.x <= rect.right
                    && cursor.y >= rect.top
                    && cursor.y <= rect.bottom
                {
                    self.suppressor.mark_suppressed();
                }
            }
        }
        self.close();
    }

    fn replace_for_realized_size(&self) {
        if !self.is_open.get() {
            return;
        }
        let Ok(width) = self.content_host.canvas().ActualWidth() else {
            return;
        };
        let Ok(height) = self.content_host.canvas().ActualHeight() else {
            return;
        };
        let realized = Size {
            width: width as f32,
            height: height as f32,
        };
        if !(realized.width > 0.0 && realized.height > 0.0) {
            return;
        }
        let prev = self.placed_size.get();
        if (realized.width - prev.width).abs() < 0.5 && (realized.height - prev.height).abs() < 0.5
        {
            return;
        }
        self.placed_size.set(realized);
        let pos = calculate_popup_placement(
            &self.anchor,
            realized,
            self.work_area,
            PopupPlacement::AutoFlip,
        );
        if let Ok(app_window) = self.xaml.AppWindow() {
            let _ = app_window.Move(PointInt32 {
                X: (pos.x as f64 * self.scale).round() as i32,
                Y: (pos.y as f64 * self.scale).round() as i32,
            });
            let _ = app_window.Resize(SizeInt32 {
                Width: (realized.width as f64 * self.scale).round().max(1.0) as i32,
                Height: (realized.height as f64 * self.scale).round().max(1.0) as i32,
            });
        }
    }

    fn teardown_content(&self) {
        if let Some(content) = self.content.borrow_mut().take() {
            unmount_subtree(&content);
        }
        self.content_host.clear_tree();
    }

    fn on_native_closed(&self) {
        if !self.is_open.replace(false) {
            return;
        }
        self.teardown_content();
    }

    pub(crate) fn is_open(&self) -> bool {
        self.is_open.get()
    }

    pub(crate) fn close(&self) {
        if !self.is_open.replace(false) {
            return;
        }
        self.teardown_content();
        let _ = self.xaml.Close();
    }
}

impl Drop for InnerTrayPopupSurface {
    fn drop(&mut self) {
        self.close();
    }
}

pub(crate) struct WinUI3TrayPopupHandle {
    surface: Rc<InnerTrayPopupSurface>,
}

impl PopupSurfaceHandle for WinUI3TrayPopupHandle {
    fn close(&self) {
        self.surface.close();
    }

    fn is_open(&self) -> bool {
        self.surface.is_open()
    }
}

pub(crate) struct WinUI3TrayPopupHost {
    scale: f64,
    tray_physical_rect: Rc<dyn Fn() -> Option<RECT>>,
    suppressor: Rc<TrayToggleSuppressor>,
}

impl WinUI3TrayPopupHost {
    pub(crate) fn new(
        scale: f64,
        tray_physical_rect: Rc<dyn Fn() -> Option<RECT>>,
        suppressor: Rc<TrayToggleSuppressor>,
    ) -> Self {
        Self {
            scale,
            tray_physical_rect,
            suppressor,
        }
    }
}

impl PopupHost for WinUI3TrayPopupHost {
    fn show_popup(&self, request: PopupRequest) -> Option<Rc<dyn PopupSurfaceHandle>> {
        let surface = InnerTrayPopupSurface::show(
            request,
            self.scale,
            Rc::clone(&self.tray_physical_rect),
            Rc::clone(&self.suppressor),
        )?;
        Some(Rc::new(WinUI3TrayPopupHandle { surface }))
    }
}
