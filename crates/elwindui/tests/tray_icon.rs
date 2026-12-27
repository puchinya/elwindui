//! End-to-end DSL, lifecycle, and popup/menu integration tests for `elwindui::ui::TrayIcon`
//! (Issue #401).

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::base::Rect;
use elwindui::core::graphics::{IconSource, SystemIcon};
use elwindui::core::ui::native::{
    MenuItemPeer, MenuPeer, NativePeerFactory, TrayClickEvent, TrayClickKind, TrayIconPeer,
    clear_native_peer_factory, register_native_peer_factory,
};
use elwindui::core::ui::popup::{
    ContextMenuPresentation, PopupAnchor, PopupDismissAction, PopupHost, PopupRequest,
    PopupSurfaceHandle, PopupTeardownScope,
};
use elwindui::core::ui::{TrayIconExt, UIElementExt, unmount_subtree};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

struct MockMenuItemPeer {
    text: RefCell<String>,
    on_select: RefCell<Option<Rc<dyn Fn()>>>,
}

impl MenuItemPeer for MockMenuItemPeer {
    fn set_text(&self, text: &str) {
        *self.text.borrow_mut() = text.to_string();
    }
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
}

struct MockPopupHost {
    show_calls: Cell<usize>,
    close_calls: Rc<Cell<usize>>,
    on_show_hook: RefCell<Option<Rc<dyn Fn()>>>,
    on_detach_hook: RefCell<Option<Rc<dyn Fn()>>>,
    last_handle: RefCell<Option<Rc<MockPopupHandle>>>,
    last_content: RefCell<Option<Rc<dyn UIElementExt>>>,
}

impl MockPopupHost {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            show_calls: Cell::new(0),
            close_calls: Rc::new(Cell::new(0)),
            on_show_hook: RefCell::new(None),
            on_detach_hook: RefCell::new(None),
            last_handle: RefCell::new(None),
            last_content: RefCell::new(None),
        })
    }
}

impl PopupHost for MockPopupHost {
    fn show_popup(&self, request: PopupRequest) -> Option<Rc<dyn PopupSurfaceHandle>> {
        self.show_calls.set(self.show_calls.get() + 1);
        let hook = self.on_show_hook.borrow().clone();
        if let Some(hook) = hook {
            hook();
        }
        *self.last_content.borrow_mut() = Some(Rc::clone(&request.content));
        let handle = Rc::new(MockPopupHandle {
            open: Cell::new(true),
            content: RefCell::new(Some(request.content)),
            teardown_scope: request.teardown_scope,
            on_detach: self.on_detach_hook.borrow().clone(),
            close_calls: Rc::clone(&self.close_calls),
        });
        *self.last_handle.borrow_mut() = Some(Rc::clone(&handle));
        Some(handle)
    }
}

struct MockTrayPeer {
    shown: Cell<bool>,
    closed: Cell<bool>,
    icon: RefCell<Option<IconSource>>,
    tooltip: RefCell<Option<String>>,
    native_menu_shows: Cell<usize>,
    select_first_menu_item_synchronously: Cell<bool>,
    click_cb: RefCell<Option<Rc<dyn Fn(TrayClickEvent)>>>,
    on_close_hook: RefCell<Option<Rc<dyn Fn()>>>,
    popup_host: Rc<MockPopupHost>,
}

