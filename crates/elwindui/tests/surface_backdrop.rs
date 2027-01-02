//! Integration tests for `SurfaceBackdrop` across `Window`, `TrayIcon`, `UIElement`, and `view!`
//! DSL static/reactive bindings (Issue #405).

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::base::{Point, Rect};
use elwindui::core::environment::EnvironmentContext;
use elwindui::core::graphics::IconSource;
use elwindui::core::ui::native::{
    MenuBarPeer, MenuPeer, NativePeerFactory, TrayClickEvent, TrayClickKind, TrayIconPeer,
    WindowPeer, clear_native_peer_factory, register_native_peer_factory,
};
use elwindui::core::ui::popup::{
    ContextMenuService, PopupAnchor, PopupHost, PopupRequest, PopupSurfaceHandle,
};
use elwindui::core::ui::{
    SurfaceBackdrop, TrayIconExt, UIElementExt, WindowExt, resolve_context_target, unmount_subtree,
};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

struct RecordingWindowPeer {
    backdrops: Rc<RefCell<Vec<SurfaceBackdrop>>>,
}

impl WindowPeer for RecordingWindowPeer {
    fn show(&self) {}
    fn hide(&self) {}
    fn close(&self) {}
    fn activate(&self) {}
    fn close_active_popup(&self) {}
    fn set_title(&self, _title: &str) {}
    fn set_menu_bar(&self, _menu_bar: Option<Rc<dyn MenuBarPeer>>) {}
    fn set_content(&self, _content: Rc<dyn UIElementExt>) {}
    fn set_backdrop(&self, backdrop: SurfaceBackdrop) {
        self.backdrops.borrow_mut().push(backdrop);
    }
    fn set_always_on_top(&self, _always_on_top: bool) {}
    fn left(&self) -> f32 {
        0.0
    }
    fn set_left(&self, _left: f32) {}
    fn top(&self) -> f32 {
        0.0
    }
    fn set_top(&self, _top: f32) {}
    fn width(&self) -> f32 {
        640.0
    }
    fn set_width(&self, _width: f32) {}
    fn height(&self) -> f32 {
        480.0
    }
    fn set_height(&self, _height: f32) {}
    fn set_close_request_handler(&self, _handler: Option<Rc<dyn Fn() -> bool>>) {}
    fn set_bounds_changed_handler(&self, _handler: Option<Rc<dyn Fn(Rect)>>) {}
}

struct RecordingPopupHandle {
    open: Cell<bool>,
    content: RefCell<Option<Rc<dyn UIElementExt>>>,
    live_backdrops: Rc<RefCell<Vec<SurfaceBackdrop>>>,
}

impl PopupSurfaceHandle for RecordingPopupHandle {
    fn close(&self) {
        if self.open.replace(false) {
            if let Some(content) = self.content.borrow_mut().take() {
                unmount_subtree(&content);
            }
        }
    }

    fn is_open(&self) -> bool {
        self.open.get()
    }

    fn set_backdrop(&self, backdrop: SurfaceBackdrop) {
        self.live_backdrops.borrow_mut().push(backdrop);
    }
}

struct RecordingPopupHost {
    shown_backdrops: Rc<RefCell<Vec<SurfaceBackdrop>>>,
    live_backdrops: Rc<RefCell<Vec<SurfaceBackdrop>>>,
}

impl RecordingPopupHost {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            shown_backdrops: Rc::new(RefCell::new(Vec::new())),
            live_backdrops: Rc::new(RefCell::new(Vec::new())),
        })
    }
}

impl PopupHost for RecordingPopupHost {
    fn show_popup(&self, request: PopupRequest) -> Option<Rc<dyn PopupSurfaceHandle>> {
        self.shown_backdrops.borrow_mut().push(request.backdrop);
        Some(Rc::new(RecordingPopupHandle {
            open: Cell::new(true),
            content: RefCell::new(Some(request.content)),
            live_backdrops: Rc::clone(&self.live_backdrops),
        }))
    }
}

struct RecordingTrayPeer {
    click_cb: RefCell<Option<Rc<dyn Fn(TrayClickEvent)>>>,
    popup_host: Rc<RecordingPopupHost>,
}

impl RecordingTrayPeer {
    fn new(popup_host: Rc<RecordingPopupHost>) -> Rc<Self> {
        Rc::new(Self {
            click_cb: RefCell::new(None),
            popup_host,
        })
    }

