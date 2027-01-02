//! `elwindui::ui::ApplicationMenu` written in the DSL, and the ownership of `MenuBar` across
//! `Window` and `ApplicationMenu` (Issue #326).

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::base::Rect;
use elwindui::core::graphics::IconSource;
use elwindui::core::ui::native::{
    ApplicationMenuPeer, MenuBarItemPeer, MenuBarPeer, MenuItemPeer, MenuPeer, NativePeerFactory,
    WindowPeer, clear_native_peer_factory, register_native_peer_factory,
};
use elwindui::core::ui::{
    ApplicationMenuExt, MenuBarExt, SurfaceBackdrop, UIElementExt, WindowExt,
};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

type Log = Rc<RefCell<Vec<String>>>;

struct ItemPeer(Log);
impl MenuItemPeer for ItemPeer {
    fn set_text(&self, text: &str) {
        self.0.borrow_mut().push(format!("text:{text}"));
    }
    fn set_icon(&self, _: Option<IconSource>) {}
    fn set_shortcut(&self, _: &str) {}
    fn set_enabled(&self, _: bool) {}
    fn set_on_select(&self, _: Option<Box<dyn Fn()>>) {}
    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct Plain;
impl MenuPeer for Plain {
    fn set_items(&self, _: &[Rc<dyn MenuItemPeer>]) {}
    fn as_any(&self) -> &dyn Any {
        self
    }
}
impl MenuBarItemPeer for Plain {
    fn set_text(&self, _: &str) {}
    fn set_submenu(&self, _: Option<Rc<dyn MenuPeer>>) {}
    fn as_any(&self) -> &dyn Any {
        self
    }
}
impl MenuBarPeer for Plain {
    fn set_items(&self, _: &[Rc<dyn MenuBarItemPeer>]) {}
    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct FakeWindowPeer(Log);
impl WindowPeer for FakeWindowPeer {
    fn show(&self) {
        self.0.borrow_mut().push("window_show".into());
    }
    fn hide(&self) {}
    fn close(&self) {
        self.0.borrow_mut().push("window_close".into());
    }
    fn activate(&self) {}
    fn close_active_popup(&self) {}
    fn set_title(&self, _: &str) {}
    fn set_menu_bar(&self, menu_bar: Option<Rc<dyn MenuBarPeer>>) {
        self.0
            .borrow_mut()
            .push(format!("window_menu_bar:{}", menu_bar.is_some()));
    }
    fn set_content(&self, _: Rc<dyn UIElementExt>) {}
    fn set_backdrop(&self, _: SurfaceBackdrop) {}
    fn set_always_on_top(&self, _: bool) {}
    fn left(&self) -> f32 {
        0.0
    }
    fn set_left(&self, _: f32) {}
    fn top(&self) -> f32 {
        0.0
    }
    fn set_top(&self, _: f32) {}
    fn width(&self) -> f32 {
        0.0
    }
    fn set_width(&self, _: f32) {}
    fn height(&self) -> f32 {
        0.0
    }
    fn set_height(&self, _: f32) {}
    fn set_close_request_handler(&self, _: Option<Rc<dyn Fn() -> bool>>) {}
    fn set_bounds_changed_handler(&self, _: Option<Rc<dyn Fn(Rect)>>) {}
}

struct AppMenuPeer {
    log: Log,
    presents: bool,
    owner: Weak<dyn ApplicationMenuExt>,
    retained: RefCell<Option<Rc<dyn ApplicationMenuExt>>>,
}
impl ApplicationMenuPeer for AppMenuPeer {
    fn presents_menu_bar(&self) -> bool {
        self.presents
    }
    fn set_menu_bar(&self, menu_bar: Option<Rc<dyn MenuBarPeer>>) {
        self.log
            .borrow_mut()
            .push(format!("menu_bar:{}", menu_bar.is_some()));
    }
    fn show(&self) {
        self.log.borrow_mut().push("show".into());
        *self.retained.borrow_mut() = self.owner.upgrade();
    }
    fn hide(&self) {
        self.log.borrow_mut().push("hide".into());
    }
    fn close(&self) {
        self.log.borrow_mut().push("close".into());
        let released = self.retained.borrow_mut().take();
        drop(released);
    }
    fn dispose(&self) {
        self.log.borrow_mut().push("dispose".into());
    }
}

struct Factory {
    log: Log,
    presents: bool,
}
impl NativePeerFactory for Factory {
    fn backend_name(&self) -> &'static str {
        "application-menu-test"
    }
    fn create_menu_item(&self) -> Rc<dyn MenuItemPeer> {
        Rc::new(ItemPeer(self.log.clone()))
    }
    fn create_menu(&self) -> Rc<dyn MenuPeer> {
        Rc::new(Plain)
    }
    fn create_menu_bar_item(&self) -> Rc<dyn MenuBarItemPeer> {
        Rc::new(Plain)
    }
    fn create_menu_bar(&self) -> Rc<dyn MenuBarPeer> {
        self.log.borrow_mut().push("create_menu_bar".into());
        Rc::new(Plain)
    }
    fn create_window(&self, _: Weak<dyn WindowExt>) -> Rc<dyn WindowPeer> {
        Rc::new(FakeWindowPeer(self.log.clone()))
    }
    fn create_application_menu(
        &self,
        owner: Weak<dyn ApplicationMenuExt>,
    ) -> Rc<dyn ApplicationMenuPeer> {
        Rc::new(AppMenuPeer {
            log: self.log.clone(),
            presents: self.presents,
            owner,
            retained: RefCell::new(None),
        })
    }
}

struct FactoryGuard;
impl Drop for FactoryGuard {
    fn drop(&mut self) {
        clear_native_peer_factory();
    }
}

fn install(presents: bool) -> (Log, FactoryGuard) {
    let log = Log::default();
    register_native_peer_factory(Rc::new(Factory {
        log: log.clone(),
        presents,
    }));
    (log, FactoryGuard)
}

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

#[elwindui::component(inherits ApplicationMenu)]
struct AppMenu {
    unmounted: Rc<Cell<usize>>,
    #[prop(default = String::from("New"))]
    label: String,

