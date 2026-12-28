//! `elwindui::ui::TrayIcon` — top-level OS system tray / menu bar status item.

use super::*;
use crate::environment::{EnvironmentContext, application_environment};
use crate::graphics::IconSource;
use crate::ui::native::{TrayClickEvent, TrayClickKind, TrayIconPeer, create_native_peer};
use crate::ui::popup::{
    ContextMenuPresentation, ContextMenuService, PopupAnchor, PopupDismissAction,
    PopupSurfaceHandle, PopupTeardownGuard, PopupTeardownScope,
};
use std::cell::OnceCell;

/// Close lifecycle state of a [`TrayIcon`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrayCloseState {
    /// Normal active state (`close()` has not been requested).
    Open,
    /// `close()` has been accepted and teardown is in progress — either waiting for an active popup
    /// open/dismiss frame to finish unwinding or executing `close_popup`, `tray:on_unmount`, and
    /// `peer.close()` / retention release. Backend `application::exit()` loops observe
    /// [`TrayIcon::__is_close_in_progress`] as `true` throughout this entire phase.
    Closing,
    /// `popup` teardown, `tray:on_unmount`, and `peer.close()` have all finished returning.
    Closed,
}

/// Tracks either an in-flight popup/custom-menu open (so `hide`/`close`/`close_popup` can cancel it
/// during `ViewFactory::build` or `PopupHost::show_popup`) or a live open `PopupSurfaceHandle`.
enum ActivePopup {
    Opening {
        session_id: u64,
        cancel: PopupDismissAction,
    },
    Open {
        #[allow(dead_code)]
        session_id: u64,
        handle: Rc<dyn PopupSurfaceHandle>,
        applied_backdrop: Cell<SurfaceBackdrop>,
    },
}

/// `elwindui::ui::TrayIcon`, a top-level host component representing an OS system tray icon
/// (Windows notification area) or menu bar status item (macOS `NSStatusItem`).
///
/// Like [`Window`], `TrayIcon` is deliberately not a [`UIElement`] and cannot be embedded inside a
/// layout tree. Applications can either construct a bare `TrayIcon` directly or declare a
/// declarative host-composition component via `#[elwindui::component(inherits TrayIcon)]`.
///
/// # Properties and interaction
///
/// - `icon`: shareable [`IconSource`] (`SystemIcon` or raster/vector `ImageSource`).
/// - `tooltip`: hover tooltip text; passing `""` clears it.
/// - `menu` / `menu_presentation`: standard [`Menu`] presented as `Native` (default) or `Custom`.
/// - `popup`: deferred [`ViewFactory`] (supports `popup: view! { .. }` in DSL) presented on a
///   tray-anchored popup surface with [`PopupDismissAction`](crate::ui::popup::PopupDismissAction).
/// - `on_click`: primary-click callback.
///
/// `menu` and `popup` may be used individually or simultaneously on the same `TrayIcon` (primary
/// click toggles `popup`, secondary click opens `menu`).
///
/// # Peer lifecycle
///
/// Constructing a `TrayIcon` allocates only Core logical state and does not require
/// `elwindui::init()`. The native [`TrayIconPeer`] is realized lazily once on `show()` in 3-phase
/// order (create peer -> push stored `icon`/`tooltip` -> install click callback). Dropping the
/// `TrayIcon` closes any active popup and calls [`TrayIconPeer::dispose`] once.
#[elwindui_macros::component]
#[prop(icon: Option<crate::graphics::IconSource>)]
#[prop(tooltip: Option<String>)]
#[prop(menu: Option<std::rc::Rc<dyn crate::ui::MenuExt>>)]
#[prop(menu_presentation: crate::ui::popup::ContextMenuPresentation)]
#[prop(popup: Option<crate::ui::ViewFactory>)]
#[prop(popup_backdrop: crate::ui::SurfaceBackdrop)]
#[prop(on_click: fn())]
pub struct TrayIcon {
    /// The most-derived `TrayIcon`: the backend retention registry upgrades it on first `show()`.
    self_weak: Weak<dyn TrayIconExt>,
    /// Strong token dropped on `close()`/`Drop` so [`ViewFactory::build_for_any_owner`] can
    /// mechanically verify liveness via `Weak<dyn Any>` without requiring `UIElementExt`.
    liveness: RefCell<Option<Rc<()>>>,
    peer: OnceCell<Rc<dyn TrayIconPeer>>,
    icon: RefCell<Option<IconSource>>,
    tooltip: RefCell<String>,
    menu: RefCell<Option<Rc<dyn MenuExt>>>,
    menu_presentation: Cell<ContextMenuPresentation>,
    popup: RefCell<Option<ViewFactory>>,
    popup_backdrop: Cell<SurfaceBackdrop>,
    on_click: RefCell<Option<Rc<dyn Fn()>>>,
    environment: RefCell<Option<EnvironmentContext>>,
    close_state: Cell<TrayCloseState>,
    finalize_started: Cell<bool>,
    visible: Cell<bool>,
    popup_activity_depth: Cell<usize>,
    pending_host_teardown: RefCell<Option<Box<dyn FnOnce()>>>,
    next_popup_session: Cell<u64>,
    active_popup: RefCell<Option<ActivePopup>>,
    syncing_popup_backdrop: Cell<bool>,
}

#[elwindui_macros::component]
impl TrayIcon {
    /// Returns the currently configured tray icon source.
    fn icon(&self) -> Option<IconSource> {
        self.as_ui_element().icon.borrow().clone()
    }

    /// Sets or clears the tray icon source.
    fn set_icon(&self, icon: Option<IconSource>) {
        let this = self.as_ui_element();
        *this.icon.borrow_mut() = icon.clone();
        if !this.is_closing_or_closed() {
            if let Some(peer) = this.peer.get().cloned() {
                peer.set_icon(icon);
            }
        }
    }

    /// Returns the currently configured hover tooltip, or `None` if unset/empty.
    fn tooltip(&self) -> Option<String> {
        let tooltip = self.as_ui_element().tooltip.borrow();
        (!tooltip.is_empty()).then(|| tooltip.clone())
    }

    /// Sets the hover tooltip. Passing an empty string clears the tooltip.
    fn set_tooltip(&self, tooltip: &str) {
        let this = self.as_ui_element();
        *this.tooltip.borrow_mut() = tooltip.to_string();
        if !this.is_closing_or_closed() {
            if let Some(peer) = this.peer.get().cloned() {
                peer.set_tooltip((!tooltip.is_empty()).then_some(tooltip));
            }
        }
    }

    /// Returns the currently configured tray menu.
    fn menu(&self) -> Option<Rc<dyn MenuExt>> {
        self.as_ui_element().menu.borrow().clone()
    }

    /// Sets or clears the tray menu.
    fn set_menu(&self, menu: Option<Rc<dyn MenuExt>>) {
        *self.as_ui_element().menu.borrow_mut() = menu;
    }

    /// Returns the presentation mode used for [`Self::menu`].
    fn menu_presentation(&self) -> ContextMenuPresentation {
        self.as_ui_element().menu_presentation.get()
    }

    /// Sets the presentation mode (`Native` or `Custom`) used for [`Self::menu`].
    fn set_menu_presentation(&self, presentation: ContextMenuPresentation) {
        self.as_ui_element().menu_presentation.set(presentation);
    }

    /// Returns the currently configured arbitrary popup factory.
    fn popup(&self) -> Option<ViewFactory> {
        self.as_ui_element().popup.borrow().clone()
    }

    /// Sets or clears the arbitrary popup factory (supports `popup: view! { .. }` in DSL).
    fn set_popup(&self, popup: Option<ViewFactory>) {
        *self.as_ui_element().popup.borrow_mut() = popup;
    }

    /// Returns the backdrop applied to tray popups and custom-rendered tray menus.
    fn popup_backdrop(&self) -> SurfaceBackdrop {
        self.as_ui_element().popup_backdrop.get()
    }

    /// Sets the backdrop applied to tray popups and custom-rendered tray menus.
    ///
    /// When a tray popup or custom tray menu is already open, updates its live surface backdrop
    /// immediately without closing it.
    fn set_popup_backdrop(&self, backdrop: SurfaceBackdrop) {
        let this = self.as_ui_element();
        this.popup_backdrop.set(backdrop);
        this.sync_open_popup_backdrop();
    }

    /// Installs the primary-click callback.
    fn set_on_click(&self, callback: Box<dyn Fn()>) {
        *self.as_ui_element().on_click.borrow_mut() = Some(Rc::from(callback));
    }

    /// Closes or cancels any currently opening or open tray popup or custom menu owned by this
    /// `TrayIcon`.
    ///
    /// Safe to call when no popup is open (no-op) and safe against reentrant dismissal.
    fn close_popup(&self) {
        let this = self.as_ui_element();
        let entry = this.active_popup.borrow_mut().take();
        if let Some(entry) = entry {
            this.with_popup_activity_depth(|| TrayIcon::dismiss_entry(entry));
        }
    }