    fn fire_primary_click(&self) {
        let cb = self.click_cb.borrow().clone();
        if let Some(cb) = cb {
            cb(TrayClickEvent {
                kind: TrayClickKind::Primary,
                anchor: PopupAnchor::Rect(Rect {
                    x: 100.0,
                    y: 0.0,
                    width: 24.0,
                    height: 24.0,
                }),
                work_area: Rect {
                    x: 0.0,
                    y: 24.0,
                    width: 1280.0,
                    height: 720.0,
                },
                popup_dismissed_by_this_click: false,
            });
        }
    }
}

impl TrayIconPeer for RecordingTrayPeer {
    fn show(&self) {}
    fn hide(&self) {}
    fn close(&self) {}
    fn set_icon(&self, _icon: Option<IconSource>) {}
    fn set_tooltip(&self, _tooltip: Option<&str>) {}
    fn set_on_click_event(&self, callback: Option<Box<dyn Fn(TrayClickEvent)>>) {
        *self.click_cb.borrow_mut() = callback.map(Rc::from);
    }
    fn show_native_menu(&self, _menu: Rc<dyn MenuPeer>, _anchor: &PopupAnchor) {}
    fn popup_host(&self) -> Rc<dyn PopupHost> {
        self.popup_host.clone()
    }
}

struct RecordingFactory {
    window_backdrops: Rc<RefCell<Vec<SurfaceBackdrop>>>,
    tray_popup_host: Rc<RecordingPopupHost>,
    last_tray_peer: RefCell<Option<Rc<RecordingTrayPeer>>>,
}

impl NativePeerFactory for RecordingFactory {
    fn backend_name(&self) -> &'static str {
        "recording-backdrop-test"
    }

    fn create_window(&self, _owner: Weak<dyn WindowExt>) -> Rc<dyn WindowPeer> {
        Rc::new(RecordingWindowPeer {
            backdrops: Rc::clone(&self.window_backdrops),
        })
    }

    fn create_tray_icon(&self, _owner: Weak<dyn TrayIconExt>) -> Rc<dyn TrayIconPeer> {
        let peer = RecordingTrayPeer::new(Rc::clone(&self.tray_popup_host));
        *self.last_tray_peer.borrow_mut() = Some(Rc::clone(&peer));
        peer
    }
}

struct FactoryGuard;
impl Drop for FactoryGuard {
    fn drop(&mut self) {
        clear_native_peer_factory();
    }
}

fn install_factory() -> (Rc<RecordingFactory>, FactoryGuard) {
    let factory = Rc::new(RecordingFactory {
        window_backdrops: Rc::new(RefCell::new(Vec::new())),
        tray_popup_host: RecordingPopupHost::new(),
        last_tray_peer: RefCell::new(None),
    });
    register_native_peer_factory(factory.clone());
    (factory, FactoryGuard)
}

#[elwindui::viewmodel]
mod backdrop_vm {
    use elwindui::core::ui::SurfaceBackdrop;

    struct BackdropVm {
        #[observable(default = SurfaceBackdrop::Translucent)]
        backdrop: SurfaceBackdrop,
    }

    impl BackdropVm {
        fn set_mode(&self, next: SurfaceBackdrop) {
            backdrop = next;
        }
    }
}

#[elwindui::component(inherits Window)]
struct ReactiveBackdropWindow {
    #[bindable]
    vm: Rc<BackdropVm>,

    body: view! {
        title: "Backdrop Test"
        backdrop: vm.backdrop
        content: TextBlock { text: "Hello" }
    },
}

#[elwindui::component]
impl ReactiveBackdropWindow {}

#[elwindui::component(inherits Window)]
struct LegacyTransparentWindow {
    body: view! {
        title: "Legacy Transparent"
        transparent: true
        content: TextBlock { text: "Mascot" }
    },
}

#[elwindui::component]
impl LegacyTransparentWindow {}

#[elwindui::component(inherits TrayIcon)]
struct ReactiveBackdropTray {
    #[bindable]
    vm: Rc<BackdropVm>,

    body: view! {
        popup_backdrop: vm.backdrop
        popup: view! {
            TextBlock { text: "Tray Popup" }
        }
    },
}

#[elwindui::component]
impl ReactiveBackdropTray {}

#[elwindui::component(inherits VerticalLayout)]
struct ReactiveContextPopupHost {
    #[bindable]
    vm: Rc<BackdropVm>,

