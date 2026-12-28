//! Independent frameless WinUI 3 `Window` popup host for `TrayIcon`.
//!
//! Unlike `InnerPopupSurface` (which wraps `Microsoft.UI.Xaml.Controls.Primitives.Popup` and
//! requires an active parent `Window`'s `XamlRoot`), a tray popup must be able to open when zero
//! application windows are visible. Hosting `TreeHost` inside an independent frameless,
//! always-on-top `AppWindow` (`IsShownInSwitchers = false`) keeps full ElwindUI layout, rendering,
//! native controls, reactive bindings, and `PopupDismissAction` working identically with zero open
//! main windows.

use super::backdrop::{WinUI3SurfaceKind, apply_xaml_window_backdrop};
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
    PopupSurfaceHandle, PopupTeardownScope, calculate_popup_placement,
};
use elwindui_core::ui::{SurfaceBackdrop, UIElementExt, unmount_subtree};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::{PointInt32, RectInt32, SizeInt32};
use windows::System::VirtualKey;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_SWAPBUTTON};
use windows::core::Interface;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToggleState {
    Idle,
    /// Primary mouse press started on the owning tray icon while the popup was open (either
    /// `WM_LBUTTONDOWN` arrived while `popup_open == true`, or `Deactivated` fired while the
    /// primary mouse button was physically pressed inside the tray rect). Consumed deterministically
    /// by the matching `NIN_SELECT` (regardless of hold duration), or reset to `Idle` if a new
    /// `WM_LBUTTONDOWN` arrives after a drag-off cancel.
    DismissedOnPress {
        saw_button_down: bool,
    },
}

/// Deterministic state machine pairing a tray-popup deactivation caused by pressing the owning
/// tray icon with the matching `NIN_SELECT` release (without wall-clock heuristics).
pub(crate) struct TrayToggleTracker {
    popup_open: Cell<bool>,
    state: Cell<ToggleState>,
}

impl Default for TrayToggleTracker {
    fn default() -> Self {
        Self {
            popup_open: Cell::new(false),
            state: Cell::new(ToggleState::Idle),
        }
    }
}

impl TrayToggleTracker {
    pub(crate) fn on_popup_opened(&self) {
        self.popup_open.set(true);
        self.state.set(ToggleState::Idle);
    }

    pub(crate) fn on_popup_closed(&self) {
        self.popup_open.set(false);
    }

    /// Called when `tray_wnd_proc` receives `WM_LBUTTONDOWN`.
    pub(crate) fn on_primary_button_down(&self) {
        if self.popup_open.get() {
            self.state.set(ToggleState::DismissedOnPress {
                saw_button_down: true,
            });
            return;
        }
        match self.state.get() {
            ToggleState::DismissedOnPress {
                saw_button_down: false,
            } => {
                // Paired `WM_LBUTTONDOWN` arriving just after `Activated(Deactivated)` on the same
                // press.
                self.state.set(ToggleState::DismissedOnPress {
                    saw_button_down: true,
                });
            }
            ToggleState::DismissedOnPress {
                saw_button_down: true,
            } => {
                // Previous press was abandoned (e.g. pointer dragged off the tray icon before
                // release). This is a brand-new click, so clear the stale toggle-off mark.
                self.state.set(ToggleState::Idle);
            }
            ToggleState::Idle => {}
        }
    }

    /// Called when the tray popup receives `WindowActivationState::Deactivated`.
    pub(crate) fn on_popup_deactivated(
        &self,
        primary_button_down: bool,
        cursor_in_tray_rect: bool,
    ) {
        self.popup_open.set(false);
        if primary_button_down && cursor_in_tray_rect {
            if self.state.get() == ToggleState::Idle {
                self.state.set(ToggleState::DismissedOnPress {
                    saw_button_down: false,
                });
            }
        }
    }

    /// Called when `tray_wnd_proc` receives `NIN_SELECT`. Returns `true` iff this release completes
    /// the exact press that dismissed the open tray popup.
    pub(crate) fn on_primary_select(&self) -> bool {
        matches!(
            self.state.replace(ToggleState::Idle),
            ToggleState::DismissedOnPress { .. }
        )
    }

