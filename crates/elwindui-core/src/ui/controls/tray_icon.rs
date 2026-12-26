//! `elwindui::ui::TrayIcon` — top-level OS system tray / menu bar status item.

use super::*;
use crate::environment::{EnvironmentContext, application_environment};
use crate::graphics::IconSource;
use crate::ui::native::{TrayClickEvent, TrayClickKind, TrayIconPeer, create_native_peer};
use crate::ui::popup::{
    ContextMenuPresentation, ContextMenuService, PopupAnchor, PopupSurfaceHandle,
};
use std::cell::OnceCell;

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
    on_click: RefCell<Option<Rc<dyn Fn()>>>,
    environment: RefCell<Option<EnvironmentContext>>,
    active_popup: RefCell<Option<Rc<dyn PopupSurfaceHandle>>>,
}

#[elwindui_macros::component]
impl TrayIcon {
    /// Returns the currently configured tray icon source.
    fn icon(&self) -> Option<IconSource> {
        self.as_ui_element().icon.borrow().clone()
    }

    /// Sets or clears the tray icon source.
    fn set_icon(&self, icon: Option<IconSource>) {
        *self.as_ui_element().icon.borrow_mut() = icon.clone();
        if let Some(peer) = self.as_ui_element().peer.get().cloned() {
            peer.set_icon(icon);
        }
    }

    /// Returns the currently configured hover tooltip, or `None` if unset/empty.
    fn tooltip(&self) -> Option<String> {
        let tooltip = self.as_ui_element().tooltip.borrow();
        (!tooltip.is_empty()).then(|| tooltip.clone())
    }