    /// Shows the tray icon, realizing its native peer on the first call.
    ///
    /// No-op if [`Self::close`] has already been called.
    #[overridable]
    fn show(&self) {
        let this = self.as_ui_element();
        if this.is_closing_or_closed() {
            return;
        }
        this.visible.set(true);
        let peer = this.__tray_icon_peer().clone();
        if this.is_closing_or_closed() || !this.visible.get() {
            return;
        }
        peer.show();
    }

    /// Hides the tray icon and closes/cancels any active tray popup without unmounting component
    /// state. Does nothing before realization beyond closing any open popup and clearing visible
    /// state.
    #[overridable]
    fn hide(&self) {
        let this = self.as_ui_element();
        this.visible.set(false);
        self.close_popup();
        if let Some(peer) = this.peer.get().cloned() {
            peer.hide();
        }
    }

    /// Permanently closes the tray icon, marking terminal state first, closing/cancelling any
    /// active popup, and releasing backend retention. When invoked synchronously while a tray popup
    /// or custom menu is mid-build/mid-show, defers final peer disposal/retention release until the
    /// in-flight popup unwinds and completes `unmount_subtree`, preserving
    /// `popup:on_unmount -> tray:on_unmount -> peer:close`. Repeated calls and subsequent
    /// [`Self::show`] calls are no-ops.
    #[overridable]
    fn close(&self) {
        self.as_ui_element().begin_close(None);
    }

    /// Framework-reserved mount hook mirroring [`Window::mount_override`]. Records this `TrayIcon`'s
    /// effective [`EnvironmentContext`] so tray popups derive from it. User overrides are rejected
    /// at compile time.
    #[overridable]
    fn mount_override(&self, environment: EnvironmentContext) {
        *self.as_ui_element().environment.borrow_mut() = Some(environment);
    }

    /// Framework-reserved unmount hook mirroring [`Window::unmount_override`]. Closes any active
    /// tray popup while the `TrayIcon` is still intact, ahead of generated subscription teardown.
    #[overridable]
    fn unmount_override(&self) {
        self.close_popup();
    }

    fn construct() -> Self {
        Self {
            self_weak: __self_weak.clone(),
            liveness: RefCell::new(Some(Rc::new(()))),
            peer: OnceCell::new(),
            icon: RefCell::new(None),
            tooltip: RefCell::new(String::new()),
            menu: RefCell::new(None),
            menu_presentation: Cell::new(ContextMenuPresentation::Native),
            popup: RefCell::new(None),
            popup_backdrop: Cell::new(SurfaceBackdrop::System),
            on_click: RefCell::new(None),
            environment: RefCell::new(None),
            close_state: Cell::new(TrayCloseState::Open),
            finalize_started: Cell::new(false),
            visible: Cell::new(false),
            popup_activity_depth: Cell::new(0),
            pending_host_teardown: RefCell::new(None),
            next_popup_session: Cell::new(1),
            active_popup: RefCell::new(None),
            syncing_popup_backdrop: Cell::new(false),
        }
    }
}

impl TrayIcon {
    /// Returns the native tray icon peer, realizing it first in 3-phase order if needed.
    ///
    /// # Panics
    ///
    /// Panics when realization is needed and no native backend is registered on this thread, or
    /// the backend does not support `TrayIcon`.
    #[doc(hidden)]
    pub fn __tray_icon_peer(&self) -> &Rc<dyn TrayIconPeer> {
        if let Some(peer) = self.peer.get() {
            return peer;
        }
        // Phase 1: create peer only.
        let peer = create_native_peer("TrayIcon", |factory| {
            factory.create_tray_icon(self.self_weak.clone())
        });
        if self.peer.set(peer).is_err() {
            panic!("elwindui: a TrayIcon's native peer was realized more than once");
        }
        let peer = self.peer.get().expect("peer was just installed");

        // Phase 2: push stored logical state (cloned out first so peer reentrancy is safe).
        let icon = self.icon.borrow().clone();
        if icon.is_some() {
            peer.set_icon(icon);
        }
        let tooltip = self.tooltip.borrow().clone();
        if !tooltip.is_empty() {
            peer.set_tooltip(Some(&tooltip));
        }

        // Phase 3: install native click callback last (capturing only `Weak`).
        let weak_owner = self.self_weak.clone();
        peer.set_on_click_event(Some(Box::new(move |event| {
            let owner: Option<Rc<dyn TrayIconExt>> = weak_owner.upgrade();
            if let Some(owner) = owner {
                owner.as_ui_element().handle_click(event);
            }
        })));
        peer
    }

    /// Whether this `TrayIcon`'s native peer has been realized.
    #[doc(hidden)]
    pub fn __has_tray_icon_peer(&self) -> bool {
        self.peer.get().is_some()
    }

    /// Codegen hook for generated `#[elwindui::component(inherits TrayIcon)]::close()`. Runs or
    /// defers `host_teardown` (`self.unmount()`) together with final peer close/retention release
    /// so an in-flight popup always completes `popup:on_unmount` before `tray:on_unmount` and
    /// `peer:close`.
    #[doc(hidden)]
    pub fn __close_with_host_teardown(&self, host_teardown: Box<dyn FnOnce()>) {
        self.begin_close(Some(host_teardown));
    }

    /// Returns `true` from the moment `close()` is accepted until popup teardown, host teardown
    /// (`tray:on_unmount`), and `peer.close()` / retention release have all finished returning.
    /// Used by backend `application::exit()` loops so they never force-remove or prematurely
    /// terminate a tray that is actively running or deferring its own close teardown.
    #[doc(hidden)]
    pub fn __is_close_in_progress(&self) -> bool {
        self.close_state.get() == TrayCloseState::Closing
    }

    fn is_closing_or_closed(&self) -> bool {
        self.close_state.get() != TrayCloseState::Open
    }

    fn begin_close(&self, host_teardown: Option<Box<dyn FnOnce()>>) {
        if self.close_state.get() != TrayCloseState::Open {
            return;
        }
        self.close_state.set(TrayCloseState::Closing);
        self.visible.set(false);
        if let Some(teardown) = host_teardown {
            *self.pending_host_teardown.borrow_mut() = Some(teardown);
        }
        self.close_popup();
        if self.popup_activity_depth.get() == 0 {
            self.finalize_close();
        }
    }