    body: view! {
        VerticalLayout {
            context_popup_backdrop: vm.backdrop
            context_menu_presentation: ContextMenuPresentation::Custom
            context_popup: view! {
                TextBlock { text: "Context Popup" }
            }
            TextBlock { text: "Target" }
        }
    },
}

#[elwindui::component]
impl ReactiveContextPopupHost {}

#[test]
fn dsl_window_backdrop_binding_and_legacy_transparent_work() {
    let (factory, _guard) = install_factory();
    let vm = BackdropVm::new();
    let window = elwindui::new!(ReactiveBackdropWindow(vm: Rc::clone(&vm)));
    window.show();
    assert_eq!(window.backdrop(), SurfaceBackdrop::Translucent);
    assert_eq!(
        factory.window_backdrops.borrow().last().copied(),
        Some(SurfaceBackdrop::Translucent)
    );

    factory.window_backdrops.borrow_mut().clear();
    vm.set_mode(SurfaceBackdrop::Solid);
    assert_eq!(window.backdrop(), SurfaceBackdrop::Solid);
    vm.set_mode(SurfaceBackdrop::Glass);
    assert_eq!(window.backdrop(), SurfaceBackdrop::Glass);
    vm.set_mode(SurfaceBackdrop::Transparent);
    assert!(window.transparent());
    assert_eq!(
        factory.window_backdrops.borrow().as_slice(),
        &[
            SurfaceBackdrop::Solid,
            SurfaceBackdrop::Glass,
            SurfaceBackdrop::Transparent,
        ]
    );
    window.close();

    // Legacy `transparent: true` without explicit `backdrop` resolves to `Transparent`.
    factory.window_backdrops.borrow_mut().clear();
    let legacy = elwindui::new!(LegacyTransparentWindow());
    legacy.show();
    assert_eq!(legacy.backdrop(), SurfaceBackdrop::Transparent);
    assert!(legacy.transparent());
    assert_eq!(
        factory.window_backdrops.borrow().last().copied(),
        Some(SurfaceBackdrop::Transparent)
    );
    legacy.close();
}

#[test]
fn dsl_tray_icon_and_context_popup_backdrop_bindings_propagate() {
    let (factory, _guard) = install_factory();
    let vm = BackdropVm::new();
    let tray = elwindui::new!(ReactiveBackdropTray(vm: Rc::clone(&vm)));
    tray.show();
    assert_eq!(tray.popup_backdrop(), SurfaceBackdrop::Translucent);

    let peer = factory
        .last_tray_peer
        .borrow()
        .clone()
        .expect("tray peer realized");
    peer.fire_primary_click();
    assert_eq!(
        factory.tray_popup_host.shown_backdrops.borrow().as_slice(),
        &[SurfaceBackdrop::Translucent]
    );

    // Reactive change updates the already-open tray popup live.
    vm.set_mode(SurfaceBackdrop::Glass);
    assert_eq!(tray.popup_backdrop(), SurfaceBackdrop::Glass);
    assert_eq!(
        factory.tray_popup_host.live_backdrops.borrow().as_slice(),
        &[SurfaceBackdrop::Glass]
    );
    tray.close();

    // Context popup on UIElement propagates reactive `context_popup_backdrop`.
    let host_view = elwindui::new!(ReactiveContextPopupHost(vm: Rc::clone(&vm)));
    let root_ui: Rc<dyn UIElementExt> = host_view;
    let resolved = resolve_context_target(&root_ui.visual_children()[0]).expect("context target");
    assert_eq!(
        resolved.owner.context_popup_backdrop(),
        SurfaceBackdrop::Glass
    );
    let popup_host = RecordingPopupHost::new();
    let anchor = PopupAnchor::Point(Point { x: 20.0, y: 20.0 });
    let work_area = Rect {
        x: 0.0,
        y: 0.0,
        width: 800.0,
        height: 600.0,
    };
    if let elwindui::core::ui::popup::ResolvedContextDefinition::Popup { template } =
        resolved.definition
    {
        let _handle = ContextMenuService::open_custom_popup(
            popup_host.as_ref(),
            &resolved.owner,
            &template,
            &anchor,
            EnvironmentContext::root(),
            work_area,
        )
        .expect("popup opens");
    } else {
        panic!("expected Popup context definition");
    }
    assert_eq!(
        popup_host.shown_backdrops.borrow().as_slice(),
        &[SurfaceBackdrop::Glass]
    );

    vm.set_mode(SurfaceBackdrop::Solid);
    assert_eq!(
        resolved.owner.context_popup_backdrop(),
        SurfaceBackdrop::Solid
    );
}