impl MockTrayPeer {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            shown: Cell::new(false),
            closed: Cell::new(false),
            icon: RefCell::new(None),
            tooltip: RefCell::new(None),
            native_menu_shows: Cell::new(0),
            select_first_menu_item_synchronously: Cell::new(false),
            click_cb: RefCell::new(None),
            on_close_hook: RefCell::new(None),
            popup_host: MockPopupHost::new(),
        })
    }

    fn fire_click(&self, kind: TrayClickKind) {
        let event = TrayClickEvent {
            kind,
            anchor: PopupAnchor::Rect(Rect {
                x: 800.0,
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
            popup_dismissed_by_this_click: false,
        };
        let cb = self.click_cb.borrow().clone();
        if let Some(cb) = cb {
            cb(event);
        }
    }
}

impl TrayIconPeer for MockTrayPeer {
    fn show(&self) {
        self.shown.set(true);
    }
    fn hide(&self) {
        self.shown.set(false);
    }
    fn close(&self) {
        self.shown.set(false);
        self.closed.set(true);
        let hook = self.on_close_hook.borrow().clone();
        if let Some(hook) = hook {
            hook();
        }
    }
    fn set_icon(&self, icon: Option<IconSource>) {
        *self.icon.borrow_mut() = icon;
    }
    fn set_tooltip(&self, tooltip: Option<&str>) {
        *self.tooltip.borrow_mut() = tooltip.map(str::to_string);
    }
    fn set_on_click_event(&self, callback: Option<Box<dyn Fn(TrayClickEvent)>>) {
        *self.click_cb.borrow_mut() = callback.map(Rc::from);
    }
    fn show_native_menu(&self, menu: Rc<dyn MenuPeer>, _anchor: &PopupAnchor) {
        self.native_menu_shows.set(self.native_menu_shows.get() + 1);
        if self.select_first_menu_item_synchronously.get() {
            let first = menu
                .as_any()
                .downcast_ref::<MockMenuPeer>()
                .and_then(|m| m.items.borrow().first().cloned());
            if let Some(item) = first {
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
}

struct MockFactory {
    peer: Rc<MockTrayPeer>,
    create_calls: Cell<usize>,
}

impl NativePeerFactory for MockFactory {
    fn backend_name(&self) -> &'static str {
        "mock-tray-dsl"
    }
    fn create_menu_item(&self) -> Rc<dyn MenuItemPeer> {
        Rc::new(MockMenuItemPeer {
            text: RefCell::new(String::new()),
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

#[elwindui::viewmodel]
mod tray_test_vm {
    use elwindui::core::graphics::{IconSource, SystemIcon};
    use elwindui::core::ui::popup::ContextMenuPresentation;

    struct TrayTestVm {
        #[observable(default = String::from("Initial"))]
        status: String,

        #[observable(default = Some(IconSource::System(SystemIcon::Settings)))]
        icon: Option<IconSource>,

        #[observable(default = ContextMenuPresentation::Native)]
        presentation: ContextMenuPresentation,

        #[observable(default = 0i32)]
        menu_clicks: i32,
    }

    impl TrayTestVm {
        fn on_menu_action(&self) {
            menu_clicks = menu_clicks + 1;
        }
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct PopupProbe {
    #[prop]
    label: String,

    #[prop]
    mounted_count: Rc<Cell<usize>>,

    #[prop]
    unmounted_count: Rc<Cell<usize>>,

    #[prop]
    dismiss_slot: Rc<RefCell<Option<PopupDismissAction>>>,

    #[environment(popup_dismiss)]
    popup_dismiss: Option<PopupDismissAction>,

    body: view! {
        on_mount {
            mounted_count.set(mounted_count.get() + 1);
            *dismiss_slot.borrow_mut() = popup_dismiss.clone();
        }
        on_unmount {
            unmounted_count.set(unmounted_count.get() + 1);
        }
        TextBlock { text: label }
    },
}

#[elwindui::component]
impl PopupProbe {}

#[elwindui::component(inherits TrayIcon)]
struct DeclarativeCombinedTray {
    #[bindable]
    vm: Rc<TrayTestVm>,

    #[prop]
    tray_mounts: Rc<Cell<usize>>,

    #[prop]
    tray_unmounts: Rc<Cell<usize>>,

    #[prop]
    popup_mounts: Rc<Cell<usize>>,

    #[prop]
    popup_unmounts: Rc<Cell<usize>>,

    #[prop]
    dismiss_slot: Rc<RefCell<Option<PopupDismissAction>>>,

    body: view! {
        on_mount {
            tray_mounts.set(tray_mounts.get() + 1);
        }
        on_unmount {
            tray_unmounts.set(tray_unmounts.get() + 1);
        }

        icon: vm.icon
        tooltip: vm.status
        menu_presentation: vm.presentation

        menu: Menu {
            MenuItem {
                text: "Action"
                icon: Some(IconSource::System(SystemIcon::Add))
                on_select: vm.on_menu_action
            }
        }

        popup: view! {
            PopupProbe {
                label: vm.status
                mounted_count: popup_mounts
                unmounted_count: popup_unmounts
                dismiss_slot: dismiss_slot
            }
        }
    },
}

#[elwindui::component]
impl DeclarativeCombinedTray {}

#[test]
fn declarative_tray_icon_supports_icon_menu_popup_reactive_updates_and_lifecycle() {
    let (_factory, peer, _guard) = install_mock_factory();
    let vm = TrayTestVm::new();
    let tray_mounts = Rc::new(Cell::new(0));
    let tray_unmounts = Rc::new(Cell::new(0));
    let popup_mounts = Rc::new(Cell::new(0));
    let popup_unmounts = Rc::new(Cell::new(0));
    let dismiss_slot = Rc::new(RefCell::new(None));

    let tray = elwindui::new!(
        DeclarativeCombinedTray(
            vm: Rc::clone(&vm),
            tray_mounts: Rc::clone(&tray_mounts),
            tray_unmounts: Rc::clone(&tray_unmounts),
            popup_mounts: Rc::clone(&popup_mounts),
            popup_unmounts: Rc::clone(&popup_unmounts),
            dismiss_slot: Rc::clone(&dismiss_slot),
        )
    );

    // Host composition: unmounted until first `show()`.
    assert_eq!(tray_mounts.get(), 0);
    assert!(!peer.shown.get());

    tray.show();
    assert_eq!(tray_mounts.get(), 1);
    assert!(peer.shown.get());
    assert_eq!(peer.tooltip.borrow().as_deref(), Some("Initial"));
    assert!(matches!(
        *peer.icon.borrow(),
        Some(IconSource::System(SystemIcon::Settings))
    ));

    // Reactive updates push to the live peer.
    vm.set_status("Updated".to_string());
    vm.set_icon(Some(IconSource::System(SystemIcon::Refresh)));
    assert_eq!(peer.tooltip.borrow().as_deref(), Some("Updated"));
    assert!(matches!(
        *peer.icon.borrow(),
        Some(IconSource::System(SystemIcon::Refresh))
    ));

    // Primary click opens declarative `popup: view! { .. }` with `PopupDismissAction`.
    peer.fire_click(TrayClickKind::Primary);
    assert_eq!(peer.popup_host.show_calls.get(), 1);
    assert_eq!(popup_mounts.get(), 1);
    assert_eq!(popup_unmounts.get(), 0);
    assert!(dismiss_slot.borrow().is_some());

    // Dismissing via `#[environment(popup_dismiss)]` unmounts popup subtree exactly once.
    let dismiss = dismiss_slot.borrow_mut().take().expect("dismiss action");
    dismiss.dismiss();
    assert_eq!(popup_unmounts.get(), 1);
    assert_eq!(peer.popup_host.close_calls.get(), 1);

    // Primary click opens a fresh popup instance; second primary click toggles it closed.
    peer.fire_click(TrayClickKind::Primary);
    assert_eq!(popup_mounts.get(), 2);
    peer.fire_click(TrayClickKind::Primary);
    assert_eq!(popup_unmounts.get(), 2);

    // Secondary click opens native menu; triggering item invokes vm method.
    peer.fire_click(TrayClickKind::Secondary);
    assert_eq!(peer.native_menu_shows.get(), 1);
    let menu = tray.menu().expect("declarative menu installed");
    menu.items().to_vec()[0].select();
    assert_eq!(vm.menu_clicks(), 1);

    // Custom presentation routes secondary click through PopupHost instead of native menu.
    vm.set_presentation(ContextMenuPresentation::Custom);
    peer.fire_click(TrayClickKind::Secondary);
    assert_eq!(peer.native_menu_shows.get(), 1);
    assert_eq!(peer.popup_host.show_calls.get(), 3);

    // `hide()` closes active popup without unmounting the tray component; re-`show()` does not remount.
    tray.hide();
    assert!(!peer.shown.get());
    assert_eq!(tray_unmounts.get(), 0);
    tray.show();
    assert!(peer.shown.get());
    assert_eq!(tray_mounts.get(), 1);

    // Open popup, then `close()` tears down popup before tray unmount and peer close (idempotent).
    peer.fire_click(TrayClickKind::Primary);
    assert_eq!(popup_mounts.get(), 3);
    tray.close();
    assert_eq!(popup_unmounts.get(), 3);
    assert_eq!(tray_unmounts.get(), 1);
    assert!(peer.closed.get());

    // Repeated `close()` is a no-op.
    tray.close();
    assert_eq!(popup_unmounts.get(), 3);
    assert_eq!(tray_unmounts.get(), 1);
}

#[elwindui::component(inherits TrayIcon)]
struct SelfClosingOnMountTray {
    #[prop]
    mounts: Rc<Cell<usize>>,

    #[prop]
    unmounts: Rc<Cell<usize>>,

    body: view! {
        on_mount {
            mounts.set(mounts.get() + 1);
            self.close();
        }
        on_unmount {
            unmounts.set(unmounts.get() + 1);
        }
        tooltip: "SelfClosing"
    },
}

#[elwindui::component]
impl SelfClosingOnMountTray {}

#[test]
fn generated_tray_component_close_inside_on_mount_prevents_show_and_peer_creation() {
    let (factory, peer, _guard) = install_mock_factory();
    let mounts = Rc::new(Cell::new(0));
    let unmounts = Rc::new(Cell::new(0));
    let tray = elwindui::new!(
        SelfClosingOnMountTray(mounts: Rc::clone(&mounts), unmounts: Rc::clone(&unmounts))
    );

    tray.show();
    assert_eq!(mounts.get(), 1);
    assert_eq!(unmounts.get(), 1);
    assert_eq!(factory.create_calls.get(), 0);
    assert!(!peer.shown.get());

    // Subsequent `show()` after close remains a no-op.
    tray.show();
    assert_eq!(factory.create_calls.get(), 0);
    assert!(!peer.shown.get());
}

#[elwindui::component(inherits VerticalLayout)]
struct CancellingPopupBody {
    #[prop]
    mount_action_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>>,

    #[prop]
    unmounts: Rc<Cell<usize>>,

    body: view! {
        on_mount {
            let cb = mount_action_slot.borrow().clone();
            if let Some(cb) = cb {
                cb();
            }
        }
        on_unmount {
            unmounts.set(unmounts.get() + 1);
        }
        TextBlock { text: "cancelling" }
    },
}

#[elwindui::component]
impl CancellingPopupBody {}

#[elwindui::component(inherits TrayIcon)]
struct PopupCancellingTray {
    #[prop]
    mount_action_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>>,

    #[prop]
    unmounts: Rc<Cell<usize>>,

    body: view! {
        popup: view! {
            CancellingPopupBody {
                mount_action_slot: mount_action_slot
                unmounts: unmounts
            }
        }
    },
}

#[elwindui::component]
impl PopupCancellingTray {}

#[test]
fn declarative_popup_on_mount_close_and_close_popup_cancel_before_show() {
    for cancel_close in [false, true] {
        let (_factory, peer, _guard) = install_mock_factory();
        let unmounts = Rc::new(Cell::new(0));
        let mount_action_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let tray = elwindui::new!(
            PopupCancellingTray(
                mount_action_slot: Rc::clone(&mount_action_slot),
                unmounts: Rc::clone(&unmounts),
            )
        );
        let weak_tray = Rc::downgrade(&tray);
        *mount_action_slot.borrow_mut() = Some(Rc::new(move || {
            if let Some(t) = weak_tray.upgrade() {
                if cancel_close {
                    t.close();
                } else {
                    t.close_popup();
                }
            }
        }));
        tray.show();
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(peer.popup_host.show_calls.get(), 0);
        assert_eq!(unmounts.get(), 1);
        if cancel_close {
            assert!(peer.closed.get());
            tray.show();
            assert!(!peer.shown.get());
        }
    }
}

#[elwindui::component(inherits TrayIcon)]
struct SyncMutatingMenuTray {
    #[prop]
    select_action: Rc<RefCell<Option<Rc<dyn Fn()>>>>,

    body: view! {
        menu: Menu {
            MenuItem {
                text: "ClearMenu"
                on_select: || {
                    let cb = select_action.borrow().clone();
                    if let Some(cb) = cb {
                        cb();
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl SyncMutatingMenuTray {}

#[test]
fn dsl_native_menu_sync_on_select_can_mutate_menu_on_primary_and_secondary_click() {
    for kind in [TrayClickKind::Primary, TrayClickKind::Secondary] {
        let (_factory, peer, _guard) = install_mock_factory();
        peer.select_first_menu_item_synchronously.set(true);
        let selections = Rc::new(Cell::new(0));
        let select_action: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let tray = elwindui::new!(SyncMutatingMenuTray(select_action: Rc::clone(&select_action)));
        let weak_tray = Rc::downgrade(&tray);
        let sel = Rc::clone(&selections);
        *select_action.borrow_mut() = Some(Rc::new(move || {
            sel.set(sel.get() + 1);
            if let Some(t) = weak_tray.upgrade() {
                t.set_menu(None);
            }
        }));
        tray.show();
        peer.fire_click(kind);
        assert_eq!(selections.get(), 1);
        assert!(tray.menu().is_none());
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct OrderedPopupBody {
    #[prop]
    mount_action_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>>,

    #[prop]
    log: Rc<RefCell<Vec<&'static str>>>,

    body: view! {
        on_mount {
            let cb = mount_action_slot.borrow().clone();
            if let Some(cb) = cb {
                cb();
            }
        }
        on_unmount {
            log.borrow_mut().push("popup:on_unmount");
        }
        TextBlock { text: "ordered" }
    },
}

#[elwindui::component]
impl OrderedPopupBody {}

#[elwindui::component(inherits TrayIcon)]
struct OrderedCloseTray {
    #[prop]
    mount_action_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>>,

    #[prop]
    log: Rc<RefCell<Vec<&'static str>>>,

    body: view! {
        on_unmount {
            log.borrow_mut().push("tray:on_unmount");
        }
        popup: view! {
            OrderedPopupBody {
                mount_action_slot: mount_action_slot
                log: log
            }
        }
    },
}

#[elwindui::component]
impl OrderedCloseTray {}

#[test]
fn declarative_inflight_close_orders_popup_unmount_tray_unmount_then_peer_close() {
    // Case A: `tray.close()` inside popup's `on_mount`.
    {
        let (_factory, peer, _guard) = install_mock_factory();
        let log: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
        let mount_action_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let log_for_peer = Rc::clone(&log);
        *peer.on_close_hook.borrow_mut() = Some(Rc::new(move || {
            log_for_peer.borrow_mut().push("peer:close");
        }));
        let tray = elwindui::new!(
            OrderedCloseTray(
                mount_action_slot: Rc::clone(&mount_action_slot),
                log: Rc::clone(&log),
            )
        );
        let weak_tray = Rc::downgrade(&tray);
        *mount_action_slot.borrow_mut() = Some(Rc::new(move || {
            if let Some(t) = weak_tray.upgrade() {
                t.close();
            }
        }));
        tray.show();
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(peer.popup_host.show_calls.get(), 0);
        assert_eq!(
            *log.borrow(),
            vec!["popup:on_unmount", "tray:on_unmount", "peer:close"]
        );
    }

    // Case B: `tray.close()` inside `show_popup`.
    {
        let (_factory, peer, _guard) = install_mock_factory();
        let log: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
        let mount_action_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let log_for_peer = Rc::clone(&log);
        *peer.on_close_hook.borrow_mut() = Some(Rc::new(move || {
            log_for_peer.borrow_mut().push("peer:close");
        }));
        let tray = elwindui::new!(
            OrderedCloseTray(
                mount_action_slot: Rc::clone(&mount_action_slot),
                log: Rc::clone(&log),
            )
        );
        let weak_tray = Rc::downgrade(&tray);
        *peer.popup_host.on_show_hook.borrow_mut() = Some(Rc::new(move || {
            if let Some(t) = weak_tray.upgrade() {
                t.close();
            }
        }));
        tray.show();
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(peer.popup_host.show_calls.get(), 1);
        assert_eq!(peer.popup_host.close_calls.get(), 1);
        assert_eq!(
            *log.borrow(),
            vec!["popup:on_unmount", "tray:on_unmount", "peer:close"]
        );
    }

    // Case C: normal `tray.close()` while popup is open.
    {
        let (_factory, peer, _guard) = install_mock_factory();
        let log: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
        let mount_action_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let log_for_peer = Rc::clone(&log);
        *peer.on_close_hook.borrow_mut() = Some(Rc::new(move || {
            log_for_peer.borrow_mut().push("peer:close");
        }));
        let tray = elwindui::new!(
            OrderedCloseTray(
                mount_action_slot: Rc::clone(&mount_action_slot),
                log: Rc::clone(&log),
            )
        );
        tray.show();
        peer.fire_click(TrayClickKind::Primary);
        assert_eq!(peer.popup_host.show_calls.get(), 1);
        tray.close();
        assert_eq!(
            *log.borrow(),
            vec!["popup:on_unmount", "tray:on_unmount", "peer:close"]
        );
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct NestedPopupChild {
    #[prop]
    unmount_action_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>>,

    #[prop]
    log: Rc<RefCell<Vec<&'static str>>>,

    body: view! {
        on_unmount {
            log.borrow_mut().push("popup:child_unmount");
            let cb = unmount_action_slot.borrow().clone();
            if let Some(cb) = cb {
                cb();
            }
        }
        TextBlock { text: "child" }
    },
}

#[elwindui::component]
impl NestedPopupChild {}

#[elwindui::component(inherits VerticalLayout)]
struct NestedPopupRoot {
    #[prop]
    unmount_action_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>>,

    #[prop]
    log: Rc<RefCell<Vec<&'static str>>>,

    body: view! {
        on_unmount {
            log.borrow_mut().push("popup:root_unmount");
        }
        NestedPopupChild {
            unmount_action_slot: unmount_action_slot
            log: log
        }
    },
}

#[elwindui::component]
impl NestedPopupRoot {}

#[elwindui::component(inherits TrayIcon)]
struct NestedDismissClosingTray {
    #[prop]
    unmount_action_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>>,

    #[prop]
    log: Rc<RefCell<Vec<&'static str>>>,

    body: view! {
        on_unmount {
            log.borrow_mut().push("tray:on_unmount");
        }
        popup: view! {
            NestedPopupRoot {
                unmount_action_slot: unmount_action_slot
                log: log
            }
        }
    },
}

#[elwindui::component]
impl NestedDismissClosingTray {}

#[test]
fn declarative_popup_dismiss_child_unmount_calling_tray_close_preserves_full_order() {
    for dismiss_kind in ["backend_light_dismiss", "close_popup", "toggle_click"] {
        let (_factory, peer, _guard) = install_mock_factory();
        let log: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
        let unmount_action_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

        let log_detach = Rc::clone(&log);
        *peer.popup_host.on_detach_hook.borrow_mut() = Some(Rc::new(move || {
            log_detach.borrow_mut().push("popup:native_detach");
        }));
        let log_peer = Rc::clone(&log);
        *peer.on_close_hook.borrow_mut() = Some(Rc::new(move || {
            log_peer.borrow_mut().push("peer:close");
        }));

        let tray = elwindui::new!(
            NestedDismissClosingTray(
                unmount_action_slot: Rc::clone(&unmount_action_slot),
                log: Rc::clone(&log),
            )
        );
        let weak_tray = Rc::downgrade(&tray);
        *unmount_action_slot.borrow_mut() = Some(Rc::new(move || {
            if let Some(t) = weak_tray.upgrade() {
                t.close();
            }
        }));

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

        assert_eq!(
            *log.borrow(),
            vec![
                "popup:child_unmount",
                "popup:root_unmount",
                "popup:native_detach",
                "tray:on_unmount",
                "peer:close",
            ],
            "unexpected full teardown order for {dismiss_kind}"
        );
    }
}