    body: view! {
        on_unmount { unmounted.set(unmounted.get() + 1); }
        MenuBar {
            MenuBarItem {
                text: "File"
                Menu { MenuItem { text: label } }
            }
        }
    },
}

#[elwindui::component]
impl AppMenu {}

#[test]
fn an_application_menu_mounts_on_show_updates_and_releases_on_close() {
    let (log, _guard) = install(true);
    let unmounted = Rc::new(Cell::new(0));
    let menu = elwindui::new!(AppMenu(unmounted: unmounted.clone()));
    assert!(take(&log).is_empty(), "nothing is realized before show()");

    menu.show();
    assert_eq!(
        take(&log),
        ["create_menu_bar", "text:New", "menu_bar:true", "show"]
    );
    menu.set_label("Neu".to_string());
    assert_eq!(take(&log), ["text:Neu"]);
    menu.hide();
    menu.show();
    assert_eq!(take(&log), ["hide", "show"], "shown again without mounting");

    // The backend keeps it alive until close().
    let weak = Rc::downgrade(&menu);
    drop(menu);
    let menu = weak.upgrade().expect("a shown ApplicationMenu is retained");
    menu.close();
    menu.close();
    assert_eq!(unmounted.get(), 1);
    assert_eq!(take(&log), ["menu_bar:false", "close"]);
    menu.show();
    menu.set_label("ignored".to_string());
    assert!(take(&log).is_empty(), "close() is terminal");
    drop(menu);
    assert!(weak.upgrade().is_none());
    assert_eq!(take(&log), ["dispose"]);
}

/// A platform without an application-wide menu bar keeps the same lifecycle, realizing no menu bar.
#[test]
fn a_platform_without_an_application_menu_bar_realizes_none() {
    let (log, _guard) = install(false);
    let unmounted = Rc::new(Cell::new(0));
    let menu = elwindui::new!(AppMenu(unmounted: unmounted.clone()));
    menu.show();
    menu.set_label("Neu".to_string());
    menu.close();
    assert_eq!(take(&log), ["show", "close"]);
    assert_eq!(unmounted.get(), 1);
}

#[elwindui::component(inherits Window)]
struct WindowWithMenu {
    body: view! {
        menu_bar: MenuBar { MenuBarItem { text: "File" } }
        TextBlock { text: "content" }
    },
}

#[elwindui::component]
impl WindowWithMenu {}

#[elwindui::component(inherits Window)]
struct WindowWithGivenMenu {
    #[param]
    initial: Rc<elwindui::ui::MenuBar>,
    #[prop(default = initial.clone())]
    bar: Rc<elwindui::ui::MenuBar>,