    /// Called on keyboard `NIN_KEYSELECT`.
    pub(crate) fn on_key_select(&self) -> bool {
        self.state.set(ToggleState::Idle);
        false
    }

    /// Called on secondary `WM_CONTEXTMENU`.
    pub(crate) fn on_secondary_click(&self) {
        self.state.set(ToggleState::Idle);
    }
}

fn is_primary_mouse_button_down() -> bool {
    unsafe {
        let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
        let vk = if swapped { VK_RBUTTON } else { VK_LBUTTON };
        (GetAsyncKeyState(i32::from(vk.0)) as u16 & 0x8000) != 0
    }
}

pub(crate) struct InnerTrayPopupSurface {
    xaml: XamlWindow,
    content_host: TreeHost,
    content: RefCell<Option<Rc<dyn UIElementExt>>>,
    is_open: Cell<bool>,
    teardown_scope: Option<PopupTeardownScope>,
    callback_owner: UiCallbackRegistryOwner,
    anchor: PopupAnchor,
    work_area: Rect,
    scale: f64,
    placed_size: Cell<Size>,
    tray_physical_rect: Rc<dyn Fn() -> Option<RECT>>,
    toggle_tracker: Rc<TrayToggleTracker>,
}

impl InnerTrayPopupSurface {
    pub(crate) fn show(
        request: PopupRequest,
        scale: f64,
        tray_physical_rect: Rc<dyn Fn() -> Option<RECT>>,
        toggle_tracker: Rc<TrayToggleTracker>,
    ) -> Option<Rc<Self>> {
        struct OpenGuard<'a> {
            tracker: &'a TrayToggleTracker,
            armed: bool,
        }
        impl Drop for OpenGuard<'_> {
            fn drop(&mut self) {
                if self.armed {
                    self.tracker.on_popup_closed();
                }
            }
        }
        toggle_tracker.on_popup_opened();
        let mut open_guard = OpenGuard {
            tracker: &toggle_tracker,
            armed: true,
        };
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
        apply_xaml_window_backdrop(
            &xaml,
            &content_host,
            request.backdrop,
            WinUI3SurfaceKind::TrayPopup,
        );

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
            teardown_scope: request.teardown_scope.clone(),
            callback_owner: UiCallbackRegistryOwner::default(),
            anchor: request.anchor.clone(),
            work_area: request.work_area,
            scale,
            placed_size: Cell::new(request.size),
            tray_physical_rect,
            toggle_tracker: Rc::clone(&toggle_tracker),
        });
        open_guard.armed = false;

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
        // still unattached (`surface.content == None`), so returning `None` hands single-unmount
        // ownership cleanly to Core (`ContextMenuService`).
        if !surface.is_open.get() {
            return None;
        }

        // Structural setup succeeded: from this point on `surface` owns teardown of
        // `request.content`. Attach and retain it before calling `set_tree`.
        *surface.content.borrow_mut() = Some(Rc::clone(&request.content));
        surface.content_host.set_tree(Rc::clone(&request.content));

        // If a synchronous native `Closed` / `Deactivated` fired during `set_tree` or
        // `focus_element`, `surface.on_native_closed()` / `surface.close()` ALREADY ran the single
        // `unmount_subtree` and cleared `content_host`. Returning `Some(surface)` with
        // `surface.is_open() == false` tells Core that teardown already completed so Core does NOT
        // run `unmount_subtree` a second time.
        if surface.is_open.get() && request.focus_policy == PopupFocusPolicy::Root {
            surface.content_host.focus_element(&request.content);
        }

        Some(surface)
    }

    fn on_deactivated(&self) {
        if !self.is_open.get() {
            return;
        }
        let primary_button_down = is_primary_mouse_button_down();
        let mut cursor_in_tray_rect = false;
        if primary_button_down {
            let mut cursor = POINT::default();
            if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
                if let Some(rect) = (self.tray_physical_rect)() {
                    cursor_in_tray_rect = cursor.x >= rect.left
                        && cursor.x <= rect.right
                        && cursor.y >= rect.top
                        && cursor.y <= rect.bottom;
                }
            }
        }
        self.toggle_tracker
            .on_popup_deactivated(primary_button_down, cursor_in_tray_rect);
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
        let _teardown_guard = self.teardown_scope.as_ref().map(PopupTeardownScope::enter);
        self.toggle_tracker.on_popup_closed();
        self.teardown_content();
    }

    pub(crate) fn is_open(&self) -> bool {
        self.is_open.get()
    }

    pub(crate) fn close(&self) {
        if !self.is_open.replace(false) {
            return;
        }
        let _teardown_guard = self.teardown_scope.as_ref().map(PopupTeardownScope::enter);
        self.toggle_tracker.on_popup_closed();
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

    fn set_backdrop(&self, backdrop: SurfaceBackdrop) {
        if self.surface.is_open() {
            apply_xaml_window_backdrop(
                &self.surface.xaml,
                &self.surface.content_host,
                backdrop,
                WinUI3SurfaceKind::TrayPopup,
            );
        }
    }
}