    fn finalize_close(&self) {
        if self.finalize_started.replace(true) {
            return;
        }
        // Keep `close_state == TrayCloseState::Closing` across BOTH `host_teardown()` and
        // `peer.close()` so a reentrant `application::exit()` from `tray:on_unmount` sees
        // `__is_close_in_progress() == true` and lets `peer.close()` release retention cleanly.
        struct CompleteGuard<'a>(&'a TrayIcon);
        impl Drop for CompleteGuard<'_> {
            fn drop(&mut self) {
                self.0.close_state.set(TrayCloseState::Closed);
            }
        }
        let _complete = CompleteGuard(self);

        let host_teardown = self.pending_host_teardown.borrow_mut().take();
        if let Some(teardown) = host_teardown {
            teardown();
        }
        let _ = self.liveness.borrow_mut().take();
        if let Some(peer) = self.peer.get().cloned() {
            peer.close();
        }
    }

    fn with_popup_activity_depth<R>(&self, f: impl FnOnce() -> R) -> R {
        self.popup_activity_depth
            .set(self.popup_activity_depth.get() + 1);
        struct DepthGuard<'a>(&'a TrayIcon);
        impl Drop for DepthGuard<'_> {
            fn drop(&mut self) {
                let next = self.0.popup_activity_depth.get().saturating_sub(1);
                self.0.popup_activity_depth.set(next);
                if next == 0 && self.0.close_state.get() == TrayCloseState::Closing {
                    self.0.finalize_close();
                }
            }
        }
        let _guard = DepthGuard(self);
        f()
    }

    fn popup_teardown_scope(&self) -> PopupTeardownScope {
        let weak_owner = self.self_weak.clone();
        PopupTeardownScope::new(move || {
            let owner: Option<Rc<dyn TrayIconExt>> = weak_owner.upgrade();
            if let Some(owner) = owner {
                let tray = owner.as_ui_element();
                tray.popup_activity_depth
                    .set(tray.popup_activity_depth.get() + 1);
                PopupTeardownGuard::new(Box::new(move || {
                    let tray = owner.as_ui_element();
                    let next = tray.popup_activity_depth.get().saturating_sub(1);
                    tray.popup_activity_depth.set(next);
                    if next == 0 && tray.close_state.get() == TrayCloseState::Closing {
                        tray.finalize_close();
                    }
                }))
            } else {
                PopupTeardownGuard::new(Box::new(|| {}))
            }
        })
    }

    /// Handles a platform-neutral tray click event according to the Core click-routing contract
    /// (`docs/specs/ui_spec.md` §4 `TrayIcon`, `docs/design/runtime/tray_icon_design.md` §2).
    pub(crate) fn handle_click(&self, event: TrayClickEvent) {
        match event.kind {
            TrayClickKind::Primary => self.handle_primary_click(
                event.anchor,
                event.work_area,
                event.popup_dismissed_by_this_click,
            ),
            TrayClickKind::Secondary => self.handle_secondary_click(event.anchor, event.work_area),
        }
    }

    fn dismiss_entry(entry: ActivePopup) {
        match entry {
            ActivePopup::Opening { cancel, .. } => cancel.dismiss(),
            ActivePopup::Open { handle, .. } => handle.close(),
        }
    }

    fn allocate_popup_session(&self) -> u64 {
        let id = self.next_popup_session.get();
        self.next_popup_session.set(id.wrapping_add(1).max(1));
        id
    }

    fn begin_popup_session(&self, session_id: u64, cancel: PopupDismissAction) {
        let previous = self
            .active_popup
            .borrow_mut()
            .replace(ActivePopup::Opening { session_id, cancel });
        if let Some(previous) = previous {
            self.with_popup_activity_depth(|| Self::dismiss_entry(previous));
        }
    }

    fn sync_open_popup_backdrop(&self) {
        if self.syncing_popup_backdrop.replace(true) {
            // An outer convergence loop is already active; once its in-flight `set_backdrop`
            // returns it will re-read `self.popup_backdrop` and converge to the newest value so an
            // older outer call can never overwrite a newer inner update.
            return;
        }
        struct SyncGuard<'a>(&'a TrayIcon);
        impl Drop for SyncGuard<'_> {
            fn drop(&mut self) {
                self.0.syncing_popup_backdrop.set(false);
            }
        }
        let _guard = SyncGuard(self);

        loop {
            if self.is_closing_or_closed() || !self.visible.get() {
                break;
            }
            let desired = self.popup_backdrop.get();
            let next_handle = {
                let active = self.active_popup.borrow();
                match active.as_ref() {
                    Some(ActivePopup::Open {
                        handle,
                        applied_backdrop,
                        ..
                    }) if handle.is_open() => {
                        if applied_backdrop.get() == desired {
                            None
                        } else {
                            applied_backdrop.set(desired);
                            Some(Rc::clone(handle))
                        }
                    }
                    _ => None,
                }
            };
            let Some(handle) = next_handle else {
                break;
            };
            handle.set_backdrop(desired);
        }
    }

    fn finish_popup_session(
        &self,
        session_id: u64,
        result: Option<(Rc<dyn PopupSurfaceHandle>, SurfaceBackdrop)>,
    ) {
        match result {
            Some((handle, requested_backdrop)) => {
                let should_install = !self.is_closing_or_closed()
                    && self.visible.get()
                    && matches!(
                        self.active_popup.borrow().as_ref(),
                        Some(ActivePopup::Opening { session_id: id, .. }) if *id == session_id
                    );
                if should_install {
                    *self.active_popup.borrow_mut() = Some(ActivePopup::Open {
                        session_id,
                        handle,
                        applied_backdrop: Cell::new(requested_backdrop),
                    });
                    self.sync_open_popup_backdrop();
                } else {
                    // Cancelled, closed, hidden, or superseded by a newer session: close this late
                    // handle without clobbering the current `active_popup` slot and without
                    // forwarding late backdrop updates to it.
                    handle.close();
                }
            }
            None => {
                let is_ours = matches!(
                    self.active_popup.borrow().as_ref(),
                    Some(ActivePopup::Opening { session_id: id, .. }) if *id == session_id
                );
                if is_ours {
                    let _ = self.active_popup.borrow_mut().take();
                }
            }
        }
    }

    fn take_if_still_open(&self) -> Option<ActivePopup> {
        let existing = self.active_popup.borrow_mut().take();
        match existing {
            Some(ActivePopup::Opening { session_id, cancel }) => {
                Some(ActivePopup::Opening { session_id, cancel })
            }
            Some(ActivePopup::Open {
                session_id,
                handle,
                applied_backdrop,
            }) if handle.is_open() => Some(ActivePopup::Open {
                session_id,
                handle,
                applied_backdrop,
            }),
            _ => None,
        }
    }

    fn effective_environment(&self) -> EnvironmentContext {
        self.environment
            .borrow()
            .clone()
            .unwrap_or_else(application_environment)
    }

    fn owner_any_weak(&self) -> Weak<dyn Any> {
        match self.liveness.borrow().as_ref() {
            Some(token) => {
                let any_rc: Rc<dyn Any> = token.clone();
                Rc::downgrade(&any_rc)
            }
            None => Weak::<()>::new(),
        }
    }

    fn open_menu(&self, menu: &Rc<dyn MenuExt>, anchor: &PopupAnchor, work_area: Rect) {
        if self.is_closing_or_closed() || !self.visible.get() {
            return;
        }
        let Some(peer) = self.peer.get().cloned() else {
            return;
        };
        match self.menu_presentation.get() {
            ContextMenuPresentation::Native => {
                let menu_peer = __menu_peer_of(&**menu);
                peer.show_native_menu(menu_peer, anchor);
            }
            ContextMenuPresentation::Custom => {
                let host = peer.popup_host();
                let session_id = self.allocate_popup_session();
                let teardown_scope = Some(self.popup_teardown_scope());
                self.with_popup_activity_depth(|| {
                    let result = ContextMenuService::open_custom_menu_with_cancel(
                        host.as_ref(),
                        &**menu,
                        anchor,
                        work_area,
                        || self.popup_backdrop.get(),
                        teardown_scope,
                        |cancel| self.begin_popup_session(session_id, cancel),
                    );
                    self.finish_popup_session(session_id, result);
                });
            }
        }
    }

    fn handle_primary_click(
        &self,
        anchor: PopupAnchor,
        work_area: Rect,
        popup_dismissed_by_this_click: bool,
    ) {
        if self.is_closing_or_closed() || !self.visible.get() {
            return;
        }
        let has_popup = self.popup.borrow().is_some();
        let on_click = self.on_click.borrow().clone();

        if has_popup {
            let open_entry = self.take_if_still_open();
            if open_entry.is_some() || popup_dismissed_by_this_click {
                if let Some(entry) = open_entry {
                    self.with_popup_activity_depth(|| Self::dismiss_entry(entry));
                }
                if !self.is_closing_or_closed() {
                    if let Some(callback) = on_click {
                        callback();
                    }
                }
                return;
            }
            if let Some(callback) = on_click {
                callback();
            }
            // Re-check after `on_click` so callbacks that called `hide()`/`close()` or cleared
            // `popup` are honored cleanly without reopening.
            if self.is_closing_or_closed() || !self.visible.get() {
                return;
            }
            let template = self.popup.borrow().clone();
            let Some(template) = template else {
                return;
            };
            let Some(peer) = self.peer.get().cloned() else {
                return;
            };
            let host = peer.popup_host();
            let owner_weak = self.owner_any_weak();
            let environment = self.effective_environment();
            let session_id = self.allocate_popup_session();
            let teardown_scope = Some(self.popup_teardown_scope());
            self.with_popup_activity_depth(|| {
                let result = ContextMenuService::open_custom_popup_for_host_with_cancel(
                    host.as_ref(),
                    &owner_weak,
                    &template,
                    &anchor,
                    environment,
                    work_area,
                    || self.popup_backdrop.get(),
                    teardown_scope,
                    |cancel| self.begin_popup_session(session_id, cancel),
                );
                self.finish_popup_session(session_id, result);
            });
            return;
        }

        // No `popup`: close any open custom menu first.
        if let Some(entry) = self.take_if_still_open() {
            self.with_popup_activity_depth(|| Self::dismiss_entry(entry));
        }
        if self.is_closing_or_closed() || !self.visible.get() {
            return;
        }
        if let Some(callback) = on_click {
            callback();
        } else {
            // Clone `menu` in its own statement so `self.menu`'s RefCell borrow drops BEFORE
            // `open_menu` (native menus may synchronously invoke `on_select` which mutates `menu`).
            let menu = self.menu.borrow().clone();
            if let Some(menu) = menu {
                self.open_menu(&menu, &anchor, work_area);
            }
        }
    }

    fn handle_secondary_click(&self, anchor: PopupAnchor, work_area: Rect) {
        if self.is_closing_or_closed() || !self.visible.get() {
            return;
        }
        if let Some(entry) = self.take_if_still_open() {
            self.with_popup_activity_depth(|| Self::dismiss_entry(entry));
        }
        if self.is_closing_or_closed() || !self.visible.get() {
            return;
        }
        // Clone `menu` in its own statement so `self.menu`'s RefCell borrow drops BEFORE
        // `open_menu`.
        let menu = self.menu.borrow().clone();
        if let Some(menu) = menu {
            self.open_menu(&menu, &anchor, work_area);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.close_state.set(TrayCloseState::Closed);
        self.visible.set(false);
        let _ = self.pending_host_teardown.borrow_mut().take();
        let entry = self.active_popup.borrow_mut().take();
        if let Some(entry) = entry {
            Self::dismiss_entry(entry);
        }
        let _ = self.liveness.borrow_mut().take();
        if let Some(peer) = self.peer.get() {
            peer.dispose();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::SystemIcon;
    use crate::ui::native::{
        MenuItemPeer, MenuPeer, NativePeerFactory, clear_native_peer_factory,
        register_native_peer_factory,
    };
    use crate::ui::popup::{PopupDismissActionKey, PopupHost, PopupRequest};

    struct MockMenuItemPeer {
        on_select: RefCell<Option<Rc<dyn Fn()>>>,
    }
    impl MenuItemPeer for MockMenuItemPeer {
        fn set_text(&self, _text: &str) {}
        fn set_icon(&self, _icon: Option<IconSource>) {}
        fn set_shortcut(&self, _shortcut: &str) {}
        fn set_enabled(&self, _enabled: bool) {}
        fn set_on_select(&self, callback: Option<Box<dyn Fn()>>) {
            *self.on_select.borrow_mut() = callback.map(Rc::from);
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    struct MockMenuPeer {
        items: RefCell<Vec<Rc<dyn MenuItemPeer>>>,
    }
    impl MenuPeer for MockMenuPeer {
        fn set_items(&self, items: &[Rc<dyn MenuItemPeer>]) {
            *self.items.borrow_mut() = items.to_vec();
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    struct MockPopupHandle {
        open: Cell<bool>,
        content: RefCell<Option<Rc<dyn UIElementExt>>>,
        teardown_scope: Option<PopupTeardownScope>,
        on_detach: Option<Rc<dyn Fn()>>,
        close_calls: Rc<Cell<usize>>,
        live_backdrops: RefCell<Vec<SurfaceBackdrop>>,
        on_set_backdrop: Option<Rc<dyn Fn(SurfaceBackdrop)>>,
    }

    impl PopupSurfaceHandle for MockPopupHandle {
        fn close(&self) {
            if self.open.replace(false) {
                let _teardown_guard = self.teardown_scope.as_ref().map(PopupTeardownScope::enter);
                self.close_calls.set(self.close_calls.get() + 1);
                if let Some(content) = self.content.borrow_mut().take() {
                    unmount_subtree(&content);
                }
                if let Some(on_detach) = &self.on_detach {
                    on_detach();
                }
            }
        }

        fn is_open(&self) -> bool {
            self.open.get()
        }

        fn set_backdrop(&self, backdrop: SurfaceBackdrop) {
            self.live_backdrops.borrow_mut().push(backdrop);
            if let Some(hook) = &self.on_set_backdrop {
                hook(backdrop);
            }
        }
    }

    struct MockPopupHost {
        fail_show: Cell<bool>,
        dismiss_during_show: Cell<bool>,
        sync_native_close_after_attach: Cell<bool>,
        on_show_hook: RefCell<Option<Rc<dyn Fn()>>>,
        on_detach_hook: RefCell<Option<Rc<dyn Fn()>>>,
        on_set_backdrop_hook: RefCell<Option<Rc<dyn Fn(SurfaceBackdrop)>>>,
        show_calls: Cell<usize>,
        close_calls: Rc<Cell<usize>>,
        last_backdrop: Cell<Option<SurfaceBackdrop>>,
        last_handle: RefCell<Option<Rc<MockPopupHandle>>>,
        all_handles: RefCell<Vec<Rc<MockPopupHandle>>>,
    }

    impl MockPopupHost {
        fn new() -> Rc<Self> {
            Rc::new(Self {
                fail_show: Cell::new(false),
                dismiss_during_show: Cell::new(false),
                sync_native_close_after_attach: Cell::new(false),
                on_show_hook: RefCell::new(None),
                on_detach_hook: RefCell::new(None),
                on_set_backdrop_hook: RefCell::new(None),
                show_calls: Cell::new(0),
                close_calls: Rc::new(Cell::new(0)),
                last_backdrop: Cell::new(None),
                last_handle: RefCell::new(None),
                all_handles: RefCell::new(Vec::new()),
            })
        }
    }

    impl PopupHost for MockPopupHost {
        fn show_popup(&self, request: PopupRequest) -> Option<Rc<dyn PopupSurfaceHandle>> {
            self.show_calls.set(self.show_calls.get() + 1);
            self.last_backdrop.set(Some(request.backdrop));
            if self.dismiss_during_show.get() {
                if let Some(env) = request.content.environment_context() {
                    if let Some(dismiss) = env.get::<PopupDismissActionKey>() {
                        dismiss.dismiss();
                    }
                }
            }
            let hook = self.on_show_hook.borrow().clone();
            if let Some(hook) = hook {
                hook();
            }
            if self.fail_show.get() {
                return None;
            }
            let handle = Rc::new(MockPopupHandle {
                open: Cell::new(true),
                content: RefCell::new(Some(request.content)),
                teardown_scope: request.teardown_scope,
                on_detach: self.on_detach_hook.borrow().clone(),
                close_calls: Rc::clone(&self.close_calls),
                live_backdrops: RefCell::new(Vec::new()),
                on_set_backdrop: self.on_set_backdrop_hook.borrow().clone(),
            });
            if self.sync_native_close_after_attach.get() {
                // Simulates WinUI `InnerTrayPopupSurface::show` attaching content, then receiving a
                // synchronous native `Closed`/`Deactivated` during `set_tree`/`focus_element` that
                // runs `teardown_content()` (single `unmount_subtree`) and returns `Some(closed)`.
                handle.close();
            }
            self.all_handles.borrow_mut().push(Rc::clone(&handle));
            *self.last_handle.borrow_mut() = Some(Rc::clone(&handle));
            Some(handle)
        }
    }

    struct MockTrayPeer {
        log: RefCell<Vec<String>>,
        icon: RefCell<Option<IconSource>>,
        tooltip: RefCell<Option<String>>,
        click_cb: RefCell<Option<Rc<dyn Fn(TrayClickEvent)>>>,
        on_close_hook: RefCell<Option<Rc<dyn Fn()>>>,
        native_menu_shows: Cell<usize>,
        select_first_menu_item_synchronously: Cell<bool>,
        popup_host: Rc<MockPopupHost>,
        disposed: Cell<bool>,
    }

    impl MockTrayPeer {
        fn new() -> Rc<Self> {
            Rc::new(Self {
                log: RefCell::new(Vec::new()),
                icon: RefCell::new(None),
                tooltip: RefCell::new(None),
                click_cb: RefCell::new(None),
                on_close_hook: RefCell::new(None),
                native_menu_shows: Cell::new(0),
                select_first_menu_item_synchronously: Cell::new(false),
                popup_host: MockPopupHost::new(),
                disposed: Cell::new(false),
            })
        }

        fn fire_click(&self, kind: TrayClickKind) {
            self.fire_click_with_dismissal(kind, false);
        }

        fn fire_click_with_dismissal(
            &self,
            kind: TrayClickKind,
            popup_dismissed_by_this_click: bool,
        ) {
            let event = TrayClickEvent {
                kind,
                anchor: PopupAnchor::Rect(Rect {
                    x: 100.0,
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
                popup_dismissed_by_this_click,
            };
            let cb = self.click_cb.borrow().clone();
            if let Some(cb) = cb {
                cb(event);
            }
        }
    }

    impl TrayIconPeer for MockTrayPeer {
        fn show(&self) {
            self.log.borrow_mut().push("show".into());
        }
        fn hide(&self) {
            self.log.borrow_mut().push("hide".into());
        }
        fn close(&self) {
            self.log.borrow_mut().push("close".into());
            let hook = self.on_close_hook.borrow().clone();
            if let Some(hook) = hook {
                hook();
            }
        }
        fn set_icon(&self, icon: Option<IconSource>) {
            self.log.borrow_mut().push("set_icon".into());
            *self.icon.borrow_mut() = icon;
        }
        fn set_tooltip(&self, tooltip: Option<&str>) {
            self.log.borrow_mut().push("set_tooltip".into());
            *self.tooltip.borrow_mut() = tooltip.map(str::to_string);
        }
        fn set_on_click_event(&self, callback: Option<Box<dyn Fn(TrayClickEvent)>>) {
            self.log.borrow_mut().push("set_on_click_event".into());
            *self.click_cb.borrow_mut() = callback.map(Rc::from);
        }
        fn show_native_menu(&self, menu: Rc<dyn MenuPeer>, _anchor: &PopupAnchor) {
            self.native_menu_shows.set(self.native_menu_shows.get() + 1);
            self.log.borrow_mut().push("show_native_menu".into());
            if self.select_first_menu_item_synchronously.get() {
                let first_item = menu
                    .as_any()
                    .downcast_ref::<MockMenuPeer>()
                    .and_then(|m| m.items.borrow().first().cloned());
                if let Some(item) = first_item {
                    let cb = item
                        .as_any()
                        .downcast_ref::<MockMenuItemPeer>()
                        .and_then(|i| i.on_select.borrow().clone());
                    if let Some(cb) = cb {
                        cb();
                    }
                }
            }
        }
        fn popup_host(&self) -> Rc<dyn PopupHost> {
            Rc::clone(&self.popup_host) as Rc<dyn PopupHost>
        }
        fn dispose(&self) {
            self.disposed.set(true);
            self.log.borrow_mut().push("dispose".into());
        }
    }

    struct MockFactory {
        peer: Rc<MockTrayPeer>,
        create_calls: Cell<usize>,
    }

    impl NativePeerFactory for MockFactory {
        fn backend_name(&self) -> &'static str {
            "mock-tray"
        }
        fn create_menu_item(&self) -> Rc<dyn MenuItemPeer> {
            Rc::new(MockMenuItemPeer {
                on_select: RefCell::new(None),
            })
        }
        fn create_menu(&self) -> Rc<dyn MenuPeer> {
            Rc::new(MockMenuPeer {
                items: RefCell::new(Vec::new()),
            })
        }
        fn create_tray_icon(&self, _owner: Weak<dyn TrayIconExt>) -> Rc<dyn TrayIconPeer> {
            self.create_calls.set(self.create_calls.get() + 1);
            Rc::clone(&self.peer) as Rc<dyn TrayIconPeer>
        }
    }

    struct FactoryGuard;
    impl Drop for FactoryGuard {
        fn drop(&mut self) {
            clear_native_peer_factory();
        }
    }

    fn install_mock_factory() -> (Rc<MockFactory>, Rc<MockTrayPeer>, FactoryGuard) {
        let peer = MockTrayPeer::new();
        let factory = Rc::new(MockFactory {
            peer: Rc::clone(&peer),
            create_calls: Cell::new(0),
        });
        register_native_peer_factory(Rc::clone(&factory) as Rc<dyn NativePeerFactory>);
        (factory, peer, FactoryGuard)
    }

    #[test]
    fn lazy_realization_pushes_stored_state_then_installs_click_handler() {
        clear_native_peer_factory();
        let tray = TrayIcon::new();
        tray.set_icon(Some(IconSource::System(SystemIcon::Settings)));
        tray.set_tooltip("Status");
        assert!(!tray.__has_tray_icon_peer());
        assert_eq!(tray.tooltip().as_deref(), Some("Status"));

        let (factory, peer, _guard) = install_mock_factory();
        tray.show();
        assert_eq!(factory.create_calls.get(), 1);
        assert_eq!(
            *peer.log.borrow(),
            vec!["set_icon", "set_tooltip", "set_on_click_event", "show"]
        );
        assert_eq!(peer.tooltip.borrow().as_deref(), Some("Status"));

        // Second show does not re-create the peer.
        tray.show();
        assert_eq!(factory.create_calls.get(), 1);

        // Clearing tooltip with empty string pushes None.
        tray.set_tooltip("");
        assert_eq!(tray.tooltip(), None);
        assert_eq!(*peer.tooltip.borrow(), None);
    }

    #[test]
    fn click_routing_supports_menu_popup_on_click_and_combined_mode() {
        let (_factory, peer, _guard) = install_mock_factory();
        let tray = TrayIcon::new();
        let menu = Menu::new();
        let item = MenuItem::new();
        item.set_text("Quit");
        menu.add_item(&*item);

        // 1. Menu only: both primary and secondary open native menu.
        tray.set_menu(Some(menu.clone()));
        tray.show();
        peer.fire_click(TrayClickKind::Primary);
        peer.fire_click(TrayClickKind::Secondary);
        assert_eq!(peer.native_menu_shows.get(), 2);

        // 2. Menu + on_click: primary runs on_click only; secondary opens menu.
        let clicks = Rc::new(Cell::new(0));
        let clicks_cb = Rc::clone(&clicks);
        tray.set_on_click(Box::new(move || clicks_cb.set(clicks_cb.get() + 1)));
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(clicks.get(), 1);
        assert_eq!(peer.native_menu_shows.get(), 2);
        peer.fire_click(TrayClickKind::Secondary);
        assert_eq!(peer.native_menu_shows.get(), 3);

        // 3. Popup + menu: primary toggles popup, secondary closes active popup and opens menu.
        let unmounts = Rc::new(Cell::new(0));
        let unmounts_for_factory = Rc::clone(&unmounts);
        tray.set_popup(Some(ViewFactory::new(move |_ctx| {
            let tb = TextBlock::new();
            let u = Rc::clone(&unmounts_for_factory);
            tb.add_unmount_hook(Box::new(move || u.set(u.get() + 1)));
            Some(tb as Rc<dyn UIElementExt>)
        })));

        // Open popup via primary click.
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(peer.popup_host.show_calls.get(), 1);
        assert_eq!(unmounts.get(), 0);

        // Second primary click toggles popup closed without opening a new one.
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(peer.popup_host.show_calls.get(), 1);
        assert_eq!(unmounts.get(), 1);

        // Open popup again, then secondary click closes popup and opens native menu.
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(peer.popup_host.show_calls.get(), 2);
        peer.fire_click(TrayClickKind::Secondary);
        assert_eq!(unmounts.get(), 2);
        assert_eq!(peer.native_menu_shows.get(), 4);

        // 4. Custom menu presentation opens via popup host instead of show_native_menu.
        tray.set_menu_presentation(ContextMenuPresentation::Custom);
        peer.fire_click(TrayClickKind::Secondary);
        assert_eq!(peer.native_menu_shows.get(), 4);
        assert_eq!(peer.popup_host.show_calls.get(), 3);

        tray.close();
        assert_eq!(peer.popup_host.close_calls.get(), 3);
    }

    #[test]
    fn popup_dismiss_during_build_show_and_failure_unmount_exactly_once() {
        let (_factory, peer, _guard) = install_mock_factory();
        let tray = TrayIcon::new();
        tray.show();

        // Case A: dismiss called synchronously during build.
        let unmounts = Rc::new(Cell::new(0));
        let u = Rc::clone(&unmounts);
        tray.set_popup(Some(ViewFactory::new(move |ctx| {
            let tb = TextBlock::new();
            let u = Rc::clone(&u);
            tb.add_unmount_hook(Box::new(move || u.set(u.get() + 1)));
            ctx.environment
                .get::<PopupDismissActionKey>()
                .expect("PopupDismissAction must be installed")
                .dismiss();
            Some(tb as Rc<dyn UIElementExt>)
        })));
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(peer.popup_host.show_calls.get(), 0);
        assert_eq!(unmounts.get(), 1);

        // Case B: dismiss called synchronously during show_popup.
        peer.popup_host.dismiss_during_show.set(true);
        let u = Rc::clone(&unmounts);
        tray.set_popup(Some(ViewFactory::new(move |_ctx| {
            let tb = TextBlock::new();
            let u = Rc::clone(&u);
            tb.add_unmount_hook(Box::new(move || u.set(u.get() + 1)));
            Some(tb as Rc<dyn UIElementExt>)
        })));
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(peer.popup_host.show_calls.get(), 1);
        assert_eq!(unmounts.get(), 2);
        peer.popup_host.dismiss_during_show.set(false);

        // Case C: backend show_popup fails (returns None).
        peer.popup_host.fail_show.set(true);
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(peer.popup_host.show_calls.get(), 2);
        assert_eq!(unmounts.get(), 3);
        peer.popup_host.fail_show.set(false);

        // Case D: normal open followed by native light-dismiss, then next primary click opens
        // cleanly instead of thinking popup is still open.
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(peer.popup_host.show_calls.get(), 3);
        peer.popup_host
            .last_handle
            .borrow()
            .as_ref()
            .expect("handle")
            .close();
        assert_eq!(unmounts.get(), 4);
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(peer.popup_host.show_calls.get(), 4);

        // Case E: close() unmounts active popup before disposing peer.
        tray.close();
        assert_eq!(unmounts.get(), 5);
    }

    #[test]
    fn reentrant_close_inside_on_click_does_not_panic() {
        let (_factory, peer, _guard) = install_mock_factory();
        let tray = TrayIcon::new();
        let weak_tray = Rc::downgrade(&tray);
        tray.set_on_click(Box::new(move || {
            if let Some(t) = weak_tray.upgrade() {
                t.set_tooltip("closing");
                t.close();
            }
        }));
        tray.show();
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(tray.tooltip().as_deref(), Some("closing"));
        assert!(peer.log.borrow().contains(&"close".to_string()));
    }

    #[test]
    fn sync_native_menu_on_select_can_replace_menu_on_primary_and_secondary_click() {
        let (_factory, peer, _guard) = install_mock_factory();
        peer.select_first_menu_item_synchronously.set(true);
        let tray = TrayIcon::new();
        let replacements = Rc::new(Cell::new(0));

        // Primary click (menu-only) runs `on_select` synchronously inside `show_native_menu` and
        // replaces `tray.set_menu(...)` without triggering a `RefCell` borrow panic.
        let menu1 = Menu::new();
        let item1 = MenuItem::new();
        item1.set_text("ReplacePrimary");
        let weak_tray = Rc::downgrade(&tray);
        let rep = Rc::clone(&replacements);
        let menu2 = Menu::new();
        let item2 = MenuItem::new();
        item2.set_text("ClearSecondary");
        let weak_tray2 = Rc::downgrade(&tray);
        let rep2 = Rc::clone(&replacements);
        item2.set_on_select(Box::new(move || {
            rep2.set(rep2.get() + 1);
            if let Some(t) = weak_tray2.upgrade() {
                t.set_menu(None);
            }
        }));
        menu2.add_item(&*item2);
        let menu2_for_cb: Rc<dyn MenuExt> = menu2.clone();
        item1.set_on_select(Box::new(move || {
            rep.set(rep.get() + 1);
            if let Some(t) = weak_tray.upgrade() {
                t.set_menu(Some(Rc::clone(&menu2_for_cb)));
            }
        }));
        menu1.add_item(&*item1);

        tray.set_menu(Some(menu1));
        tray.show();

        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(replacements.get(), 1);
        assert!(tray.menu().is_some());

        // Secondary click replaces menu with `None` synchronously inside `show_native_menu`.
        peer.fire_click(TrayClickKind::Secondary);
        assert_eq!(replacements.get(), 2);
        assert!(tray.menu().is_none());
    }

    #[test]
    fn hide_close_and_close_popup_cancel_inflight_popup_during_on_click_build_and_show() {
        // 1. `on_click` calls `tray.hide()`: popup must NOT open.
        {
            let (_factory, peer, _guard) = install_mock_factory();
            let tray = TrayIcon::new();
            let weak_tray = Rc::downgrade(&tray);
            tray.set_on_click(Box::new(move || {
                if let Some(t) = weak_tray.upgrade() {
                    t.hide();
                }
            }));
            tray.set_popup(Some(ViewFactory::new(|_| {
                Some(TextBlock::new() as Rc<dyn UIElementExt>)
            })));
            tray.show();
            peer.fire_click(TrayClickKind::Primary);
            assert_eq!(peer.popup_host.show_calls.get(), 0);
            assert!(tray.active_popup.borrow().is_none());
        }

        // 2. `ViewFactory` calls `tray.close_popup()`: `show_popup` == 0, unmount == 1, no active popup.
        {
            let (_factory, peer, _guard) = install_mock_factory();
            let tray = TrayIcon::new();
            let unmounts = Rc::new(Cell::new(0));
            let weak_tray = Rc::downgrade(&tray);
            let u = Rc::clone(&unmounts);
            tray.set_popup(Some(ViewFactory::new(move |_| {
                let tb = TextBlock::new();
                let u_hook = Rc::clone(&u);
                tb.add_unmount_hook(Box::new(move || u_hook.set(u_hook.get() + 1)));
                if let Some(t) = weak_tray.upgrade() {
                    t.close_popup();
                }
                Some(tb as Rc<dyn UIElementExt>)
            })));
            tray.show();
            peer.fire_click(TrayClickKind::Primary);
            assert_eq!(peer.popup_host.show_calls.get(), 0);
            assert_eq!(unmounts.get(), 1);
            assert!(tray.active_popup.borrow().is_none());
        }

        // 3. `ViewFactory` calls `tray.close()`: `show_popup` == 0, unmount == 1, tray stays closed.
        {
            let (_factory, peer, _guard) = install_mock_factory();
            let tray = TrayIcon::new();
            let unmounts = Rc::new(Cell::new(0));
            let weak_tray = Rc::downgrade(&tray);
            let u = Rc::clone(&unmounts);
            tray.set_popup(Some(ViewFactory::new(move |_| {
                let tb = TextBlock::new();
                let u_hook = Rc::clone(&u);
                tb.add_unmount_hook(Box::new(move || u_hook.set(u_hook.get() + 1)));
                if let Some(t) = weak_tray.upgrade() {
                    t.close();
                }
                Some(tb as Rc<dyn UIElementExt>)
            })));
            tray.show();
            peer.fire_click(TrayClickKind::Primary);
            assert_eq!(peer.popup_host.show_calls.get(), 0);
            assert_eq!(unmounts.get(), 1);
            assert!(tray.active_popup.borrow().is_none());
            // Closed tray does not reopen on further show/click.
            let shows_before = peer.log.borrow().iter().filter(|s| *s == "show").count();
            tray.show();
            assert_eq!(
                peer.log.borrow().iter().filter(|s| *s == "show").count(),
                shows_before
            );
        }

        // 4. `show_popup` synchronously calls `tray.hide()` / `tray.close()`: returned handle is
        // closed immediately, unmount == 1, active_popup == None, no subsequent reopen.
        for call_close in [false, true] {
            let (_factory, peer, _guard) = install_mock_factory();
            let tray = TrayIcon::new();
            let unmounts = Rc::new(Cell::new(0));
            let u = Rc::clone(&unmounts);
            tray.set_popup(Some(ViewFactory::new(move |_| {
                let tb = TextBlock::new();
                let u_hook = Rc::clone(&u);
                tb.add_unmount_hook(Box::new(move || u_hook.set(u_hook.get() + 1)));
                Some(tb as Rc<dyn UIElementExt>)
            })));
            let weak_tray = Rc::downgrade(&tray);
            *peer.popup_host.on_show_hook.borrow_mut() = Some(Rc::new(move || {
                if let Some(t) = weak_tray.upgrade() {
                    if call_close {
                        t.close();
                    } else {
                        t.hide();
                    }
                }
            }));
            tray.show();
            peer.fire_click(TrayClickKind::Primary);
            assert_eq!(peer.popup_host.show_calls.get(), 1);
            assert_eq!(peer.popup_host.close_calls.get(), 1);
            assert_eq!(unmounts.get(), 1);
            assert!(tray.active_popup.borrow().is_none());
            if call_close {
                let shows_before = peer.log.borrow().iter().filter(|s| *s == "show").count();
                tray.show();
                assert_eq!(
                    peer.log.borrow().iter().filter(|s| *s == "show").count(),
                    shows_before
                );
            }
        }
    }

    #[test]
    fn close_is_terminal_before_show_after_show_and_repeated() {
        // Bare `close()` before `show()` requires no backend and prohibits later peer realization.
        clear_native_peer_factory();
        let bare = TrayIcon::new();
        bare.close();
        let (factory, peer, _guard) = install_mock_factory();
        bare.show();
        assert_eq!(factory.create_calls.get(), 0);
        assert!(peer.log.borrow().is_empty());

        // `show()` -> `close()` -> `show()` and repeated `close()` are terminal and idempotent.
        let (factory2, peer2, _guard2) = install_mock_factory();
        let tray = TrayIcon::new();
        tray.show();
        tray.close();
        tray.close();
        tray.show();
        assert_eq!(factory2.create_calls.get(), 1);
        assert_eq!(
            peer2.log.borrow().iter().filter(|s| *s == "show").count(),
            1
        );
        assert_eq!(
            peer2.log.borrow().iter().filter(|s| *s == "close").count(),
            1
        );
    }

    #[test]
    fn backend_reported_popup_dismissed_by_this_click_fires_on_click_once_without_reopen() {
        let (_factory, peer, _guard) = install_mock_factory();
        let tray = TrayIcon::new();
        let clicks = Rc::new(Cell::new(0));
        let clicks_cb = Rc::clone(&clicks);
        tray.set_on_click(Box::new(move || clicks_cb.set(clicks_cb.get() + 1)));
        tray.set_popup(Some(ViewFactory::new(|_| {
            Some(TextBlock::new() as Rc<dyn UIElementExt>)
        })));
        tray.show();

        // Simulate Windows deactivation-before-click toggle: backend already light-dismissed the
        // popup on mouse-down and reports `popup_dismissed_by_this_click: true`.
        peer.fire_click_with_dismissal(TrayClickKind::Primary, true);
        assert_eq!(clicks.get(), 1);
        assert_eq!(peer.popup_host.show_calls.get(), 0);
    }

    #[test]
    fn inflight_close_orders_popup_unmount_before_peer_close_and_retention_release() {
        // Case A: `tray.close()` inside `ViewFactory`.
        {
            let (_factory, peer, _guard) = install_mock_factory();
            let tray = TrayIcon::new();
            let events: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
            let events_for_close = Rc::clone(&events);
            *peer.on_close_hook.borrow_mut() = Some(Rc::new(move || {
                events_for_close.borrow_mut().push("peer:close");
                events_for_close.borrow_mut().push("retention:release");
            }));
            let weak_tray = Rc::downgrade(&tray);
            let events_for_factory = Rc::clone(&events);
            let pending_seen = Rc::new(Cell::new(false));
            let pending_flag = Rc::clone(&pending_seen);
            tray.set_popup(Some(ViewFactory::new(move |_| {
                let tb = TextBlock::new();
                let e = Rc::clone(&events_for_factory);
                tb.add_unmount_hook(Box::new(move || e.borrow_mut().push("popup:on_unmount")));
                if let Some(t) = weak_tray.upgrade() {
                    t.close();
                    pending_flag.set(t.__is_close_in_progress());
                }
                Some(tb as Rc<dyn UIElementExt>)
            })));
            tray.show();
            reset_unmount_subtree_call_count();
            peer.fire_click(TrayClickKind::Primary);
            assert!(pending_seen.get(), "close during build must defer finalize");
            assert!(!tray.__is_close_in_progress());
            assert_eq!(peer.popup_host.show_calls.get(), 0);
            assert_eq!(unmount_subtree_call_count(), 1);
            assert_eq!(
                *events.borrow(),
                vec!["popup:on_unmount", "peer:close", "retention:release"]
            );
        }

        // Case B: `tray.close()` inside `show_popup`.
        {
            let (_factory, peer, _guard) = install_mock_factory();
            let tray = TrayIcon::new();
            let events: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
            let events_for_close = Rc::clone(&events);
            *peer.on_close_hook.borrow_mut() = Some(Rc::new(move || {
                events_for_close.borrow_mut().push("peer:close");
                events_for_close.borrow_mut().push("retention:release");
            }));
            let events_for_factory = Rc::clone(&events);
            tray.set_popup(Some(ViewFactory::new(move |_| {
                let tb = TextBlock::new();
                let e = Rc::clone(&events_for_factory);
                tb.add_unmount_hook(Box::new(move || e.borrow_mut().push("popup:on_unmount")));
                Some(tb as Rc<dyn UIElementExt>)
            })));
            let weak_tray = Rc::downgrade(&tray);
            let pending_seen = Rc::new(Cell::new(false));
            let pending_flag = Rc::clone(&pending_seen);
            *peer.popup_host.on_show_hook.borrow_mut() = Some(Rc::new(move || {
                if let Some(t) = weak_tray.upgrade() {
                    t.close();
                    pending_flag.set(t.__is_close_in_progress());
                }
            }));
            tray.show();
            reset_unmount_subtree_call_count();
            peer.fire_click(TrayClickKind::Primary);
            assert!(
                pending_seen.get(),
                "close during show_popup must defer finalize"
            );
            assert!(!tray.__is_close_in_progress());
            assert_eq!(peer.popup_host.show_calls.get(), 1);
            assert_eq!(peer.popup_host.close_calls.get(), 1);
            assert_eq!(unmount_subtree_call_count(), 1);
            assert_eq!(
                *events.borrow(),
                vec!["popup:on_unmount", "peer:close", "retention:release"]
            );
        }
    }

    #[test]
    fn backend_sync_close_before_and_after_attach_runs_unmount_subtree_exactly_once() {
        let (_factory, peer, _guard) = install_mock_factory();
        let tray = TrayIcon::new();
        tray.set_popup(Some(ViewFactory::new(|_| {
            Some(TextBlock::new() as Rc<dyn UIElementExt>)
        })));
        tray.show();

        // Case A: pre-attach failure / close during Activate() -> returns None, Core calls
        // `unmount_subtree` exactly once.
        peer.popup_host.fail_show.set(true);
        reset_unmount_subtree_call_count();
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(unmount_subtree_call_count(), 1);
        assert!(tray.active_popup.borrow().is_none());
        peer.popup_host.fail_show.set(false);

        // Case B: post-attach synchronous native close during set_tree/focus_element -> backend
        // already called `unmount_subtree` once and returned `Some(closed_handle)` with
        // `is_open() == false`; Core must NOT call `unmount_subtree` a second time.
        peer.popup_host.sync_native_close_after_attach.set(true);
        reset_unmount_subtree_call_count();
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(unmount_subtree_call_count(), 1);
        assert!(tray.active_popup.borrow().is_none());
        peer.popup_host.sync_native_close_after_attach.set(false);

        // Case C: live handle cancelled during show_popup -> Core closes handle once -> single
        // `unmount_subtree` traversal.
        peer.popup_host.dismiss_during_show.set(true);
        reset_unmount_subtree_call_count();
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(unmount_subtree_call_count(), 1);
        assert!(tray.active_popup.borrow().is_none());
        peer.popup_host.dismiss_during_show.set(false);
    }

    #[test]
    fn open_popup_dismiss_child_unmount_calling_tray_close_waits_for_root_and_native_detach() {
        for dismiss_kind in ["backend_light_dismiss", "close_popup", "toggle_click"] {
            let (_factory, peer, _guard) = install_mock_factory();
            let tray = TrayIcon::new();
            let events: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));

            let e_detach = Rc::clone(&events);
            *peer.popup_host.on_detach_hook.borrow_mut() = Some(Rc::new(move || {
                e_detach.borrow_mut().push("popup:native_detach");
            }));
            let e_peer = Rc::clone(&events);
            *peer.on_close_hook.borrow_mut() = Some(Rc::new(move || {
                e_peer.borrow_mut().push("tray:peer_close");
            }));

            let weak_tray = Rc::downgrade(&tray);
            let e_factory = Rc::clone(&events);
            tray.set_popup(Some(ViewFactory::new(move |_| {
                let root = VerticalLayout::new();
                let child = TextBlock::new();
                let e_child = Rc::clone(&e_factory);
                let weak_for_child = weak_tray.clone();
                child.add_unmount_hook(Box::new(move || {
                    e_child.borrow_mut().push("popup:child_unmount");
                    if let Some(t) = weak_for_child.upgrade() {
                        t.close();
                        assert!(
                            t.__is_close_in_progress(),
                            "tray close inside popup child unmount must remain in-progress"
                        );
                    }
                }));
                let e_root = Rc::clone(&e_factory);
                root.add_unmount_hook(Box::new(move || {
                    e_root.borrow_mut().push("popup:root_unmount");
                }));
                root.children().add(child as Rc<dyn UIElementExt>);
                Some(root as Rc<dyn UIElementExt>)
            })));

            tray.show();
            peer.fire_click(TrayClickKind::Primary);
            assert_eq!(peer.popup_host.show_calls.get(), 1);

            match dismiss_kind {
                "backend_light_dismiss" => {
                    let handle = peer
                        .popup_host
                        .last_handle
                        .borrow()
                        .clone()
                        .expect("open handle");
                    handle.close();
                }
                "close_popup" => tray.close_popup(),
                "toggle_click" => peer.fire_click(TrayClickKind::Primary),
                _ => unreachable!(),
            }

            assert!(
                !tray.__is_close_in_progress(),
                "close_state must be Closed once teardown completes ({dismiss_kind})"
            );
            assert_eq!(
                *events.borrow(),
                vec![
                    "popup:child_unmount",
                    "popup:root_unmount",
                    "popup:native_detach",
                    "tray:peer_close",
                ],
                "unexpected teardown order for {dismiss_kind}"
            );
        }
    }

    #[test]
    fn popup_backdrop_defaults_propagates_and_updates_open_surface_live() {
        let (_factory, peer, _guard) = install_mock_factory();
        let tray = TrayIcon::new();
        assert_eq!(tray.popup_backdrop(), SurfaceBackdrop::System);

        tray.set_popup(Some(ViewFactory::new(|_| {
            Some(TextBlock::new() as Rc<dyn UIElementExt>)
        })));
        let menu = Menu::new();
        let item = MenuItem::new();
        item.set_text("Item");
        menu.add(item as Rc<dyn MenuItemExt>);
        tray.set_menu(Some(menu as Rc<dyn MenuExt>));
        tray.set_menu_presentation(ContextMenuPresentation::Custom);
        tray.show();

        // Default System backdrop on popup open.
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(
            peer.popup_host.last_backdrop.get(),
            Some(SurfaceBackdrop::System)
        );

        // Live update while open forwards to the active PopupSurfaceHandle without closing.
        tray.set_popup_backdrop(SurfaceBackdrop::Translucent);
        assert_eq!(tray.popup_backdrop(), SurfaceBackdrop::Translucent);
        let handle = peer
            .popup_host
            .last_handle
            .borrow()
            .clone()
            .expect("open handle");
        assert!(handle.is_open());
        assert_eq!(
            handle.live_backdrops.borrow().as_slice(),
            &[SurfaceBackdrop::Translucent]
        );

        // Secondary click opens custom menu with the configured popup_backdrop.
        tray.set_popup_backdrop(SurfaceBackdrop::Solid);
        peer.fire_click(TrayClickKind::Secondary);
        assert_eq!(
            peer.popup_host.last_backdrop.get(),
            Some(SurfaceBackdrop::Solid)
        );
        tray.close();
    }

    #[test]
    fn popup_backdrop_updated_during_build_and_show_converges_and_skips_cancelled_or_superseded() {
        // 1. Update during ViewFactory::build / on_mount is reflected directly in PopupRequest.
        {
            let (_factory, peer, _guard) = install_mock_factory();
            let tray = TrayIcon::new();
            let weak_tray = Rc::downgrade(&tray);
            tray.set_popup(Some(ViewFactory::new(move |_| {
                if let Some(t) = weak_tray.upgrade() {
                    t.set_popup_backdrop(SurfaceBackdrop::Translucent);
                }
                Some(TextBlock::new() as Rc<dyn UIElementExt>)
            })));
            tray.show();
            peer.fire_click(TrayClickKind::Primary);
            assert_eq!(
                peer.popup_host.last_backdrop.get(),
                Some(SurfaceBackdrop::Translucent),
                "backdrop changed inside ViewFactory::build must reach PopupRequest directly"
            );
            let handle = peer.popup_host.last_handle.borrow().clone().expect("open");
            assert!(handle.is_open());
            assert!(
                handle.live_backdrops.borrow().is_empty(),
                "no redundant set_backdrop call when initial request already carries latest value"
            );
            tray.close();
        }

        // 2. Update synchronously inside host.show_popup converges via finish_popup_session
        //    (covers both arbitrary popup and Custom menu).
        for kind in [TrayClickKind::Primary, TrayClickKind::Secondary] {
            let (_factory, peer, _guard) = install_mock_factory();
            let tray = TrayIcon::new();
            tray.set_popup(Some(ViewFactory::new(|_| {
                Some(TextBlock::new() as Rc<dyn UIElementExt>)
            })));
            let menu = Menu::new();
            let item = MenuItem::new();
            item.set_text("Open");
            menu.add(item as Rc<dyn MenuItemExt>);
            tray.set_menu(Some(menu as Rc<dyn MenuExt>));
            tray.set_menu_presentation(ContextMenuPresentation::Custom);
            let weak_tray = Rc::downgrade(&tray);
            *peer.popup_host.on_show_hook.borrow_mut() = Some(Rc::new(move || {
                if let Some(t) = weak_tray.upgrade() {
                    t.set_popup_backdrop(SurfaceBackdrop::Solid);
                }
            }));
            tray.show();
            peer.fire_click(kind);
            assert_eq!(
                peer.popup_host.last_backdrop.get(),
                Some(SurfaceBackdrop::System),
                "PopupRequest was built before show_popup mutated backdrop ({kind:?})"
            );
            let handle = peer.popup_host.last_handle.borrow().clone().expect("open");
            assert!(handle.is_open());
            assert_eq!(
                handle.live_backdrops.borrow().as_slice(),
                &[SurfaceBackdrop::Solid],
                "finish_popup_session must converge open handle to updated backdrop ({kind:?})"
            );
            tray.close();
        }

        // 3. Reentrant set_popup_backdrop inside handle.set_backdrop converges to newest value
        //    without allowing an older outer call to overwrite a newer inner call.
        {
            let (_factory, peer, _guard) = install_mock_factory();
            let tray = TrayIcon::new();
            tray.set_popup(Some(ViewFactory::new(|_| {
                Some(TextBlock::new() as Rc<dyn UIElementExt>)
            })));
            let weak_tray = Rc::downgrade(&tray);
            let reentered = Rc::new(Cell::new(false));
            let reentered_flag = Rc::clone(&reentered);
            *peer.popup_host.on_set_backdrop_hook.borrow_mut() = Some(Rc::new(move |seen| {
                if seen == SurfaceBackdrop::Translucent && !reentered_flag.replace(true) {
                    if let Some(t) = weak_tray.upgrade() {
                        t.set_popup_backdrop(SurfaceBackdrop::Solid);
                        t.set_popup_backdrop(SurfaceBackdrop::Transparent);
                    }
                }
            }));
            tray.show();
            peer.fire_click(TrayClickKind::Primary);
            tray.set_popup_backdrop(SurfaceBackdrop::Translucent);
            let handle = peer.popup_host.last_handle.borrow().clone().expect("open");
            assert_eq!(tray.popup_backdrop(), SurfaceBackdrop::Transparent);
            assert_eq!(
                handle.live_backdrops.borrow().as_slice(),
                &[SurfaceBackdrop::Translucent, SurfaceBackdrop::Transparent],
                "reentrant updates must converge cleanly to the newest value"
            );
            tray.close();
        }

        // 4. Cancelled opens (close_popup / hide / close / dismiss) during show_popup NEVER
        //    receive late set_backdrop calls even when popup_backdrop also changed during show.
        for cancel_mode in ["close_popup", "hide", "close", "dismiss"] {
            let (_factory, peer, _guard) = install_mock_factory();
            let tray = TrayIcon::new();
            tray.set_popup(Some(ViewFactory::new(|_| {
                Some(TextBlock::new() as Rc<dyn UIElementExt>)
            })));
            let weak_tray = Rc::downgrade(&tray);
            if cancel_mode == "dismiss" {
                peer.popup_host.dismiss_during_show.set(true);
            }
            *peer.popup_host.on_show_hook.borrow_mut() = Some(Rc::new(move || {
                if let Some(t) = weak_tray.upgrade() {
                    t.set_popup_backdrop(SurfaceBackdrop::Solid);
                    match cancel_mode {
                        "close_popup" => t.close_popup(),
                        "hide" => t.hide(),
                        "close" => t.close(),
                        "dismiss" => {}
                        _ => unreachable!(),
                    }
                }
            }));
            tray.show();
            peer.fire_click(TrayClickKind::Primary);
            let handle = peer
                .popup_host
                .last_handle
                .borrow()
                .clone()
                .expect("handle");
            assert!(
                !handle.is_open(),
                "cancelled handle must be closed ({cancel_mode})"
            );
            assert!(
                handle.live_backdrops.borrow().is_empty(),
                "cancelled open must never receive late set_backdrop ({cancel_mode})"
            );
            tray.close();
        }

        // 5. Superseded session during show_popup closes old handle without late set_backdrop,
        //    while the superseding newer session receives the converged backdrop.
        {
            let (_factory, peer, _guard) = install_mock_factory();
            let tray = TrayIcon::new();
            tray.set_popup(Some(ViewFactory::new(|_| {
                Some(TextBlock::new() as Rc<dyn UIElementExt>)
            })));
            let menu = Menu::new();
            let item = MenuItem::new();
            item.set_text("Supersede");
            menu.add(item as Rc<dyn MenuItemExt>);
            tray.set_menu(Some(menu as Rc<dyn MenuExt>));
            tray.set_menu_presentation(ContextMenuPresentation::Custom);

            let weak_tray = Rc::downgrade(&tray);
            let peer_for_hook = Rc::clone(&peer);
            let fired_once = Rc::new(Cell::new(false));
            let fired_flag = Rc::clone(&fired_once);
            *peer.popup_host.on_show_hook.borrow_mut() = Some(Rc::new(move || {
                if !fired_flag.replace(true) {
                    if let Some(t) = weak_tray.upgrade() {
                        t.set_popup_backdrop(SurfaceBackdrop::Solid);
                        // Open a superseding custom menu session while the first popup is still
                        // inside show_popup.
                        peer_for_hook.fire_click(TrayClickKind::Secondary);
                    }
                } else if let Some(t) = weak_tray.upgrade() {
                    // Also mutate during the superseding session's show_popup!
                    t.set_popup_backdrop(SurfaceBackdrop::Translucent);
                }
            }));
            tray.show();
            peer.fire_click(TrayClickKind::Primary);

            let handles = peer.popup_host.all_handles.borrow();
            assert_eq!(
                handles.len(),
                2,
                "expected inner superseding handle + outer superseded handle"
            );
            // handles[0] is the inner superseding custom menu (created first during on_show_hook),
            // handles[1] is the outer superseded popup (created after on_show_hook returned).
            let superseding = &handles[0];
            let superseded = &handles[1];
            assert!(
                superseding.is_open(),
                "superseding session must remain open"
            );
            assert_eq!(
                superseding.live_backdrops.borrow().as_slice(),
                &[SurfaceBackdrop::Translucent],
                "superseding session must converge to latest backdrop"
            );
            assert!(
                !superseded.is_open(),
                "superseded outer handle must be closed"
            );
            assert!(
                superseded.live_backdrops.borrow().is_empty(),
                "superseded outer handle must NEVER receive late set_backdrop"
            );
            drop(handles);
            tray.close();
        }
    }
}