    /// Sets the hover tooltip. Passing an empty string clears the tooltip.
    fn set_tooltip(&self, tooltip: &str) {
        *self.as_ui_element().tooltip.borrow_mut() = tooltip.to_string();
        if let Some(peer) = self.as_ui_element().peer.get().cloned() {
            peer.set_tooltip((!tooltip.is_empty()).then_some(tooltip));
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

    /// Installs the primary-click callback.
    fn set_on_click(&self, callback: Box<dyn Fn()>) {
        *self.as_ui_element().on_click.borrow_mut() = Some(Rc::from(callback));
    }

    /// Closes any currently open tray popup or custom menu owned by this `TrayIcon`.
    ///
    /// Safe to call when no popup is open (no-op) and safe against reentrant dismissal.
    fn close_popup(&self) {
        let handle = self.as_ui_element().active_popup.borrow_mut().take();
        if let Some(handle) = handle {
            handle.close();
        }
    }

    /// Shows the tray icon, realizing its native peer on the first call.
    #[overridable]
    fn show(&self) {
        let peer = self.as_ui_element().__tray_icon_peer().clone();
        peer.show();
    }

    /// Hides the tray icon and closes any active tray popup without unmounting component state.
    /// Does nothing before realization beyond closing any open popup.
    #[overridable]
    fn hide(&self) {
        self.close_popup();
        if let Some(peer) = self.as_ui_element().peer.get().cloned() {
            peer.hide();
        }
    }

    /// Permanently closes the tray icon, closing any active popup first and releasing backend
    /// retention. Repeated calls are no-ops.
    #[overridable]
    fn close(&self) {
        self.close_popup();
        let _ = self.as_ui_element().liveness.borrow_mut().take();
        if let Some(peer) = self.as_ui_element().peer.get().cloned() {
            peer.close();
        }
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
            on_click: RefCell::new(None),
            environment: RefCell::new(None),
            active_popup: RefCell::new(None),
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

    /// Handles a platform-neutral tray click event according to the Core click-routing contract
    /// (`docs/specs/ui_spec.md` §4 `TrayIcon`, `docs/design/runtime/tray_icon_design.md` §2).
    pub(crate) fn handle_click(&self, event: TrayClickEvent) {
        match event.kind {
            TrayClickKind::Primary => self.handle_primary_click(event.anchor, event.work_area),
            TrayClickKind::Secondary => self.handle_secondary_click(event.anchor, event.work_area),
        }
    }

    fn take_if_still_open(&self) -> Option<Rc<dyn PopupSurfaceHandle>> {
        let existing = self.active_popup.borrow_mut().take();
        existing.filter(|handle| handle.is_open())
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
                let handle =
                    ContextMenuService::open_custom_menu(host.as_ref(), &**menu, anchor, work_area);
                if let Some(handle) = handle {
                    let previous = self.active_popup.borrow_mut().replace(handle);
                    if let Some(previous) = previous {
                        previous.close();
                    }
                }
            }
        }
    }

    fn handle_primary_click(&self, anchor: PopupAnchor, work_area: Rect) {
        let has_popup = self.popup.borrow().is_some();
        let on_click = self.on_click.borrow().clone();

        if has_popup {
            if let Some(open_handle) = self.take_if_still_open() {
                open_handle.close();
                if let Some(callback) = on_click {
                    callback();
                }
                return;
            }
            if let Some(callback) = on_click {
                callback();
            }
            // Re-read after `on_click` so a callback that replaced/cleared `popup` or closed the
            // tray icon is respected cleanly.
            let Some(template) = self.popup.borrow().clone() else {
                return;
            };
            let Some(peer) = self.peer.get().cloned() else {
                return;
            };
            let host = peer.popup_host();
            let owner_weak = self.owner_any_weak();
            let environment = self.effective_environment();
            let handle = ContextMenuService::open_custom_popup_for_host(
                host.as_ref(),
                &owner_weak,
                &template,
                &anchor,
                environment,
                work_area,
            );
            if let Some(handle) = handle {
                let previous = self.active_popup.borrow_mut().replace(handle);
                if let Some(previous) = previous {
                    previous.close();
                }
            }
            return;
        }

        // No `popup`: close any open custom menu first.
        if let Some(open_handle) = self.take_if_still_open() {
            open_handle.close();
        }
        if let Some(callback) = on_click {
            callback();
        } else if let Some(menu) = self.menu.borrow().clone() {
            self.open_menu(&menu, &anchor, work_area);
        }
    }

    fn handle_secondary_click(&self, anchor: PopupAnchor, work_area: Rect) {
        if let Some(open_handle) = self.take_if_still_open() {
            open_handle.close();
        }
        if let Some(menu) = self.menu.borrow().clone() {
            self.open_menu(&menu, &anchor, work_area);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let handle = self.active_popup.borrow_mut().take();
        if let Some(handle) = handle {
            handle.close();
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

    struct MockMenuItemPeer;
    impl MenuItemPeer for MockMenuItemPeer {
        fn set_text(&self, _text: &str) {}
        fn set_icon(&self, _icon: Option<IconSource>) {}
        fn set_shortcut(&self, _shortcut: &str) {}
        fn set_enabled(&self, _enabled: bool) {}
        fn set_on_select(&self, _callback: Option<Box<dyn Fn()>>) {}
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    struct MockMenuPeer;
    impl MenuPeer for MockMenuPeer {
        fn set_items(&self, _items: &[Rc<dyn MenuItemPeer>]) {}
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    struct MockPopupHandle {
        open: Cell<bool>,
        content: RefCell<Option<Rc<dyn UIElementExt>>>,
        close_calls: Rc<Cell<usize>>,
    }

    impl PopupSurfaceHandle for MockPopupHandle {
        fn close(&self) {
            if self.open.replace(false) {
                self.close_calls.set(self.close_calls.get() + 1);
                if let Some(content) = self.content.borrow_mut().take() {
                    unmount_subtree(&content);
                }
            }
        }

        fn is_open(&self) -> bool {
            self.open.get()
        }
    }

    struct MockPopupHost {
        fail_show: Cell<bool>,
        dismiss_during_show: Cell<bool>,
        show_calls: Cell<usize>,
        close_calls: Rc<Cell<usize>>,
        last_handle: RefCell<Option<Rc<MockPopupHandle>>>,
    }

    impl MockPopupHost {
        fn new() -> Rc<Self> {
            Rc::new(Self {
                fail_show: Cell::new(false),
                dismiss_during_show: Cell::new(false),
                show_calls: Cell::new(0),
                close_calls: Rc::new(Cell::new(0)),
                last_handle: RefCell::new(None),
            })
        }
    }

    impl PopupHost for MockPopupHost {
        fn show_popup(&self, request: PopupRequest) -> Option<Rc<dyn PopupSurfaceHandle>> {
            self.show_calls.set(self.show_calls.get() + 1);
            if self.dismiss_during_show.get() {
                if let Some(env) = request.content.environment_context() {
                    if let Some(dismiss) = env.get::<PopupDismissActionKey>() {
                        dismiss.dismiss();
                    }
                }
            }
            if self.fail_show.get() {
                return None;
            }
            let handle = Rc::new(MockPopupHandle {
                open: Cell::new(true),
                content: RefCell::new(Some(request.content)),
                close_calls: Rc::clone(&self.close_calls),
            });
            *self.last_handle.borrow_mut() = Some(Rc::clone(&handle));
            Some(handle)
        }
    }

    struct MockTrayPeer {
        log: RefCell<Vec<String>>,
        icon: RefCell<Option<IconSource>>,
        tooltip: RefCell<Option<String>>,
        click_cb: RefCell<Option<Box<dyn Fn(TrayClickEvent)>>>,
        native_menu_shows: Cell<usize>,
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
                native_menu_shows: Cell::new(0),
                popup_host: MockPopupHost::new(),
                disposed: Cell::new(false),
            })
        }

        fn fire_click(&self, kind: TrayClickKind) {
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
            };
            if let Some(cb) = self.click_cb.borrow().as_ref() {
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
            *self.click_cb.borrow_mut() = callback;
        }
        fn show_native_menu(&self, _menu: Rc<dyn MenuPeer>, _anchor: &PopupAnchor) {
            self.native_menu_shows.set(self.native_menu_shows.get() + 1);
            self.log.borrow_mut().push("show_native_menu".into());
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
            Rc::new(MockMenuItemPeer)
        }
        fn create_menu(&self) -> Rc<dyn MenuPeer> {
            Rc::new(MockMenuPeer)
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
}