pub(crate) struct WinUI3TrayPopupHost {
    scale: f64,
    tray_physical_rect: Rc<dyn Fn() -> Option<RECT>>,
    toggle_tracker: Rc<TrayToggleTracker>,
}

impl WinUI3TrayPopupHost {
    pub(crate) fn new(
        scale: f64,
        tray_physical_rect: Rc<dyn Fn() -> Option<RECT>>,
        toggle_tracker: Rc<TrayToggleTracker>,
    ) -> Self {
        Self {
            scale,
            tray_physical_rect,
            toggle_tracker,
        }
    }
}

impl PopupHost for WinUI3TrayPopupHost {
    fn show_popup(&self, request: PopupRequest) -> Option<Rc<dyn PopupSurfaceHandle>> {
        let surface = InnerTrayPopupSurface::show(
            request,
            self.scale,
            Rc::clone(&self.tray_physical_rect),
            Rc::clone(&self.toggle_tracker),
        )?;
        Some(Rc::new(WinUI3TrayPopupHandle { surface }))
    }
}

#[cfg(test)]
mod tests {
    use super::TrayToggleTracker;

    #[test]
    fn toggle_tracker_handles_normal_click_long_press_drag_off_keyboard_deactivation_and_consecutive()
     {
        let tracker = TrayToggleTracker::default();

        // 1. Normal click (Deactivated before WM_LBUTTONDOWN, then NIN_SELECT — even after long hold).
        tracker.on_popup_opened();
        tracker.on_popup_deactivated(true, true);
        tracker.on_primary_button_down();
        assert!(tracker.on_primary_select());
        // Consecutive click opens fresh popup.
        assert!(!tracker.on_primary_select());

        // 2. Alternate Win32 ordering (WM_LBUTTONDOWN before Deactivated, then NIN_SELECT).
        tracker.on_popup_opened();
        tracker.on_primary_button_down();
        tracker.on_popup_deactivated(true, true);
        assert!(tracker.on_primary_select());

        // 3. Keyboard focus loss (Alt+Tab) while cursor sits over tray rect must NOT arm toggle.
        tracker.on_popup_opened();
        tracker.on_popup_deactivated(false, true);
        tracker.on_primary_button_down();
        assert!(!tracker.on_primary_select());

        // 4. Drag-off abandon: press on tray dismisses popup, user releases elsewhere (no NIN_SELECT),
        //    later new click starts with a fresh WM_LBUTTONDOWN and must NOT be falsely suppressed.
        tracker.on_popup_opened();
        tracker.on_popup_deactivated(true, true);
        tracker.on_primary_button_down();
        // Dragged off -> no NIN_SELECT. Later new click:
        tracker.on_primary_button_down();
        assert!(!tracker.on_primary_select());

        // 5. Secondary click clears any stale toggle mark.
        tracker.on_popup_opened();
        tracker.on_popup_deactivated(true, true);
        tracker.on_secondary_click();
        assert!(!tracker.on_primary_select());
    }
}