    body: view! {
        menu_bar: bar
        content: TextBlock { text: "content" }
    },
}

#[elwindui::component]
impl WindowWithGivenMenu {}

/// `menu_bar` takes an element, and a nested element without a property name is the content.
#[test]
fn a_window_takes_a_menu_bar_element_and_bare_content() {
    let (log, _guard) = install(true);
    let window = elwindui::new!(WindowWithMenu());
    window.show();
    assert!(window.content_element().is_some());
    assert_eq!(
        take(&log),
        ["create_menu_bar", "window_menu_bar:true", "window_show"]
    );
    window.close();
    assert_eq!(take(&log), ["window_menu_bar:false", "window_close"]);
}

#[test]
fn a_window_menu_bar_follows_a_reactive_value() {
    let (log, _guard) = install(true);
    let (first, second) = (elwindui::ui::MenuBar::new(), elwindui::ui::MenuBar::new());
    let window = elwindui::new!(WindowWithGivenMenu(initial: first.clone()));
    window.show();
    take(&log);
    window.set_bar(second.clone());
    assert_eq!(take(&log), ["create_menu_bar", "window_menu_bar:true"]);
    // The menu bar is free as soon as the binding no longer yields it.
    let other = elwindui::ui::Window::new();
    other.set_menu_bar(Some(first));
    rejection(|| other.set_menu_bar(Some(second.clone())));
    window.close();
    other.set_menu_bar(Some(second));
}

fn rejection(action: impl FnOnce()) -> String {
    let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(action))
        .expect_err("a MenuBar in use must be rejected");
    error.downcast_ref::<String>().cloned().unwrap_or_default()
}

#[test]
fn a_menu_bar_belongs_to_one_window_or_application_menu() {
    let (log, _guard) = install(true);
    let bar: Rc<dyn MenuBarExt> = elwindui::ui::MenuBar::new();
    let window = elwindui::ui::Window::new();
    let menu = elwindui::ui::ApplicationMenu::new();
    menu.show();
    window.set_menu_bar(Some(bar.clone()));
    take(&log);

    let message = rejection(|| menu.set_menu_bar(Some(bar.clone())));
    assert!(
        message.contains("this `MenuBar` is already set as the `menu_bar` of another"),
        "{message}"
    );
    assert!(take(&log).is_empty(), "nothing changed natively");
    window.set_menu_bar(Some(bar.clone()));

    window.close();
    menu.set_menu_bar(Some(bar.clone()));
    assert_eq!(take(&log), ["create_menu_bar", "menu_bar:true"]);
    // A closed window takes no menu bar, so it cannot keep one from being used elsewhere.
    window.set_menu_bar(Some(bar.clone()));
    assert!(take(&log).is_empty());

    menu.close();
    window.set_menu_bar(Some(bar.clone()));
    let other = elwindui::ui::Window::new();
    other.set_menu_bar(Some(bar.clone()));
    drop(other);
    let other = elwindui::ui::Window::new();
    other.set_menu_bar(Some(bar));
}

thread_local! {
    static CLOSING: RefCell<Weak<dyn WindowExt>> = RefCell::new(Weak::<elwindui::ui::Window>::new());
}

#[elwindui::component(inherits Window)]
struct ClosingWindow {
    seen: Rc<Cell<bool>>,

    body: view! {
        on_unmount { seen.set(close_in_progress()); }
        TextBlock { text: "a" }
    },
}

#[elwindui::component]
impl ClosingWindow {}

fn close_in_progress() -> bool {
    let window = CLOSING.with_borrow(Weak::upgrade).expect("the window");
    window.as_ui_element().__is_close_in_progress()
}

/// `application::exit()` waits for a window whose `on_unmount` called it.
#[test]
fn a_window_reports_its_close_while_it_unmounts() {
    let (_log, _guard) = install(true);
    let seen = Rc::new(Cell::new(false));
    let window = elwindui::new!(ClosingWindow(seen: seen.clone()));
    let erased: Rc<dyn WindowExt> = window.clone();
    CLOSING.set(Rc::downgrade(&erased));
    window.show();
    assert!(!close_in_progress());
    window.close();
    assert!(seen.get());
    assert!(!close_in_progress());
}
